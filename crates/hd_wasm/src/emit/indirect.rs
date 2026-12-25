//! Parameters and results passed by address (#2031, steps 1 to 4;
//! rustc's `PassMode::Indirect` with `rustc_codegen_ssa`'s
//! `OperandValue::Ref`, and its `sret` pointer for a result). This module
//! decides which go so; the emitter (`selfhost/src/emit/indirect.hd`, whose
//! functions the names below without a link are) writes the code.
//!
//! A struct, tuple or enum of more than [`crate::layout::INDIRECT`] values
//! ([`crate::layout::by_address`]) passes to an instance's
//! *worker*, `Sym::Part(key, Part::Indirect)`, as one `i32`: the address of
//! its bits in the shadow stack (memory [`HEAP`]). The worker keeps the
//! parameter there, as rustc keeps an indirect argument as its place: a
//! field read loads only the leaves it reads, and a field that is itself
//! indirect and only passed on to another worker passes as the address
//! plus its offset, with nothing loaded. So forwarding a value costs one
//! address whatever its size.
//!
//! Two conversions keep every other site on the leaf form, as GHC's
//! worker/wrapper split does:
//!
//! - *spill*: a direct call whose argument is leaves stores them into a
//!   block it reserves on the shadow stack around the call;
//! - *load*: a read, whole or of a field, that is neither passed on nor
//!   copied into a block loads its leaves.
//!
//! The instance's own symbol, `Sym::Inst(key)`, stays the leaf ABI: a
//! wrapper that spills its parameters and calls the worker. Tables,
//! vtables, adapters, closures, drives and host rows keep calling it
//! unchanged; final linking drops it when only direct calls remain.
//!
//! A result of such a type is written into a block its caller provides,
//! whose address the worker takes last; the worker returns nothing.
//! `place_result` plans the worker's tail: a struct or tuple
//! literal there writes each field in place, and a field that is itself
//! a call to such a worker passes it the block's address plus the field's
//! offset, so building a value nested by value costs each function one
//! address whatever its size. A caller whose call is not written in place
//! reserves the block around the call; when the call right after takes
//! the result by address it passes the block on (`kept_results`),
//! else it loads the leaves (the *load* conversion again).
//!
//! A local of such a type kept in memory (step 3, rustc's
//! `LocalRef::Place`) lives in a slot of one *frame block* on the shadow
//! stack, reserved at the function's entry and given back at every exit
//! (`frame_locals`). Its store writes a literal
//! or a worker's result in place, copies a value read from memory with
//! one `memory.copy`, or stores leaves; a read of it, whole or of fields,
//! is an address like a parameter's.
//!
//! A parameter keeps the address form when every use of it is a read,
//! whole or of its fields ([`params`]): a whole read that is the result
//! or a worker's argument is one `memory.copy` or the address itself
//! (rustc's `OperandValue::Ref`, Go's `Move`). A parameter stored to,
//! borrowed or captured stays leaves. The ownership passes write no
//! `Drop` or `LoanEnd` for a type that counts nothing and holds nothing
//! to drop.
//!
//! A parameter whose type holds counted references (step 4,
//! [`crate::layout::by_address`]) passes by address too when the instance
//! owns it: its counts move with its bits, and its `Drop` or exit release
//! counts it from the address: the open drop over its fields
//! (`hd_layout::shims`, Swift's value-witness `destroy`), skipping a field
//! a move took out under that field's flag (rustc's drop elaboration; the
//! flags are TIR's, `hd_tir::own::drop_flags`, read by
//! `mem_release`). A result of such
//! a type is written into its caller's block, and a frame local of one
//! kept in memory is released from its slot while its whole path's flag
//! is set (step 4b); a whole move of it clears the flag, and a whole copy to a
//! callee that owns it is one `memory.copy` into the call's block, whose
//! counts the type's retain glue takes from the address
//! (`crate::rt::Helper::RetainFields`, Swift's `initializeWithCopy`).
//!
//! A type that holds a `Drop` hook is released the same way (#2031,
//! `released`): its in-place release shim runs each hook on the
//! value where it lives, and the open drop skips a hook a moved field
//! rules out under that field's flag. Cost:
//! [`params`] visits the
//! callee's body once, memoized per instance; `forwarded` and
//! `kept_results` visit only the sub-body being emitted, and the
//! value use counts they and `place_result` read are counted once
//! per body, shared by its instances and closures (`slot_uses`),
//! so a body with n closures costs O(its size), not n times that.

use std::sync::Arc;

use hd_base::{HashMap, InstId};
use hd_mono::{Sub, subst};
use hd_tir::ir::{PlaceRoot, Proj, ReadMode, Tag};

use super::{Input, param_locals};
use crate::layout::{Mem, by_address};
use crate::module::Module;

/// What an instance's worker takes or gives by address: per parameter
/// local, in order, the layout of each one that passes by address, and
/// the layout of its result when it writes the result into a block its
/// caller provides (`sret`, step 2 of #2031), whose address is then the
/// worker's last parameter and the worker returns nothing.
pub(crate) struct Abi {
    pub(crate) params: Arc<[Option<Mem>]>,
    pub(crate) ret: Option<Mem>,
}

/// An instance's worker ABI, shared.
pub(crate) type Params = Arc<Abi>;

/// Each instance's worker ABI, which its emission and its callers' read,
/// computed on the task's threads before any is emitted, by instance
/// index. Cost: one computation per instance, as each instance's
/// emission made before, and one slot per instance of the table.
pub(crate) fn prepare(input: &Input<'_>, m: &mut Module) {
    let mut all = vec![None; input.collected.table.item.len()];
    for (id, p) in hd_sched::par_map(input.order, |&id| (id, compute(input, id))) {
        all[id.idx()] = p;
    }
    m.facts_mut().indirect_params = all;
}

fn compute(input: &Input<'_>, id: InstId) -> Option<Params> {
    let t = &input.collected.table;
    if t.sub[id.idx()] != Sub::Body(0) {
        return None;
    }
    let item = t.item[id.idx()];
    if input.env.suspends(item) {
        return None;
    }
    let b = (input.body)(id)?;
    let ret = compute_ret(input, b, id);
    let params = compute_params(input, b);
    if params.is_none() && ret.is_none() {
        return None;
    }
    let params = params.unwrap_or_else(|| param_locals(b).iter().map(|_| None).collect());
    Some(Arc::new(Abi { params, ret }))
}

/// The result's layout when instance `id`, a plain function, returns a
/// value [`by_address`] keeps. A facts, handle or init body
/// keeps its result in a cell, and a coinductive flag method returns
/// its flag early: those keep the leaf result.
fn compute_ret(input: &Input<'_>, b: &hd_tir::ir::Body, id: InstId) -> Option<Mem> {
    let t = &input.collected.table;
    if b.kind != hd_tir::ir::BodyKind::Fn || input.collected.whole.cyclic.contains(&t.key[id.idx()])
    {
        return None;
    }
    let (item, args) = (t.item[id.idx()], t.args[id.idx()]);
    let ret = subst(input.pool, input.env, item, args, input.env.ret(item)?);
    if !by_address(input.pool, input.env, ret).ok()? {
        return None;
    }
    crate::layout::mem(input.pool, input.env, ret).ok()
}

fn compute_params(input: &Input<'_>, b: &hd_tir::ir::Body) -> Option<Arc<[Option<Mem>]>> {
    let (pool, env) = (input.pool, input.env);
    let locals = param_locals(b);
    // A counted parameter passes by address whether the callee owns it
    // or not (rustc's `PassMode::Indirect` for any by-value argument
    // over two pointers). An owned one's count arrives with its bits, and
    // its drop releases them from the address (`mem_release`); a lent
    // one (`layout::Pass::Borrowed`) is the caller's place, which neither
    // side counts, and its drops stand under `ParamOwned`, false for it.
    // Leaves would cost each call O(the value's size) (#2399).
    let mut found: HashMap<usize, Mem> = HashMap::default();
    let mut counted: HashMap<usize, hd_types::Ty> = HashMap::default();
    for &l in &locals {
        let ty = b.local_ty[l.idx()];
        if matches!(by_address(pool, env, ty), Ok(true))
            && let Ok(m) = crate::layout::mem(pool, env, ty)
        {
            if crate::layout::tracked(pool, env, ty) || crate::layout::holds_drop(pool, env, ty) {
                counted.insert(l.idx(), ty);
            }
            found.insert(l.idx(), m);
        }
    }
    if found.is_empty() {
        return None;
    }
    for c in &b.cap_local {
        found.remove(&c.idx());
    }
    for i in 0..b.tags.len() {
        if found.is_empty() {
            return None;
        }
        let tag = b.tags[i];
        if !matches!(
            tag,
            Tag::Read | Tag::Store | Tag::Ref | Tag::Drop | Tag::LoanEnd
        ) {
            continue;
        }
        let Some(p) = b.decode_place(b.data[i][0]) else {
            continue;
        };
        let PlaceRoot::Local(l) = p.root else {
            continue;
        };
        // A read, whole or of fields, is the address plus the path's
        // offset (`mem_read`): a whole one passes on as the address
        // or is copied with one `memory.copy`.
        let fields = p.proj.iter().all(|s| matches!(s, Proj::Field(_)));
        let kept = match (tag, counted.get(&l.idx())) {
            (Tag::Read, None) => fields,
            // Its drops, whole or of fields (`hd_tir::own::elaborate`),
            // release from the address.
            (Tag::Drop, Some(_)) => fields,
            // A move out of a counted one is skipped by its drop: a whole
            // move clears its TIR flag, and a field move is elaborated
            // only through fields passed by address, so every proper
            // prefix of the path must be one.
            (Tag::Read, Some(&ty)) if b.data[i][1] == ReadMode::Move as u32 => {
                fields && moves_through_addresses(pool, env, ty, &p.proj)
            }
            (Tag::Read, Some(_)) => fields,
            _ => false,
        };
        if !kept {
            found.remove(&l.idx());
        }
    }
    if found.is_empty() {
        return None;
    }
    Some(locals.iter().map(|l| found.remove(&l.idx())).collect())
}

/// Whether each proper prefix of field path `proj` into a value of `ty`
/// names a field passed by address ([`by_address`]), so a drop that skips
/// the moved field elaborates only address fields' plans. O(the path).
fn moves_through_addresses(
    pool: &hd_types::InternPool,
    env: &dyn hd_mono::ProgramEnv,
    ty: hd_types::Ty,
    proj: &[Proj],
) -> bool {
    let mut t = ty;
    for (n, s) in proj.iter().enumerate() {
        let Proj::Field(f) = s else {
            return false;
        };
        if n + 1 == proj.len() {
            return true;
        }
        let Ok(ms) = crate::layout::members(pool, env, t) else {
            return false;
        };
        let Some(&u) = ms.tys.get(*f as usize) else {
            return false;
        };
        if !matches!(by_address(pool, env, u), Ok(true)) {
            return false;
        }
        t = u;
    }
    true
}
