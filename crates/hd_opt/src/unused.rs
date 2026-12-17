//! A known variant without owned payload or a user destructor is also
//! quiet. Its operands remain independent uses, so removing its unused
//! result never suppresses argument effects.
//!
//! Deletes each generated handle record that nothing reads once
//! the accessors that took it have folded
//! (`fold_handle_accessors`), with the locals and loans that only carried
//! it. A field's `get` that became a projection, or a variant's `holds`
//! that became a tag test, leaves its handle's factory call behind:
//! stored into an inlined hook's parameter, read, lent, and dropped,
//! though no instruction looks at it.
//!
//! The reference is LLVM's dead-code elimination of a call with no side
//! effects (`wouldInstructionBeTriviallyDead`, which accepts a
//! `readnone`/`willreturn` call whose result has no use), extended over
//! the copies a non-SSA local makes, as its `mem2reg` would first have
//! removed them. A handle factory whose record runs no facts body is
//! such a call: it builds one static record per instance and only
//! returns it (`StructureEnv::inert_handle`). One with a facts body runs
//! the declaration's fact expressions the first time, which a caller may
//! see, so it stays. A loan of that record cannot conflict with a write,
//! so its begin and close go with the read it lent.
//!
//! cost: one pass over the instructions to find the locals each value
//! reaches, one forward pass caching coercion origins, one worklist over
//! values and locals in which each enters once, and one deleting pass:
//! O(instructions + locals + operands), with linear scratch storage.

use hd_tir::ir::{Body, NONE, Op, Root, Tag, Word, local_flags, place, slots};

/// A value that only forwards a quiet call's result: the call itself, a
/// read of a carrier local, or a same-value coercion of either.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Quiet,
    Local(u32),
}

#[cfg(test)]
std::thread_local! {
    static SCOPE_WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SOURCE_WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Deletes every quiet call or constructor (`quiet`) no remaining instruction uses, the
/// reads, stores and coercions that only carry its result, and the loans
/// of those reads. Returns whether it deleted anything.
pub(crate) fn drop_unused(body: &mut Body, quiet: &dyn Fn(&Body, usize) -> bool) -> bool {
    let n = body.len();
    let locals = body.local_ty.len();
    // A local is a carrier when the body only reads and stores all of it,
    // by name, and every store forwards a quiet result.
    let mut carrier: Vec<bool> = (0..locals)
        .map(|l| body.local_flags[l] & (local_flags::PARAM | local_flags::CAPTURED) == 0)
        .collect();
    for &l in &body.cap_local {
        carrier[l.idx()] = false;
    }
    // A suite-free scope with one incoming result is a block parameter
    // with one argument (Cranelift block parameters). Keep its control
    // flow, and propagate demand for the argument only from the result.
    let mut incoming = vec![NONE; n];
    let mut blocked = vec![false; n];
    let mut lent = vec![false; n];
    for i in 0..n {
        let [first, tail] = body.data[i];
        if body.tags[i] == Tag::Block && tail != NONE {
            blocked[i] |= incoming[i] != NONE;
            incoming[i] = hd_tir::ir::u32_of(i);
        } else if body.tags[i] == Tag::Break {
            let target = body.label_inst[first as usize] as usize;
            blocked[target] |= incoming[target] != NONE || tail == NONE;
            incoming[target] = hd_tir::ir::u32_of(i);
        } else if body.tags[i] == Tag::LoanBegin
            && let Some(l) = lent.get_mut(first as usize)
        {
            *l = true;
        }

        let (a, b) = body.tags[i].operands();
        for (op, word) in [(a, body.data[i][0]), (b, body.data[i][1])] {
            if op != Op::Place || word == NONE {
                continue;
            }
            let Root::Local(l) = body.view(word).root else {
                continue;
            };
            let bare = word & place::BARE_LOCAL != 0;
            if !(bare && matches!(body.tags[i], Tag::Read | Tag::Store)) {
                carrier[l as usize] = false;
            }
        }
    }
    // Checked value operands precede their users (TIR invariant 1), so a
    // coercion copies its operand's already cached origin. This follows
    // rustc's ssa::compute_copy_classes representative table, without its
    // local unification: mutable carrier eligibility is checked below.
    let mut sources = vec![None; n];
    let mut forwarded = vec![None; n];
    let mut owner = vec![NONE; n];
    for i in 0..n {
        #[cfg(test)]
        SOURCE_WORK.with(|work| work.set(work.get() + 1));
        sources[i] = if body.same_value_coercion(i) {
            let operand = body.data[i][0];
            forwarded[i] = Some(operand);
            sources.get(operand as usize).copied().flatten()
        } else if body.tags[i] == Tag::Scope
            && body.record(body.data[i][1]).is_empty()
            && !lent[i]
            && !matches!(body.ty[i], hd_types::Ty::VOID | hd_types::Ty::NEVER)
        {
            let block = body.data[i][0] as usize;
            let at = incoming[block] as usize;
            if blocked[block] || at >= i {
                continue;
            }
            let value = body.data[at][1];
            if value as usize >= i || lent[value as usize] {
                continue;
            }
            owner[at] = hd_tir::ir::u32_of(i);
            forwarded[i] = Some(value);
            sources[value as usize]
        } else if matches!(body.tags[i], Tag::Call | Tag::NewVariant) {
            quiet(body, i).then_some(Source::Quiet)
        } else {
            body.local_read(i).map(|l| Source::Local(l.raw()))
        };
    }
    let source = |carrier: &[bool], v: u32| -> Option<Source> {
        let source = sources.get(v as usize).copied().flatten()?;
        match source {
            Source::Local(l) if !carrier[l as usize] => None,
            source => Some(source),
        }
    };
    // A store of anything else makes its local an ordinary one, and so
    // every local a read of it was stored into: a worklist in which each
    // local enters once.
    let stored = |i: usize| -> Option<u32> {
        (body.tags[i] == Tag::Store && body.data[i][0] & place::BARE_LOCAL != 0)
            .then(|| body.data[i][0] & !place::BARE_LOCAL)
    };
    let mut fed: Vec<Vec<u32>> = vec![Vec::new(); locals];
    let mut lost = Vec::new();
    for i in 0..n {
        let Some(l) = stored(i).filter(|&l| carrier[l as usize]) else {
            continue;
        };
        match source(&carrier, body.data[i][1]) {
            Some(Source::Quiet) => {}
            Some(Source::Local(from)) => fed[from as usize].push(l),
            None => lost.push(l),
        }
    }
    while let Some(l) = lost.pop() {
        if std::mem::take(&mut carrier[l as usize]) {
            lost.append(&mut fed[l as usize]);
        }
    }
    // Demand flows from every other use back through the carriers: a
    // used read demands its local, a demanded local each value stored
    // into it, a used coercion or scope its incoming value.
    let mut used = vec![false; n];
    let mut wanted = vec![false; locals];
    let mut into: Vec<Vec<u32>> = vec![Vec::new(); locals];
    let mut work: Vec<u32> = Vec::new();
    for i in 0..n {
        let into_carrier = stored(i).filter(|&l| carrier[l as usize]);
        let forwards = forwarded[i].is_some() || source(&carrier, owner[i]).is_some();
        if body.tags[i] == Tag::LoanBegin
            && forwarded
                .get(body.data[i][0] as usize)
                .is_some_and(Option::is_some)
        {
            work.push(body.data[i][0]);
        }
        slots(body, i, |_, v, w| {
            if !matches!(w, Word::Value(_)) || v & hd_tir::ir::Ref::CONST_BIT != 0 {
                return;
            }
            match into_carrier {
                Some(l) => into[l as usize].push(v),
                None if forwards => {}
                None => work.push(v),
            }
        });
    }
    while let Some(v) = work.pop() {
        let i = v as usize;
        if i >= n || std::mem::replace(&mut used[i], true) {
            continue;
        }
        #[cfg(test)]
        if body.tags[i] == Tag::Scope {
            SCOPE_WORK.with(|w| w.set(w.get() + 1));
        }
        if let Some(operand) = forwarded[i] {
            work.push(operand);
        }
        if let Some(l) = body
            .local_read(i)
            .map(hd_base::LocalId::idx)
            .filter(|&l| carrier[l])
            && !std::mem::replace(&mut wanted[l], true)
        {
            work.append(&mut into[l]);
        }
    }
    // Delete what nothing demands: the carriers' values and stores, and
    // the loans their reads began.
    let mut gone = vec![false; n];
    for i in 0..n {
        gone[i] = match stored(i) {
            Some(l) => carrier[l as usize] && !wanted[l as usize],
            None => {
                !used[i]
                    && (matches!(body.tags[i], Tag::Call | Tag::NewVariant)
                        || body.tags[i] == Tag::Read
                        || forwarded[i].is_some())
                    && source(&carrier, hd_tir::ir::u32_of(i)).is_some()
            }
        };
    }
    for i in 0..n {
        let named = body.data[i][0] as usize;
        if matches!(body.tags[i], Tag::LoanBegin | Tag::LoanClose) && gone.get(named) == Some(&true)
        {
            gone[i] = true;
        }
    }
    if !gone.contains(&true) {
        return false;
    }
    let empty = body.push_record(&[]);
    for i in (0..n).filter(|&i| gone[i]) {
        if body.tags[i] == Tag::Scope {
            let block = body.data[i][0] as usize;
            let at = incoming[block] as usize;
            body.data[at][1] = NONE;
            body.ty[i] = hd_types::Ty::VOID;
            if body.ty[block] != hd_types::Ty::NEVER {
                body.ty[block] = hd_types::Ty::VOID;
            }
            continue;
        }
        body.tags[i] = Tag::Block;
        body.data[i] = [empty, NONE];
        body.ty[i] = hd_types::Ty::VOID;
    }
    true
}

#[cfg(test)]
mod tests {
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_tir::ir::{
        Body, BodyKind, Callee, Coercion, NONE, Providers, Tag, TirBuilder, VerifyError,
        local_flags,
    };
    use hd_types::{Ty, TyList};

    use super::{SOURCE_WORK, drop_unused};

    const N: NodeIdx = NodeIdx::from_raw(1);
    /// The quiet factory; any other callee has effects.
    const QUIET: DefId = DefId::from_raw(7);
    const LOUD: DefId = DefId::from_raw(8);

    /// How the record ends up in the body.
    #[derive(Clone, Copy, PartialEq)]
    enum Use {
        /// Stored in `$0`, copied to `$1`, read and lent; nothing looks.
        Unread,
        /// The same, and the last read is the body's value.
        Returned,
        /// The same, and `$0` also holds a value an ordinary call makes.
        SharedLocal,
        /// The shared local's read passes through a same-value coercion.
        SharedCoercion,
    }

    /// `$0 = quiet(); [$0 = loud();] $1 = $0; r = $1; loan(r); 7`, or `r`
    /// as the value.
    fn body(how: Use) -> Body {
        let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
        let root = b.open_block();
        let flags = local_flags::READ | local_flags::ASSIGNED;
        let first = b.local(Ty::I32, Symbol::from_raw(0), flags, N);
        let second = b.local(Ty::I32, Symbol::from_raw(1), flags, N);
        let call = |b: &mut TirBuilder, def| {
            let callee = Callee::Item {
                def,
                targs: TyList::EMPTY,
            };
            b.call(&callee, &[], Providers::None, Ty::I32, N)
        };
        let made = call(&mut b, QUIET);
        b.set(first, made, N);
        if matches!(how, Use::SharedLocal | Use::SharedCoercion) {
            let other = call(&mut b, LOUD);
            b.set(first, other, N);
        }
        let copied = b.get(first, hd_tir::ir::ReadMode::Copy, Ty::I32, N);
        let copied = if how == Use::SharedCoercion {
            b.coerce(Coercion::Identity, NONE, copied, Ty::I32, N)
        } else {
            copied
        };
        b.set(second, copied, N);
        let read = b.get(second, hd_tir::ir::ReadMode::Copy, Ty::I32, N);
        let begin = b.emit(Tag::LoanBegin, read.0, 0, Ty::VOID, N);
        b.emit(Tag::LoanClose, begin.0, hd_tir::ir::NONE, Ty::VOID, N);
        let value = if how == Use::Returned {
            read
        } else {
            b.const_value(Ty::I32, 7)
        };
        let root = b.close_block(root, Some(value), Ty::I32, N);
        b.finish(root, &[]).expect("the body verifies")
    }

    fn quiet(b: &Body, i: usize) -> bool {
        b.tags[i] == Tag::Call
            && matches!(b.callee(i), Some(Callee::Item { def, .. }) if def == QUIET)
    }

    /// The tags left, empty blocks aside.
    fn left(b: &Body) -> Vec<Tag> {
        (0..b.len())
            .filter(|&i| b.tags[i] != Tag::Block || !b.record(b.data[i][0]).is_empty())
            .map(|i| b.tags[i])
            .collect()
    }

    #[test]
    fn an_unread_record_goes_with_its_copies_and_loans() {
        let mut b = body(Use::Unread);
        assert!(drop_unused(&mut b, &quiet));
        assert_eq!(left(&b), [Tag::Block]);
        assert_eq!(hd_tir::ir::verify_checked(&b), []);
    }

    #[test]
    fn a_record_something_reads_keeps_every_carrier() {
        let mut b = body(Use::Returned);
        let before = b.tags.clone();
        assert!(!drop_unused(&mut b, &quiet));
        assert_eq!(b.tags, before);
        assert!(left(&b).contains(&Tag::Call));
    }

    #[test]
    fn a_local_that_holds_another_value_keeps_its_record() {
        let mut b = body(Use::SharedLocal);
        let before = b.tags.clone();
        assert!(!drop_unused(&mut b, &quiet));
        assert_eq!(b.tags, before);
    }

    #[test]
    fn cached_origins_still_follow_carrier_loss_through_coercions() {
        let mut b = body(Use::SharedCoercion);
        let before = b.tags.clone();
        assert!(!drop_unused(&mut b, &quiet));
        assert_eq!(b.tags, before);
        assert_eq!(hd_tir::ir::verify_checked(&b), []);
    }

    fn chain(n: usize, stores: bool, def: DefId, returned: bool) -> Result<Body, Vec<VerifyError>> {
        let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
        let root = b.open_block();
        let local = stores.then(|| {
            b.local(
                Ty::I32,
                Symbol::from_raw(0),
                local_flags::READ | local_flags::ASSIGNED,
                N,
            )
        });
        let callee = Callee::Item {
            def,
            targs: TyList::EMPTY,
        };
        let mut value = b.call(&callee, &[], Providers::None, Ty::I32, N);
        for _ in 0..n {
            value = b.coerce(Coercion::Identity, NONE, value, Ty::I32, N);
            if let Some(local) = local {
                b.set(local, value, N);
            }
        }
        let result = if returned {
            value
        } else {
            b.const_value(Ty::I32, 7)
        };
        let root = b.close_block(root, Some(result), Ty::I32, N);
        b.finish(root, &[])
    }

    #[test]
    fn coercion_chains_and_store_fanout_are_classified_once() -> Result<(), Vec<VerifyError>> {
        for stores in [false, true] {
            for def in [QUIET, LOUD] {
                let mut measured = Vec::new();
                for n in [100, 1000] {
                    let mut b = chain(n, stores, def, false)?;
                    let before = b.tags.clone();
                    let calls = std::cell::Cell::new(0);
                    SOURCE_WORK.with(|work| work.set(0));
                    let changed = drop_unused(&mut b, &|body, i| {
                        calls.set(calls.get() + 1);
                        quiet(body, i)
                    });
                    let work = SOURCE_WORK.with(std::cell::Cell::get);
                    assert_eq!(work, b.len());
                    assert_eq!(calls.get(), 1);
                    assert_eq!(changed, def == QUIET);
                    if def == QUIET {
                        assert_eq!(left(&b), [Tag::Block]);
                    } else {
                        assert_eq!(b.tags, before);
                    }
                    assert_eq!(hd_tir::ir::verify_checked(&b), []);
                    measured.push(work);
                }
                assert!(measured[1] <= 10 * measured[0]);
            }
        }
        Ok(())
    }

    #[test]
    fn a_demanded_coercion_chain_keeps_its_record() -> Result<(), Vec<VerifyError>> {
        let mut b = chain(1000, false, QUIET, true)?;
        let before = b.tags.clone();
        assert!(!drop_unused(&mut b, &quiet));
        assert_eq!(b.tags, before);
        assert_eq!(hd_tir::ir::verify_checked(&b), []);
        Ok(())
    }

    #[derive(Clone, Copy, PartialEq)]
    enum End {
        Unused,
        Loan,
        Branch,
        Effect,
        Owned,
    }

    fn scopes(depth: usize, end: End) -> Result<usize, Vec<VerifyError>> {
        let mut b = TirBuilder::new(DefId::from_raw(13), BodyKind::Fn);
        let root = b.open_block();
        let cond = b.local(Ty::BOOL, Symbol::NONE, local_flags::PARAM, N);
        let ty = if end == End::Owned {
            Ty::STRING
        } else {
            Ty::I32
        };
        let owned = b.local(ty, Symbol::NONE, local_flags::PARAM | local_flags::READ, N);
        let mut marks = Vec::new();
        for _ in 0..depth {
            marks.push(b.open_block());
        }
        let call = |b: &mut TirBuilder, def, args: &[hd_tir::ir::Ref]| {
            b.call(
                &Callee::Item {
                    def,
                    targs: TyList::EMPTY,
                },
                args,
                Providers::None,
                Ty::I32,
                N,
            )
        };
        // An owned parameter has no quiet-factory proof. Its move and
        // the eventual drop of the scope result must both stay.
        let mut value = if end == End::Owned {
            b.get(owned, hd_tir::ir::ReadMode::Move, ty, N)
        } else {
            call(&mut b, if end == End::Effect { LOUD } else { QUIET }, &[])
        };
        call(&mut b, LOUD, &[]);
        let empty = b.refs_record(&[]);
        for (i, mark) in marks.into_iter().rev().enumerate() {
            let block = if i % 2 == 0 {
                b.close_block(mark, Some(value), ty, N)
            } else {
                let label = hd_tir::ir::u32_of(b.body().label_inst.len());
                b.emit(Tag::Break, label, value.0, Ty::NEVER, N);
                let block = b.close_block(mark, None, ty, N);
                b.body_mut().label_inst.push(block.0);
                block
            };
            value = b.emit(Tag::Scope, block.0, empty, ty, N);
        }
        if end == End::Loan {
            let loan = b.emit(Tag::LoanBegin, value.0, 0, Ty::VOID, N);
            b.emit(Tag::LoanClose, loan.0, NONE, Ty::VOID, N);
        }
        if end == End::Branch {
            let gate = b.get(cond, hd_tir::ir::ReadMode::Copy, Ty::BOOL, N);
            let mark = b.open_block();
            call(&mut b, LOUD, &[value]);
            let yes = b.close_block(mark, None, Ty::VOID, N);
            let arms = b.refs_record(&[yes, hd_tir::ir::Ref(NONE)]);
            b.emit(Tag::If, gate.0, arms, Ty::VOID, N);
        }
        let root = b.close_block(root, None, Ty::VOID, N);
        let mut body = b.finish(root, &[])?;
        let before = body.data.clone();
        super::SCOPE_WORK.with(|w| w.set(0));
        SOURCE_WORK.with(|w| w.set(0));
        assert_eq!(drop_unused(&mut body, &quiet), end == End::Unused);
        if end == End::Unused {
            assert_eq!(body.tags.iter().filter(|&&tag| tag == Tag::Call).count(), 1);
            assert!((0..body.len()).all(
                |i| !quiet(&body, i) && (body.tags[i] != Tag::Scope || body.ty[i] == Ty::VOID)
            ));
        } else {
            assert_eq!(body.data, before);
        }
        assert_eq!(hd_tir::ir::verify_checked(&body), []);
        let visits = super::SCOPE_WORK.with(std::cell::Cell::get);
        assert!(visits <= depth);
        if end == End::Branch {
            assert_eq!(visits, depth);
        }
        Ok(SOURCE_WORK.with(std::cell::Cell::get) + visits)
    }

    #[test]
    fn single_input_scopes_preserve_effects_loans_and_live_results() -> Result<(), Vec<VerifyError>>
    {
        for end in [End::Unused, End::Loan, End::Branch, End::Effect, End::Owned] {
            let small = scopes(100, end)?;
            assert!(scopes(1000, end)? <= 10 * small);
        }
        Ok(())
    }
}
