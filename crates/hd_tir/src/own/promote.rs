//! Argument promotion (#1151): a `&T` parameter whose body only reads
//! through it takes its referent by value in a promoted copy of the body,
//! and a direct call whose argument is the address of the caller's own
//! local passes that local's value instead
//! (`crates/hd_wasm/DESIGN.md` §23.40). A promoted call is
//! release only; an inlined copy binds by value in every build. Whether `T` is small and
//! holds no counted leaf is the backend's question; these are the TIR
//! halves: which parameters the body only reads through
//! ([`read_only_params`]), the copy ([`promote`]), which arguments a call
//! may promote ([`promotable_args_in`]), and which an inlined copy may bind by value
//! ([`inline_args`]).

use hd_types::Ty;

use crate::ir::{Body, Callee, Proj, Ref, Role, Root, Tag, place, ref_word, u32_of};

/// The parameters of `b` among `candidates` (bit k: parameter k, the
/// receiver first) that the body only reads through: every place rooted
/// at the parameter's local is a `Read` that dereferences it first and
/// then names fields or variant payloads, or a `Drop` of the whole local,
/// and no closure captures it. A selected intrinsic can also consume the
/// referent through a shared parameter at the call. A whole read (to store,
/// return, compare with `is` or pass it on), a `Ref` through it and a
/// `Store` through it each keep the address. A body with a suspension
/// point keeps every parameter.
#[must_use]
pub fn read_only_params(b: &Body, candidates: u64, reads: &dyn Fn(&Callee) -> Option<u64>) -> u64 {
    reading_params(b, candidates, false, reads)
}

fn reading_params(
    b: &Body,
    candidates: u64,
    through: bool,
    reads: &dyn Fn(&Callee) -> Option<u64>,
) -> u64 {
    if candidates == 0 || b.tags.iter().any(|&t| t.is_await()) {
        return 0;
    }
    // A copy that binds the referent by value would have to address its
    // own local for a lent part; one that keeps the reference lends the
    // caller's place itself.
    let mut lending = Lazy {
        on: through,
        reads,
        uses: None,
    };
    let params = super::params(b);
    let mut mask = candidates;
    for (k, &l) in params.iter().enumerate().take(64) {
        if b.cap_local.iter().any(|c| c.raw() == l) {
            mask &= !(1 << k);
        }
    }
    mask &= u64::MAX
        .checked_shr(64 - u32::try_from(params.len().min(64)).expect("params"))
        .unwrap_or(0);
    for i in 0..b.len() {
        if mask == 0 {
            break;
        }
        let tag = b.tags[i];
        if !matches!(
            tag,
            Tag::Read | Tag::Store | Tag::Ref | Tag::Drop | Tag::LoanEnd
        ) {
            continue;
        }
        let p = b.view(b.data[i][0]);
        let Root::Local(l) = p.root else {
            continue;
        };
        let Some(k) = params.iter().position(|&x| x == l) else {
            continue;
        };
        let mut steps = p.steps(b);
        let ok = match tag {
            Tag::Read if p.whole() => only_deref(b, u32_of(i), &mut lending),
            Tag::Read => {
                steps.next() == Some(Proj::Deref)
                    && (through || steps.all(|s| matches!(s, Proj::Field(_) | Proj::Variant(_))))
            }
            Tag::Drop | Tag::LoanEnd => p.whole(),
            Tag::Ref => lending.lent_part(b, i),
            _ => false,
        };
        if !ok {
            mask &= !(1 << k);
        }
    }
    mask
}

/// Whether value `v` of `b`, a read of all of a reference, is used only
/// through it: each place rooted at it is a `Read` that dereferences it
/// first and then names fields or variant payloads, or a `Drop` of all of
/// it, and its one other use is a `Match`'s scrutinee, as `match self:` in
/// a `&self` method reads its arms' tags and payloads through it. With
/// `lending`, a `Ref` of a part through it that is only lent counts too.
fn only_deref(b: &Body, value: u32, lending: &mut Lazy<'_>) -> bool {
    // LLVM's Value::uses and the existing lending census visit a value's
    // users, not the whole body for each parameter read. Cost: one shared
    // census, then each whole-read use and distinct projection once.
    let on = lending.on;
    let index = lending
        .uses
        .get_or_insert_with(|| Lending::new(b, lending.reads));
    let mut uses = ReadThroughUses::default();
    index.users(value).iter().all(|&(j, role)| {
        crate::ir::flow::charge(1);
        let j = j as usize;
        index.reads_arg(b, j, role)
            || uses.permits(b, j, value)
            || (on
                && b.tags[j] == Tag::Ref
                && b.view(b.data[j][0]).root == Root::Value(value)
                && index.lent_part(b, j))
    })
}

/// One use census, built at the first whole read or lent-part query.
/// `on` allows lending a part; whole-read queries need the index in both modes.
struct Lazy<'a> {
    reads: &'a dyn Fn(&Callee) -> Option<u64>,
    on: bool,
    uses: Option<Lending<'a>>,
}

impl Lazy<'_> {
    fn lent_part(&mut self, b: &Body, r: usize) -> bool {
        self.on
            && self
                .uses
                .get_or_insert_with(|| Lending::new(b, self.reads))
                .lent_part(b, r)
    }
}

/// The uses of `b`'s values and locals, for [`Lending::lent_part`]: built
/// once per body, O(instructions + operands).
struct Lending<'a> {
    reads: &'a dyn Fn(&Callee) -> Option<u64>,
    /// Value `v`'s users are `rows[at[v]..at[v + 1]]`.
    at: Vec<u32>,
    rows: Vec<(u32, Role)>,
    /// Local `l`'s place users are `places[local_at[l]..local_at[l + 1]]`.
    local_at: Vec<u32>,
    places: Vec<u32>,
    /// Each local's whole stores.
    stores: Vec<u32>,
}

impl<'a> Lending<'a> {
    fn new(b: &Body, reads: &'a dyn Fn(&Callee) -> Option<u64>) -> Self {
        let mut ops = Vec::new();
        let (mut at, mut rows) = (Vec::new(), Vec::new());
        super::use_rows(
            b,
            &mut ops,
            |_, op| Some(op.role),
            Role::Lend,
            (&mut at, &mut rows),
        );
        let n = b.local_ty.len();
        let root = |i: usize| match b.tags[i] {
            Tag::Read | Tag::Store | Tag::Ref | Tag::Drop | Tag::LoanEnd => {
                match b.view(b.data[i][0]).root {
                    Root::Local(l) => Some(l as usize).filter(|&l| l < n),
                    _ => None,
                }
            }
            _ => None,
        };
        let mut local_at = vec![0u32; n + 1];
        let mut stores = vec![0u32; n];
        for i in 0..b.len() {
            crate::ir::flow::charge(1);
            if let Some(l) = root(i) {
                local_at[l + 1] += 1;
                if b.tags[i] == Tag::Store && b.view(b.data[i][0]).whole() {
                    stores[l] += 1;
                }
            }
        }
        for l in 0..n {
            local_at[l + 1] += local_at[l];
        }
        let mut next = local_at.clone();
        let mut places = vec![0u32; local_at[n] as usize];
        for i in 0..b.len() {
            if let Some(l) = root(i) {
                places[next[l] as usize] = u32_of(i);
                next[l] += 1;
            }
        }
        Self {
            reads,
            at,
            rows,
            local_at,
            places,
            stores,
        }
    }

    // One indexed use, one resolved signature of bounded arity. A call
    // may use the same value twice with different parameter modes.
    fn reads_arg(&self, b: &Body, at: usize, role: Role) -> bool {
        matches!(role, Role::Arg(k) if k < 64 && b.tags[at] == Tag::Call
            && b.callee(at).as_ref().and_then(self.reads).is_some_and(|m| m & (1 << k) != 0))
    }

    fn users(&self, v: u32) -> &[(u32, Role)] {
        let v = v as usize;
        match (self.at.get(v), self.at.get(v + 1)) {
            (Some(&lo), Some(&hi)) => &self.rows[lo as usize..hi as usize],
            _ => &[],
        }
    }

    /// Whether `Ref` `r` is a shared reference to a part of a parameter's
    /// referent (a dereference, then fields and variant payloads) that is
    /// only lent ([`Self::lent`]).
    fn lent_part(&self, b: &Body, r: usize) -> bool {
        let place = b.view(b.data[r][0]);
        let mut steps = place.steps(b);
        b.data[r][1] & ref_word::MUT == 0
            && steps.next() == Some(Proj::Deref)
            && steps.all(|s| matches!(s, Proj::Field(_) | Proj::Variant(_)))
            && self.lent(b, u32_of(r))
    }

    /// Whether reference value `v` is only lent: each use reads through it,
    /// ends its loan, lends it to a call whose result is a primitive or
    /// `void` and so holds no reference to it (`ref.dep`), keeps it under
    /// a same-value coercion, or stores it as the one value of a local no
    /// closure captures, whose reads are in turn only lent. A use that
    /// stores it anywhere else, builds it into a value or returns it keeps
    /// the address. Each value and local is visited from its one source.
    fn lent(&self, b: &Body, v: u32) -> bool {
        self.users(v).iter().all(|&(j, role)| {
            crate::ir::flow::charge(1);
            let j = j as usize;
            match b.tags[j] {
                Tag::Store if role == Role::Consume => self.binding_lent(b, j, v),
                Tag::LoanEnd | Tag::Drop => b.view(b.data[j][0]).whole(),
                Tag::Read => read_through(b, j),
                Tag::Coerce => b.same_value_coercion(j) && self.lent(b, u32_of(j)),
                _ => lent_to_call(b, j, role) || self.reads_arg(b, j, role),
            }
        })
    }

    /// Whether `Store` `at` of `value` into a whole local makes a binding
    /// that is only lent ([`Self::lent`]).
    fn binding_lent(&self, b: &Body, at: usize, value: u32) -> bool {
        let place = b.view(b.data[at][0]);
        let Root::Local(l) = place.root else {
            return false;
        };
        let l = l as usize;
        let (Some(&lo), Some(&hi), Some(&1)) = (
            self.local_at.get(l),
            self.local_at.get(l + 1),
            self.stores.get(l),
        ) else {
            return false;
        };
        place.whole()
            && b.data[at][1] == value
            && !b.cap_local.iter().any(|c| c.raw() as usize == l)
            && self.places[lo as usize..hi as usize].iter().all(|&j| {
                crate::ir::flow::charge(1);
                let j = j as usize;
                let whole = b.view(b.data[j][0]).whole();
                match b.tags[j] {
                    Tag::Store => j == at,
                    Tag::Drop | Tag::LoanEnd => whole,
                    Tag::Read if whole => self.lent(b, u32_of(j)),
                    Tag::Read => read_through(b, j),
                    _ => false,
                }
            })
    }
}

/// Whether `Read` `at` dereferences its place's root first.
fn read_through(b: &Body, at: usize) -> bool {
    let place = b.view(b.data[at][0]);
    place.steps(b).next() == Some(Proj::Deref)
}

/// Whether instruction `at`, using a reference in `role`, is a call that
/// lends it and whose result is a primitive or `void`.
fn lent_to_call(b: &Body, at: usize, role: Role) -> bool {
    let t = b.ty[at];
    b.tags[at] == Tag::Call
        && matches!(role, Role::Arg(_))
        && (t == Ty::VOID || hd_types::Prim::ALL.iter().any(|&p| Ty::prim(p) == t))
}

/// A read-through-use index shared by parameter promotion, lending and its
/// verifier. Each distinct projection record is scanned once, even when many
/// instructions reuse it: expected O(instructions + distinct projection words).
#[derive(Default)]
pub(super) struct ReadThroughUses {
    places: hd_base::HashMap<u32, bool>,
}

impl ReadThroughUses {
    pub(super) fn permits(&mut self, b: &Body, at: usize, value: u32) -> bool {
        crate::ir::flow::charge(1);
        let tag = b.tags[at];
        if matches!(
            tag,
            Tag::Read | Tag::Store | Tag::Ref | Tag::Drop | Tag::LoanEnd
        ) {
            let word = b.data[at][0];
            let place = b.view(word);
            if place.root == Root::Value(value) {
                return match tag {
                    Tag::Read => *self.places.entry(word).or_insert_with(|| {
                        let mut steps = place.steps(b).inspect(|_| crate::ir::flow::charge(1));
                        steps.next() == Some(Proj::Deref)
                            && steps.all(|s| matches!(s, Proj::Field(_) | Proj::Variant(_)))
                    }),
                    Tag::Drop | Tag::LoanEnd => place.whole(),
                    _ => false,
                };
            }
        }
        tag == Tag::Match && b.data[at][0] == value
    }
}

/// Body `b` with each parameter in `mask` ([`read_only_params`]) taking
/// its referent by value: the local's type is `referent` of its reference
/// type, and each `Read [*$l rest]` reads `[$l rest]`. A read of all of
/// `$l` reads the referent, and a read through it, `[*%v rest]`, reads
/// `[%v rest]`.
#[must_use]
pub fn promote(b: &Body, mask: u64, referent: impl Fn(Ty) -> Ty) -> Body {
    let mut out = b.clone();
    let params = super::params(b);
    let promoted: Vec<u32> = (params.iter().enumerate())
        .filter(|&(k, _)| mask & (1 << k) != 0)
        .map(|(_, &l)| l)
        .collect();
    for &l in &promoted {
        out.local_ty[l as usize] = referent(b.local_ty[l as usize]);
    }
    // The whole reads of a promoted local, which now read its referent.
    // cost: indexed whole-read membership keeps ABI replay linear, rather
    // than rescanning every earlier parameter read for each projection.
    let mut whole = vec![false; b.len()];
    for i in 0..b.len() {
        crate::ir::flow::charge(1);
        if b.tags[i] != Tag::Read {
            continue;
        }
        let Some(p) = b.decode_place(b.data[i][0]) else {
            continue;
        };
        crate::ir::flow::charge(p.proj.len());
        if let crate::ir::PlaceRoot::Local(l) = p.root
            && p.proj.is_empty()
            && promoted.contains(&l.raw())
        {
            out.ty[i] = referent(b.ty[i]);
            whole[i] = true;
        }
    }
    for i in 0..b.len() {
        crate::ir::flow::charge(1);
        if b.tags[i] != Tag::Read {
            continue;
        }
        let Some(mut p) = b.decode_place(b.data[i][0]) else {
            continue;
        };
        crate::ir::flow::charge(p.proj.len());
        let through = match p.root {
            crate::ir::PlaceRoot::Local(l) => promoted.contains(&l.raw()),
            crate::ir::PlaceRoot::Value(v) => whole.get(v.0 as usize).copied().unwrap_or(false),
            _ => false,
        };
        if !through || p.proj.first() != Some(&Proj::Deref) {
            continue;
        }
        p.proj.remove(0);
        out.data[i][0] = match p.words() {
            None => match p.root {
                crate::ir::PlaceRoot::Local(l) => l.raw() | place::BARE_LOCAL,
                _ => unreachable!("only a local's place has no record"),
            },
            Some(words) => {
                let at = u32::try_from(out.extra.len()).expect("extra");
                out.extra.push(u32::try_from(words.len()).expect("place"));
                out.extra.extend(words);
                at
            }
        };
    }
    out
}

/// The arguments of `Call` `call` of `b` whose values the passes keep
/// alive over the call (bit k: argument k): each a `Ref` of a frame local
/// (`ref_word::FRAME`), or one that takes its local's count
/// (`ref_word::TAKES`), as `make().method()` lends the temporary. A
/// promoted copy lends a value with counted parts with no count only
/// there: the frame local's `Drop`, or the taking `Ref`'s own, which
/// releases the value it moved out of the local, follows the call. Any
/// other `Ref` may outlive its local's `Drop`, which can come before the
/// call.
#[must_use]
pub fn held_args(b: &Body, call: usize) -> u64 {
    use crate::ir::ref_word::{FRAME, TAKES};
    if b.tags[call] != Tag::Call {
        return 0;
    }
    let args = b.call_args(call);
    arg_mask(args, |_, v| {
        Ref(v).as_inst().is_some_and(|i| {
            let i = i.0 as usize;
            b.tags[i] == Tag::Ref && b.data[i][1] & (FRAME | TAKES) != 0
        })
    })
}

/// The bit `k` of the mask is set when `pred(k, args[k])` holds, over the
/// first 64 arguments (the width of a call's argument masks).
#[must_use]
pub fn arg_mask(args: &[u32], mut pred: impl FnMut(usize, u32) -> bool) -> u64 {
    args.iter()
        .enumerate()
        .take(64)
        .filter(|&(k, &v)| pred(k, v))
        .fold(0, |mask, (k, _)| mask | 1 << k)
}

/// What [`promotable_args_in`] reads of a whole body, made once for all its
/// call sites: whether it has a suspension point, and the [`Census`] of
/// its `Ref`s' uses. A caller that asks per call site of an unchanging
/// body makes one, so `n` calls cost one pass over the body, not `n`.
pub struct Promotion {
    suspends: bool,
    census: Census,
}

impl Promotion {
    #[must_use]
    pub fn new(b: &Body) -> Self {
        Self {
            suspends: b.tags.iter().any(|&t| t.is_await()),
            census: Census::new(b),
        }
    }
}

/// Arguments eligible for promotion, using `b`'s shared [`Promotion`]
/// facts: each argument is one census lookup.
#[must_use]
pub fn promotable_args_in(b: &Body, call: usize, facts: &Promotion) -> u64 {
    if !matches!(b.tags[call], Tag::Call | Tag::DefaultCall) || facts.suspends {
        return 0;
    }
    let args = crate::inline::arguments(b, call);
    arg_mask(args, |_, v| {
        census_work(1);
        Ref(v).as_inst().is_some_and(|i| {
            lent_ref_with(b, i.0 as usize, call, Some(&facts.census), false)
                .is_some_and(|steps| steps == Steps::InPlace)
        })
    })
}

/// Whether `Ref` `i` of `b` is a read-only reference to a part of a local
/// no closure captures, used once by instruction `user` and otherwise only
/// dropped: the reference a promoted argument replaces with its value.
/// One that takes its local's count (`ref_word::TAKES`, a temporary's
/// `Ref` at its last access) then moves the value out of the local, and
/// its `Drop` releases it; it is the local's only `Ref`, so the local
/// lives in no cell.
#[must_use]
pub fn promotable_ref(b: &Body, i: usize, user: usize) -> bool {
    lent_ref(b, i, user).is_some_and(|steps| steps == Steps::InPlace)
}

/// How far the place of a lent `Ref` ([`lent_ref`]) goes from its local.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Steps {
    /// Fields and variant payloads only: a part of the local.
    InPlace,
    /// A dereference too: a part of what a reference refers to.
    Deref,
}

/// The existing one-call reference-use proof, indexed once for all sites
/// in an immutable caller. `Drop`s and `LoanEnd`s do not add another use.
pub(super) struct Census {
    captured: Vec<bool>,
    addresses: Vec<u32>,
    counts: Vec<(u32, usize)>,
}

thread_local! {
    static CENSUS_WORK: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Counts, on this thread while `run` runs, each instruction and operand
/// a [`Census`] reads and each argument a promotion check looks up.
pub fn count_census<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&CENSUS_WORK, run)
}

fn census_work(n: usize) {
    hd_base::work::tally(&CENSUS_WORK, n);
}

impl Census {
    pub(super) fn new(b: &Body) -> Self {
        census_work(b.len());
        let mut out = Self {
            captured: vec![false; b.local_ty.len()],
            addresses: vec![0; b.local_ty.len()],
            counts: vec![(0, 0); b.len()],
        };
        for l in &b.cap_local {
            crate::ir::flow::charge(1);
            out.captured[l.idx()] = true;
        }
        let mut ops = Vec::new();
        for i in 0..b.len() {
            crate::ir::flow::charge(1);
            if b.tags[i] == Tag::Ref
                && let Root::Local(l) = b.view(b.data[i][0]).root
            {
                out.addresses[l as usize] += 1;
            }
            if matches!(b.tags[i], Tag::Drop | Tag::LoanEnd) {
                continue;
            }
            super::operands(b, i, &mut ops);
            for op in &ops {
                crate::ir::flow::charge(1);
                let entry = &mut out.counts[op.value as usize];
                entry.0 += 1;
                entry.1 = i;
            }
        }
        out
    }
}

/// [`promotable_ref`]'s test, with how far the place goes; `None` when the
/// `Ref` is no such reference. A place with an element or a dereference
/// in it is one only an inlined copy may read by value
/// ([`inline_args`]).
fn lent_ref(b: &Body, i: usize, user: usize) -> Option<Steps> {
    lent_ref_with(b, i, user, None, false)
}

/// The `Ref` `Call` `call`'s first argument is ([`reference_source`], each
/// link used once by the next), a `&mut` with [`promotable_ref`]'s proof
/// but for the change, taking no count, in a body with no suspension
/// point: a list change may read its place and store the result back. One
/// census lookup a link.
#[must_use]
pub fn changed_in_place(b: &Body, call: usize, facts: &Promotion) -> Option<usize> {
    let (mut user, mut v) = (call, Ref(*b.call_args(call).first()?).as_inst()?.0 as usize);
    while let Some(x) = link(b, v) {
        census_work(1);
        (facts.census.counts[x] == (1, v)).then_some(())?;
        (user, v) = (v, x);
    }
    let ok = !facts.suspends && b.data[v][1] & crate::ir::ref_word::TAKES == 0;
    (ok && lent_ref_with(b, v, user, Some(&facts.census), true) == Some(Steps::InPlace))
        .then_some(v)
}

/// The value `v` reads all of or coerces, of `v`'s type.
fn link(b: &Body, v: usize) -> Option<usize> {
    let x = match *b.tags.get(v)? {
        Tag::Read if b.view(b.data[v][0]).whole() => b.view(b.data[v][0]).value()? as usize,
        Tag::Coerce => Ref(b.data[v][0]).as_inst()?.0 as usize,
        _ => return None,
    };
    (b.ty.get(x) == Some(&b.ty[v])).then_some(x)
}

fn lent_ref_with(
    b: &Body,
    i: usize,
    user: usize,
    facts: Option<&Census>,
    changes: bool,
) -> Option<Steps> {
    let flags = b.data[i][1];
    if b.tags[i] != Tag::Ref || (!changes && flags & crate::ir::ref_word::MUT != 0) {
        return None;
    }
    let p = b.view(b.data[i][0]);
    let Root::Local(l) = p.root else {
        return None;
    };
    if facts.map_or_else(
        || b.cap_local.iter().any(|c| c.raw() == l),
        |facts| facts.captured[l as usize],
    ) {
        return None;
    }
    let steps = p.steps(b).fold(Steps::InPlace, |s, step| match step {
        Proj::Field(_) | Proj::Variant(_) => s,
        Proj::Deref => Steps::Deref,
    });
    let addressed = |j: usize| {
        j != i
            && b.tags[j] == Tag::Ref
            && matches!(b.view(b.data[j][0]).root, Root::Local(m) if m == l)
    };
    if flags & crate::ir::ref_word::TAKES != 0
        && facts.map_or_else(
            || (0..b.len()).any(addressed),
            |facts| facts.addresses[l as usize] > 1,
        )
    {
        return None;
    }
    if let Some(facts) = facts {
        return (facts.counts[i] == (1, user)).then_some(steps);
    }
    let mut ops = Vec::new();
    let mut seen = 0;
    for j in 0..b.len() {
        super::operands(b, j, &mut ops);
        let n = ops.iter().filter(|o| o.value as usize == i).count();
        if n == 0 {
            continue;
        }
        if j == user {
            seen += n;
        } else if !matches!(b.tags[j], Tag::Drop | Tag::LoanEnd) {
            return None;
        }
    }
    (seen == 1).then_some(steps)
}

#[cfg(test)]
mod projection_work_tests {
    use super::*;
    use crate::ir::{BodyKind, Place, PlaceRoot, TirBuilder, local_flags, ref_word};
    use hd_base::{DefId, NodeIdx, Symbol};

    #[test]
    fn repeated_parameter_reads_visit_their_own_users() -> Result<(), String> {
        for (width, depth) in [(100, 20), (1_000, 20), (1_000, 1_000)] {
            for escape in [false, true] {
                let n = NodeIdx::NONE;
                let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
                let block = b.open_block();
                let p = b.local(Ty::STRING, Symbol::NONE, local_flags::PARAM, n);
                for k in 0..width {
                    let value = b.get(p, crate::ir::ReadMode::Copy, Ty::STRING, n);
                    let mut proj = vec![Proj::Deref];
                    proj.extend(std::iter::repeat_n(Proj::Field(0), depth));
                    let place = b.place(&Place {
                        root: PlaceRoot::Value(value),
                        proj,
                    });
                    b.emit(
                        Tag::Read,
                        place,
                        crate::ir::ReadMode::Use as u32,
                        Ty::STRING,
                        n,
                    );
                    if escape && k + 1 == width {
                        b.call(
                            &crate::ir::Callee::Item {
                                def: DefId::from_raw(2),
                                targs: hd_types::TyList::EMPTY,
                            },
                            &[value],
                            crate::ir::Providers::None,
                            Ty::VOID,
                            n,
                        );
                    }
                }
                let root = b.close_block(block, None, Ty::VOID, n);
                let body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
                for through in [false, true] {
                    let (mask, work) = crate::ir::flow::work::measure(|| {
                        reading_params(&body, 1, through, &|_| None)
                    });
                    assert_eq!(mask, u64::from(!escape));
                    // One body census, one user edge and one projection walk
                    // per whole read, even at width 1000 and depth 1000.
                    assert_eq!(
                        work,
                        body.len() + width * (depth + 3) + usize::from(escape) * 2
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn replaying_promotion_indexes_each_whole_read_in_linear_work() -> Result<(), String> {
        for (width, depth) in [(100, 20), (1_000, 20)] {
            let n = NodeIdx::NONE;
            let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let block = b.open_block();
            let p = b.local(Ty::STRING, Symbol::NONE, local_flags::PARAM, n);
            let mut projected = Vec::new();
            for _ in 0..width {
                let value = b.get(p, crate::ir::ReadMode::Copy, Ty::STRING, n);
                let mut proj = vec![Proj::Deref];
                proj.extend(std::iter::repeat_n(Proj::Field(0), depth));
                let place = b.place(&Place {
                    root: PlaceRoot::Value(value),
                    proj,
                });
                projected.push(b.emit(
                    Tag::Read,
                    place,
                    crate::ir::ReadMode::Use as u32,
                    Ty::STRING,
                    n,
                ));
            }
            let root = b.close_block(block, None, Ty::VOID, n);
            let body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
            let (copy, work) = crate::ir::flow::work::measure(|| promote(&body, 1, |_| Ty::STRING));
            assert_eq!(work, 2 * body.len() + 2 * width * (depth + 1));
            for value in projected {
                let place = copy
                    .decode_place(copy.data[value.0 as usize][0])
                    .ok_or("missing projection")?;
                assert_eq!(place.proj, vec![Proj::Field(0); depth]);
            }
        }
        Ok(())
    }

    #[test]
    fn shared_projection_width_and_depth_are_indexed_once() -> Result<(), String> {
        for (width, depth) in [(1_000, 20), (10_000, 20), (1_000, 1_000)] {
            let n = NodeIdx::from_raw(1);
            let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let block = b.open_block();
            let local = b.local(Ty::STRING, Symbol::NONE, local_flags::PARAM, n);
            let local_place = b.place(&Place::local(local));
            let reference = b.emit(Tag::Ref, local_place, ref_word::LOCAL, Ty::I32, n);
            let mut proj = vec![Proj::Deref];
            proj.extend(std::iter::repeat_n(Proj::Field(0), depth));
            let projected = b.place(&Place {
                root: PlaceRoot::Value(reference),
                proj,
            });
            let mut reads = Vec::new();
            for _ in 0..width {
                reads.push(b.emit(
                    Tag::Read,
                    projected,
                    crate::ir::ReadMode::Use as u32,
                    Ty::STRING,
                    n,
                ));
            }
            let root = b.close_block(block, None, Ty::VOID, n);
            let body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
            let mut index = ReadThroughUses::default();
            let ((), visits) = crate::ir::flow::work::measure(|| {
                for r in reads {
                    assert!(index.permits(&body, r.0 as usize, reference.0));
                }
            });
            assert_eq!(visits, width + depth + 1);
        }
        Ok(())
    }

    /// `n` locals, each changed by a call through `&mut`, as an inlined
    /// `self` passes it: `Ref`, a whole read of it, an identity coercion.
    /// Every third `Ref` has a second use, and every third local a
    /// closure captures: those keep their address. One census for the
    /// body, then one lookup a link: linear work.
    #[test]
    fn a_changed_reference_follows_its_links_in_linear_work() -> Result<(), String> {
        use crate::ir::{Callee, Coercion, Providers, ReadMode, ref_word};
        for n in [100_u32, 1_000] {
            let none = NodeIdx::NONE;
            let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let block = b.open_block();
            let callee = Callee::Item {
                def: DefId::from_raw(2),
                targs: hd_types::TyList::EMPTY,
            };
            let mut calls = Vec::new();
            for k in 0..n {
                let l = b.local(Ty::STRING, Symbol::NONE, 0, none);
                let place = b.place(&Place::local(l));
                let mode = ref_word::LOCAL | ref_word::MUT;
                let r = b.emit(Tag::Ref, place, mode, Ty::I32, none);
                let whole = b.place(&Place {
                    root: PlaceRoot::Value(r),
                    proj: Vec::new(),
                });
                let read = b.emit(Tag::Read, whole, ReadMode::Use as u32, Ty::I32, none);
                let arg = b.coerce(Coercion::Identity, crate::ir::NONE, read, Ty::I32, none);
                let call = b.call(&callee, &[arg], Providers::None, Ty::VOID, none);
                calls.push((call, r, k % 3));
                if k % 3 == 1 {
                    b.call(&callee, &[r], Providers::None, Ty::VOID, none);
                }
            }
            let root = b.close_block(block, None, Ty::VOID, none);
            let mut body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
            body.cap_local = (0..n)
                .filter(|k| k % 3 == 2)
                .map(hd_base::LocalId::from_raw)
                .collect();
            body.cap_mode = vec![crate::ir::CaptureMode::Shared; body.cap_local.len()];
            let (found, work) = count_census(|| {
                let facts = Promotion::new(&body);
                (calls.iter())
                    .map(|&(call, _, _)| changed_in_place(&body, call.0 as usize, &facts))
                    .collect::<Vec<_>>()
            });
            for (&(_, r, kind), got) in calls.iter().zip(found) {
                assert_eq!(got, (kind == 0).then_some(r.0 as usize));
            }
            // The census, then up to two links a call.
            assert!(work <= u64::try_from(body.len()).expect("len") + 2 * u64::from(n));
        }
        Ok(())
    }
}
