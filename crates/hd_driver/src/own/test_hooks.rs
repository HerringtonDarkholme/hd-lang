//! Checks `tests/unit` arms inside a build (feature `testing`). A test
//! arms them on its thread; a build it starts takes them into its `Run`
//! ([`armed`]), so every thread the build's passes run on reads the same
//! state: a walk or an ownership pass may run on a pool thread
//! (`hd_sched::par_map`), which the arming thread's locals never reach.
//! What a check counts is the build's (`Counters`); an unarmed build pays
//! one flag read per hook.
//!
//! - `verify_stored`: a body taken from the store passes the owned
//!   verifier in any build ([`verify_stored_bodies`],
//!   `Counters::stored_verified`), as it does in a verifying one.
//! - `metadata::verify_checked_variants` and `metadata::verify_fresh`:
//!   equivalent IR variants and corrupted ownership metadata of real
//!   bodies are accepted and rejected as they should be
//!   ([`arm_metadata_checks`]).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use hd_mono::ProgramEnv;
use hd_tir::ir::Body;

use super::{ProgramTables, Run, lock};

/// The checks armed on one test thread, shared with each build it starts.
#[derive(Default)]
pub(crate) struct Armed {
    hide_guards: AtomicBool,
    verify_stored: AtomicBool,
    call_effects: AtomicBool,
    calls: Mutex<Vec<CallEffect>>,
    prices: AtomicBool,
    priced: Mutex<Vec<Price>>,
    wire_reasons: AtomicBool,
    reworded: Mutex<Vec<String>>,
    link_layouts: AtomicBool,
    relaid: Mutex<Vec<String>>,
    /// The read kinds left out of every record, one bit each by wire
    /// order ([`forget_reads`]).
    forget: std::sync::atomic::AtomicU16,
    #[cfg(not(target_arch = "wasm32"))]
    metadata: metadata::State,
}

thread_local! {
    static ARMED: Arc<Armed> = Arc::default();
}

/// This thread's armed checks, for a run it starts (`Run::armed`).
pub(crate) fn armed() -> Arc<Armed> {
    ARMED.with(Arc::clone)
}

/// Check the byte round trip in the reading run, which supplies the
/// actual type arguments for each instance from its key.
pub(super) fn verify_wire(run: &Run<'_>, body: &Body, args: hd_types::TyList, wire: &[u8]) {
    if run.armed.verify_stored.load(Ordering::Relaxed) {
        let (again, _) = hd_tir::wire::write_body_knowing(
            body,
            &run.pool,
            &run.paths,
            &run.syms,
            run.pool.list_items(args),
        )
        // ruled out: this exact body just decoded from a successfully stored wire.
        .expect("encodes");
        assert_eq!(wire, again.as_slice(), "{}", run.names().path(body.item));
    }
}

/// Whether a build verifies each body it takes from the store
/// (`Run::take_stored`) though it verifies no other, as
/// [`verify_stored_bodies`] armed it; then, that the body is in the form
/// the store keeps, and its metadata checks.
pub(crate) fn verify_stored(run: &Run<'_>, p: &ProgramTables, body: &Body) -> bool {
    if !run.armed.verify_stored.load(Ordering::Relaxed) {
        return false;
    }
    // Both concrete instances and generic templates have an elaborated
    // cache form. Only a generic owner may keep an unmarked template;
    // verify_owned still checks invariant 24 for each marked instance.
    let template = !body.instance
        && run.with_env(p, |env| {
            let owner = ProgramEnv::generics_owner(env, body.item);
            !ProgramEnv::generic_rows(env, owner).is_empty()
        });
    assert!(
        body.phase == hd_tir::ir::Phase::Elaborated && (body.instance || template),
        "stored `{}`: {:?}, instance {}",
        run.names().path(body.item),
        body.phase,
        body.instance
    );
    #[cfg(not(target_arch = "wasm32"))]
    run.with_env(p, |env| metadata::verify_fresh(&run.armed, env, body));
    true
}

/// Whether owning a component on a task leaves the assumptions it found
/// and this thread's owning flag as they were, when it ends and when it
/// panics (#3296), and whether a task of its own, as a nested walk's
/// `Env` has, starts with none: the outer component's remaining members
/// are owned under the same assumptions.
#[must_use]
pub fn nested_owning_keeps_assumptions() -> bool {
    use super::{OWNING, OwnTask, Owning};
    let member = (hd_base::DefId::from_raw(7), hd_types::TyList::EMPTY);
    let task = OwnTask::default();
    let outer = Owning::enter(&task);
    task.assume_member(member, 0b101);
    let nested = OwnTask::default();
    let inner = Owning::enter(&nested);
    let inner_fresh = nested.assumed(member).is_none() && OWNING.get();
    nested.assume_member(member, 1);
    drop(inner);
    let after_inner = task.assumed(member) == Some(0b101) && OWNING.get();
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _inner = Owning::enter(&task);
        task.assume_member(member, 2);
        panic!("a nested component's passes stop");
    }))
    .is_err();
    let after_panic = task.assumed(member) == Some(0b101) && OWNING.get();
    drop(outer);
    let after_outer = !OWNING.get() && task.assumed(member).is_none();
    inner_fresh && after_inner && unwound && after_panic && after_outer
}

pub use super::reuse::Kind as ReadKind;

/// Simulate removing the guard intrinsic without editing any caller.
pub fn hide_thread_guards(hide: bool) {
    ARMED.with(|a| a.hide_guards.store(hide, Ordering::Relaxed));
}

pub(crate) fn hide_guards(run: &Run<'_>) -> bool {
    run.armed.hide_guards.load(Ordering::Relaxed)
}

/// Leaves read kind `kind` out of every record the next builds on this
/// thread store, or none with `None`: as if each read of it went
/// unrecorded. A build that rechecks its cache hits then finds the
/// stale reuse an edit to such a read's answer leaves (#3303).
pub fn forget_reads(kind: Option<ReadKind>) {
    let bits = kind.map_or(0, |k| 1u16 << (k as u8));
    ARMED.with(|a| a.forget.store(bits, Ordering::Relaxed));
}

/// Whether a run's records leave out read kind `kind` ([`forget_reads`]).
pub(crate) fn forgets(run: &Run<'_>, kind: ReadKind) -> bool {
    run.armed.forget.load(Ordering::Relaxed) & (1 << (kind as u8)) != 0
}

/// Verifies each body that the next builds on this thread take from the
/// store, which they count (`Counters::stored_verified`).
pub fn verify_stored_bodies() {
    ARMED.with(|a| a.verify_stored.store(true, Ordering::Relaxed));
}

#[cfg(not(target_arch = "wasm32"))]
pub mod metadata {
    use std::sync::Mutex;

    use hd_tir::ir::{
        Body, NONE, ReadMode, Root, Storage, Tag, Topology, count, local_flags, place, ref_word,
        return_word, u32_of,
    };
    use hd_tir::own::{BatchInsert, insert_batch};

    use super::{Armed, lock};

    /// The armed checks' counts, per check, while armed. A check holds
    /// its lock while it runs, so two passes never run one twice.
    #[derive(Default)]
    pub(crate) struct State {
        corrupted: Mutex<Option<[usize; 11]>>,
        checked_variants: Mutex<Option<[usize; 2]>>,
    }

    pub(crate) fn verify_checked_variants(
        armed: &Armed,
        env: &dyn hd_tir::own::OwnCx,
        body: &Body,
    ) {
        let mut slot = lock(&armed.metadata.checked_variants);
        let Some(counts) = slot.as_mut() else {
            return;
        };

        if counts[0] == 0 && body.tags.contains(&Tag::Loop) {
            let topo = Topology::new(body);
            for (i, &tag) in body.tags.iter().enumerate() {
                if tag != Tag::Match || topo.loop_of[i] == NONE {
                    continue;
                }
                // A match's record is its decision block, then one block
                // per arm.
                let Some(&decision) = body.record(body.data[i][1]).first() else {
                    continue;
                };
                let Some(&last) = body.record(body.data[decision as usize][0]).last() else {
                    continue;
                };
                if body.tags[last as usize] != Tag::ToArm {
                    continue;
                }
                let mut trapping = body.clone();
                // A guard that never completes has no unconditional arm,
                // even when the match has only one syntactic arm.
                trapping.tags[last as usize] = Tag::Unreachable;
                trapping.data[last as usize] = [NONE, NONE];
                let errors = hd_tir::ir::verify_checked(&trapping);
                assert!(
                    errors.iter().all(|e| e.invariant == 22),
                    "trapping decision: {errors:?}"
                );
                let mut scratch = hd_tir::own::OwnScratch::default();
                hd_tir::own::run(&mut trapping, env, &mut scratch)
                    .expect("trapping match ownership");
                let errors = hd_tir::ir::verify_owned(&trapping, env);
                assert!(errors.is_empty(), "trapping match: {errors:?}");
                counts[0] += 1;
                break;
            }
        }
        if counts[1] == 0 && env.summarizes() && !env.suspending(body.item) {
            for (local, &ty) in body.local_ty.iter().enumerate() {
                if !env.plain_reference(ty)
                    || env.reference_target(ty).is_none()
                    || !body.tags.iter().enumerate().any(|(i, &tag)| {
                        if tag != Tag::Store
                            || body.view(body.data[i][0]).local() != Some(u32_of(local))
                        {
                            return false;
                        }
                        let Some(value) = hd_tir::ir::Ref(body.data[i][1]).as_inst() else {
                            return false;
                        };
                        let value = value.0 as usize;
                        if body.tags[value] != Tag::Ref {
                            return false;
                        }
                        let Some(base) = body.view(body.data[value][0]).local() else {
                            return false;
                        };
                        body.local_flags[base as usize] & hd_tir::ir::local_flags::PARAM == 0
                            && !env.plain_reference(body.local_ty[base as usize])
                    })
                {
                    continue;
                }
                let root = body.sub_root[0];
                let pos = u32_of(body.record(body.data[root as usize][0]).len());
                let topo = Topology::new(body);
                let mut loan = body.clone();
                let end = BatchInsert {
                    block: root,
                    pos,
                    tag: Tag::LoanEnd,
                    data: [hd_tir::ir::place::BARE_LOCAL | u32_of(local), NONE],
                    ty: hd_types::Ty::VOID,
                    syn: body.syn[root as usize],
                };
                insert_batch(&mut loan, &topo, &[end]).expect("explicit local loan end");
                hd_tir::own::run(&mut loan, env, &mut hd_tir::own::OwnScratch::default())
                    .expect("alias forwarding keeps an explicit loan end valid");
                let errors = hd_tir::ir::verify_owned(&loan, env);
                assert!(errors.is_empty(), "forwarded loan end: {errors:?}");
                let mut invalid = body.clone();
                let unexpected = BatchInsert {
                    tag: Tag::Drop,
                    ..end
                };
                insert_batch(&mut invalid, &topo, &[unexpected])
                    .expect("unexpected ownership place");
                let result =
                    hd_tir::own::run(&mut invalid, env, &mut hd_tir::own::OwnScratch::default());
                assert!(
                    matches!(result, Err(ref e) if e.contains("an ownership statement")),
                    "{result:?}"
                );
                counts[1] += 1;
                break;
            }
        }
    }

    pub(crate) fn verify_fresh(armed: &Armed, env: &dyn hd_tir::own::OwnCx, body: &Body) {
        let mut slot = lock(&armed.metadata.corrupted);
        if let Some(counts) = slot.as_mut() {
            if counts.iter().all(|&count| count != 0) {
                return;
            }

            if counts[0] == 0
                && let Some(ret) = body.tags.iter().position(|t| *t == Tag::Return)
            {
                let mut bad = body.clone();
                bad.data[ret][1] = if bad.data[ret][1] == return_word::BORROWED {
                    hd_tir::ir::NONE
                } else {
                    return_word::BORROWED
                };
                let errors = hd_tir::ir::verify_owned(&bad, env);
                assert!(
                    errors
                        .iter()
                        .any(|e| e.what.contains("a return's ownership mode"))
                );
                counts[0] += 1;
            }
            // Re-running insertion is meaningful only for a scalar body
            // with no ownership operations already inserted. Its actual
            // callee/signature environment is the build's, not a mock.
            let scalar = body
                .ty
                .iter()
                .chain(&body.local_ty)
                .all(|&ty| !hd_tir::own::OwnCx::counted(env, ty))
                && !body.tags.iter().any(|t| {
                    matches!(
                        t,
                        Tag::Drop
                            | Tag::LoanEnd
                            | Tag::Retain
                            | Tag::Release
                            | Tag::FlagSet
                            | Tag::FlagClear
                    )
                });
            if scalar {
                for (i, &tag) in body.tags.iter().enumerate() {
                    if tag != Tag::Call {
                        continue;
                    }
                    if counts[1] == 0 && body.call_args(i).is_empty() {
                        let mut bad = body.clone();
                        let record = bad.data[i][1] as usize;
                        bad.extra[record] = 0;
                        let mut scratch = hd_tir::own::OwnScratch::default();
                        let result = hd_tir::own::run(&mut bad, env, &mut scratch);
                        assert!(
                            matches!(result, Err(ref e) if e.contains("missing call provider footer")),
                            "{result:?}"
                        );
                        counts[1] += 1;
                    }
                    if counts[2] == 0 {
                        let mut bad = body.clone();
                        let record = bad.data[i][1] as usize;
                        let footer = record + bad.extra[record] as usize - 2;
                        bad.extra[footer] = 3;
                        let mut scratch = hd_tir::own::OwnScratch::default();
                        let result = hd_tir::own::run(&mut bad, env, &mut scratch);
                        assert!(
                            matches!(result, Err(ref e) if e.contains("malformed call provider footer")),
                            "{result:?}"
                        );
                        counts[2] += 1;
                    }
                    if counts[3] == 0 {
                        let mut bad = body.clone();
                        let callee = bad.data[i][0] as usize;
                        bad.extra[callee] = 0;
                        // An unknown callee must conservatively count as
                        // an external write.
                        assert!(hd_tir::own::WriteEffects::new(&bad).writes(env));
                        counts[3] += 1;
                    }
                    if counts[1..4].iter().all(|&count| count > 0) {
                        break;
                    }
                }
            }
            if counts[4] == 0 {
                for (i, &tag) in body.tags.iter().enumerate() {
                    if tag != Tag::CallValue
                        || !body.call_args(i).iter().any(|&arg| {
                            let value = hd_tir::ir::Ref(arg);
                            let ty = body.value_ty(value.0).unwrap_or(hd_types::Ty::POISON);
                            env.counted(ty) && env.copies(ty) == hd_tir::own::Tri::No
                        })
                    {
                        continue;
                    }
                    let callee = hd_tir::ir::Ref(body.data[i][0])
                        .as_inst()
                        .expect("source function read");
                    let mut constant = body.clone();
                    let at = u32::try_from(constant.consts.len()).expect("constant table");
                    constant.consts.push((body.ty[callee.0 as usize], 0));
                    constant.data[i][0] = hd_tir::ir::Ref::CONST_BIT | at;
                    let errors = hd_tir::ir::verify_owned(&constant, env);
                    assert!(errors.is_empty(), "constant callable: {errors:?}");
                    counts[4] += 1;
                    break;
                }
            }
            if counts[5] == 0
                && scalar
                && let Some(read) = body.tags.iter().position(|&tag| tag == Tag::Read)
            {
                let mut cyclic = body.clone();
                let place = u32::try_from(cyclic.extra.len()).expect("cycle place");
                cyclic.extra.extend_from_slice(&[
                    2,
                    hd_tir::ir::place::ROOT_VALUE,
                    u32::try_from(read).expect("cycle read"),
                ]);
                cyclic.data[read] = [place, hd_tir::ir::ReadMode::Borrow as u32];
                let errors = hd_tir::ir::verify_owned(&cyclic, env);
                assert!(!errors.is_empty(), "a self-rooted read is not valid SSA");
                counts[5] += 1;
            }
            if counts[6] == 0 {
                for (i, &tag) in body.tags.iter().enumerate() {
                    if tag != Tag::LoanEnd {
                        continue;
                    }
                    let place = body.view(body.data[i][0]);
                    let Root::Value(call) = place.root else {
                        continue;
                    };
                    if !place.whole() || body.tags[call as usize] != Tag::Call {
                        continue;
                    }
                    let Some(callee) = body.callee(call as usize) else {
                        continue;
                    };
                    if env.returned_loan(&callee).is_none() {
                        continue;
                    }
                    let mut invalid = body.clone();
                    let topo = Topology::new(&invalid);
                    let block = topo.blk[i];
                    let pos = body
                        .record(body.data[block as usize][0])
                        .iter()
                        .position(|&v| v == u32_of(i))
                        .map(u32_of)
                        .expect("loan end in block");
                    let duplicate = BatchInsert {
                        block,
                        pos,
                        tag,
                        data: body.data[i],
                        ty: body.ty[i],
                        syn: body.syn[i],
                    };
                    insert_batch(&mut invalid, &topo, &[duplicate]).expect("duplicate loan end");
                    let errors = hd_tir::ir::verify_owned(&invalid, env);
                    assert!(!errors.is_empty(), "one borrowed result cannot end twice");
                    counts[6] += 1;
                    break;
                }
            }
            if counts[7] == 0 && hd_tir::own::writes_in(body, 0..body.len(), &|c| env.may_write(c))
            {
                for (i, &tag) in body.tags.iter().enumerate() {
                    if tag != Tag::Ref
                        || body.data[i][1] & (ref_word::LOCAL | ref_word::FRAME | ref_word::MUT)
                            != ref_word::LOCAL | ref_word::FRAME
                    {
                        continue;
                    }
                    let Some(local) = body.view(body.data[i][0]).local() else {
                        continue;
                    };
                    if body.local_flags[local as usize] & local_flags::PARAM == 0
                        || !env.counted(body.local_ty[local as usize])
                        || hd_tir::ir::Topology::new(body).sub[i] != 0
                        || !body.storage.iter().any(|&(sub, l, storage)| {
                            sub.raw() == 0 && l.raw() == local && storage == Storage::Slot
                        })
                        || !body
                            .exit_drops
                            .iter()
                            .any(|&(sub, l)| sub.raw() == 0 && l.raw() == local)
                    {
                        continue;
                    }
                    let pure = (0..body.len()).any(|call| {
                        body.tags[call] == Tag::Call
                            && body.call_args(call).contains(&(u32_of(i)))
                            && body
                                .callee(call)
                                .is_some_and(|callee| !env.may_write(&callee))
                    });
                    if !pure {
                        continue;
                    }
                    let mut lent = body.clone();
                    lent.exit_drops
                        .retain(|&(sub, l)| sub.raw() != 0 || l.raw() != local);
                    for j in 0..lent.len() {
                        if lent.tags[j] == Tag::Drop {
                            let place = lent.view(lent.data[j][0]);
                            if place.whole() && place.root == Root::Local(local) {
                                lent.tags[j] = Tag::LoanEnd;
                            }
                        }
                    }
                    // Borrowing the descriptor preserves its pure frame-local
                    // address even when this function writes through another
                    // parameter. Its old ABI packets must still be rejected.
                    let errors = hd_tir::ir::verify_owned(&lent, env);
                    assert!(
                        errors
                            .iter()
                            .any(|e| e.what == "a required boundary count is absent or repeated"),
                        "stale owned ABI packets: {errors:?}"
                    );
                    assert!(
                        !errors.iter().any(|e| e.what.contains("a reference to")),
                        "{errors:?}"
                    );
                    counts[7] += 1;
                    break;
                }
            }
            if counts[8] == 0 {
                let topo = Topology::new(body);
                for (i, &tag) in body.tags.iter().enumerate() {
                    if tag != Tag::Call {
                        continue;
                    }
                    let Some(callee) = body.callee(i) else {
                        continue;
                    };
                    let Some(k) = env.returned_loan(&callee) else {
                        continue;
                    };
                    let Some(&arg) = body.call_args(i).get(k as usize) else {
                        continue;
                    };
                    let Some(arg_ref) = hd_tir::ir::Ref(arg).as_inst() else {
                        continue;
                    };
                    let r = arg_ref.0 as usize;
                    if body.tags[r] != Tag::Read || body.data[r][1] != ReadMode::Move as u32 {
                        continue;
                    }
                    let source = body.view(body.data[r][0]);
                    let Some(local) = source.local().filter(|_| source.whole()) else {
                        continue;
                    };
                    if body.local_flags[local as usize] & local_flags::PARAM != 0 {
                        continue;
                    }
                    let block = topo.blk[i];
                    if block == hd_tir::ir::NONE {
                        continue;
                    }
                    let Some(next) = body
                        .record(body.data[block as usize][0])
                        .get(topo.pos[i] as usize + 1..)
                        .and_then(|members| {
                            members
                                .iter()
                                .copied()
                                .find(|&v| !count::boundary(body, v as usize))
                        })
                    else {
                        continue;
                    };
                    if body.tags[next as usize] != Tag::LoanEnd {
                        continue;
                    }
                    let end = body.view(body.data[next as usize][0]);
                    if !end.whole() || end.root != Root::Value(arg) {
                        continue;
                    }
                    let mut handoff = body.clone();
                    handoff.data[r][1] = ReadMode::Borrow as u32;
                    handoff.data[next as usize][0] = place::BARE_LOCAL | local;
                    let errors = hd_tir::ir::verify_owned(&handoff, env);
                    assert!(errors.is_empty(), "holder-count handoff: {errors:?}");
                    let mut wrong_holder = handoff.clone();
                    let other = u32_of(wrong_holder.local_ty.len());
                    wrong_holder.local_ty.push(body.local_ty[local as usize]);
                    wrong_holder.local_name.push(hd_base::Symbol::NONE);
                    wrong_holder.local_syn.push(body.syn[r]);
                    wrong_holder.local_flags.push(0);
                    wrong_holder.data[next as usize][0] = place::BARE_LOCAL | other;
                    assert!(
                        !hd_tir::ir::verify_owned(&wrong_holder, env).is_empty(),
                        "an unrelated empty holder cannot donate this count"
                    );
                    if let Some(stored) = (0..body.len()).find(|&j| {
                        body.tags[j] == Tag::Store
                            && body.view(body.data[j][0]).local() == Some(local)
                            && body.view(body.data[j][0]).whole()
                    }) {
                        // A stale SSA alias after transfer into the holder
                        // must not acquire another count from that old value.
                        let mut alias = handoff.clone();
                        let root = u32_of(alias.extra.len());
                        alias.extra.extend_from_slice(&[
                            2,
                            place::ROOT_VALUE,
                            body.data[stored][1],
                        ]);
                        alias.data[r][0] = root;
                        alias.data[next as usize][0] = root;
                        let errors = hd_tir::ir::verify_owned(&alias, env);
                        assert!(
                            !errors.is_empty(),
                            "a moved SSA value cannot be borrowed again"
                        );
                    } else {
                        panic!("the named donor must have its initializing store");
                    }
                    counts[8] += 1;
                    break;
                }
            }
            if counts[9] == 0 {
                for (i, &tag) in body.tags.iter().enumerate() {
                    if tag != Tag::Store || !body.view(body.data[i][0]).whole() {
                        continue;
                    }
                    let call = body.data[i][1] as usize;
                    if call >= body.len() || body.tags[call] != Tag::Call {
                        continue;
                    }
                    let Some(callee) = body.callee(call) else {
                        continue;
                    };
                    let Some(k) = env.returned_loan(&callee) else {
                        continue;
                    };
                    let Some(&arg) = body.call_args(call).get(k as usize) else {
                        continue;
                    };
                    let Some(arg) = hd_tir::ir::Ref(arg).as_inst() else {
                        continue;
                    };
                    let r = arg.0 as usize;
                    if body.tags[r] != Tag::Read || !body.is_borrow(arg.0) {
                        continue;
                    }
                    let source = body.view(body.data[r][0]);
                    let Root::Local(local) = source.root else {
                        continue;
                    };
                    if !source.whole()
                        || body.local_flags[local as usize] & local_flags::PARAM == 0
                        || body
                            .exit_drops
                            .iter()
                            .any(|&(sub, l)| sub.raw() == 0 && l.raw() == local)
                    {
                        continue;
                    }
                    let mut invalid = body.clone();
                    let topo = Topology::new(body);
                    let block = topo.blk[i];
                    let root = u32_of(invalid.extra.len());
                    invalid
                        .extra
                        .extend_from_slice(&[2, place::ROOT_VALUE, u32_of(call)]);
                    let pos = topo.pos[i] + 1;
                    let end = BatchInsert {
                        block,
                        pos,
                        tag: Tag::LoanEnd,
                        data: [root, NONE],
                        ty: hd_types::Ty::VOID,
                        syn: body.syn[i],
                    };
                    insert_batch(&mut invalid, &topo, &[end])
                        .expect("end of stored borrowed result");
                    let errors = hd_tir::ir::verify_owned(&invalid, env);
                    assert!(
                        !errors.is_empty(),
                        "a stored alias cannot end the same borrowed result again"
                    );
                    counts[9] += 1;
                    break;
                }
            }
            if counts[10] == 0 {
                for i in 0..body.len() {
                    if body.tags[i] != Tag::Read {
                        continue;
                    }
                    let Root::Local(local) = body.view(body.data[i][0]).root else {
                        continue;
                    };
                    let ty = body.local_ty[local as usize];
                    if env.holds_drop(ty) == hd_tir::own::Tri::No
                        || env.own_drop(ty) != hd_tir::own::Tri::No
                    {
                        continue;
                    }
                    let mut paths = body.clone();
                    let global = u32_of(paths.extra.len());
                    paths
                        .extra
                        .extend_from_slice(&[3, place::ROOT_GLOBAL, body.item.raw(), ty.0]);
                    let dereference = u32_of(paths.extra.len());
                    paths.extra.extend_from_slice(&[
                        3,
                        place::ROOT_LOCAL,
                        local,
                        place::PROJ_DEREF,
                    ]);
                    for word in [global, dereference, place::BARE_LOCAL | local] {
                        assert!(!hd_tir::own::part_hook_guard(&paths, env, word));
                    }
                    counts[10] += 1;
                    break;
                }
            }
        }
    }

    /// Arms the variant and corruption checks of the next builds on this
    /// thread.
    pub fn arm_metadata_checks() {
        super::ARMED.with(|a| {
            *lock(&a.metadata.corrupted) = Some([0; 11]);
            *lock(&a.metadata.checked_variants) = Some([0; 2]);
        });
    }

    /// The checked-variant and corruption counts since
    /// [`arm_metadata_checks`], over every thread of those builds;
    /// disarms them.
    #[must_use]
    pub fn metadata_checks() -> (Option<[usize; 2]>, Option<[usize; 11]>) {
        super::ARMED.with(|a| {
            (
                lock(&a.metadata.checked_variants).take(),
                lock(&a.metadata.corrupted).take(),
            )
        })
    }
}

/// A real call's declaration fallback, ownership answer and inliner answer.
#[derive(Debug)]
pub struct CallEffect {
    pub caller: String,
    pub method: String,
    pub operation: Option<hd_base::BuiltinOp>,
    pub declared: bool,
    pub owned: bool,
    pub inliner: bool,
    pub discardable: bool,
}

/// Record calls in the test program's `probe_` functions.
pub fn arm_call_effects() {
    ARMED.with(|a| {
        lock(&a.calls).clear();
        a.call_effects.store(true, Ordering::Relaxed);
    });
}

/// Disarm the observation and take its results before making assertions.
#[must_use]
pub fn take_call_effects() -> Vec<CallEffect> {
    ARMED.with(|a| {
        a.call_effects.store(false, Ordering::Relaxed);
        std::mem::take(&mut *lock(&a.calls))
    })
}

pub(crate) fn observe_call_effects(env: &super::Env<'_>, body: &Body) {
    let armed = &env.run.armed;
    if !armed.call_effects.load(Ordering::Relaxed) {
        return;
    }
    let origin = env.run.names().path(body.item);
    if !origin
        .rsplit(['.', '/'])
        .next()
        .is_some_and(|s| s.starts_with("probe_"))
    {
        return;
    }
    // Collect outside the observation lock: effect queries can request bodies.
    let calls: Vec<_> = (0..body.len())
        .filter(|&i| body.tags[i] == hd_tir::ir::Tag::Call)
        .filter_map(|i| body.callee(i).map(|callee| (i, callee)))
        .map(|(i, callee)| {
            let callee = env.chosen(&callee);
            let def = match callee {
                hd_tir::ir::Callee::Item { def, .. } => def,
                hd_tir::ir::Callee::TraitMethod { method, .. } => method,
            };
            let effects = hd_tir::own::OwnCx::call_writes(env, &callee);
            CallEffect {
                caller: origin.clone(),
                method: env.run.names().path(def),
                operation: env.builtin(def),
                declared: env.declared_may_write(&callee),
                owned: effects.any(),
                inliner: hd_opt::inline::OptEnv::call_may_write(env, &callee),
                discardable: env.discardable_target(&callee, body, i),
            }
        })
        .collect();
    lock(&armed.calls).extend(calls);
}

/// One instance's lowered price, as the inliner prices a copy of it
/// (`hd_tir::inline::lowered_size` over the backend's `RowCost`), by the
/// name of the Wasm function its body becomes.
#[derive(Debug)]
pub struct Price {
    /// `path#sub`, as the function's entry in the module's names.
    pub name: String,
    /// Its rows' cost, a cold arm's at its call alone.
    pub price: usize,
    /// Every row's cost, cold arms whole: what the function emits.
    pub full: usize,
}

/// Record the price of each instance body the next builds on this thread
/// link, as they hand it to emission.
pub fn arm_prices() {
    ARMED.with(|a| {
        lock(&a.priced).clear();
        a.prices.store(true, Ordering::Relaxed);
    });
}

/// Disarm the observation and take its prices.
#[must_use]
pub fn take_prices() -> Vec<Price> {
    ARMED.with(|a| {
        a.prices.store(false, Ordering::Relaxed);
        std::mem::take(&mut *lock(&a.priced))
    })
}

/// Records each of `bodies`, a function's name and its final body, when
/// [`arm_prices`] armed the run.
pub(crate) fn observe_prices<'b>(
    env: &super::Env<'_>,
    bodies: impl FnOnce() -> Vec<(String, &'b Body)>,
) {
    if !env.run.armed.prices.load(Ordering::Relaxed) {
        return;
    }
    let rows: &dyn hd_tir::inline::RowCost = env;
    let prices: Vec<_> = bodies()
        .into_iter()
        .map(|(name, body)| Price {
            name,
            price: hd_tir::inline::lowered_size(body, usize::MAX, rows).unwrap_or(usize::MAX),
            full: {
                let topo = hd_tir::ir::Topology::new(body);
                (0..body.len())
                    .map(|i| rows.row(body, i, topo.label_of[i] != hd_tir::ir::NONE))
                    .sum()
            },
        })
        .collect();
    lock(&env.run.armed.priced).extend(prices);
}

/// Check, for each instance body the next builds on this thread link,
/// that its copies' reasons (`hd_tir::own::copy_reasons`) are those of its
/// wire form, whose records the store compacts and renumbers: a reason
/// read from a record's number would differ in a run that takes the body
/// from the store.
pub fn arm_wire_reasons() {
    ARMED.with(|a| {
        lock(&a.reworded).clear();
        a.wire_reasons.store(true, Ordering::Relaxed);
    });
}

/// Disarm the check and take the names of the bodies whose reasons
/// differ in their wire form.
#[must_use]
pub fn take_wire_reasons() -> Vec<String> {
    ARMED.with(|a| {
        a.wire_reasons.store(false, Ordering::Relaxed);
        std::mem::take(&mut *lock(&a.reworded))
    })
}

/// Records each of `bodies` whose copies' reasons its wire form changes,
/// when [`arm_wire_reasons`] armed the run.
pub(crate) fn observe_wire_reasons<'b>(
    env: &super::Env<'_>,
    bodies: impl FnOnce() -> Vec<(String, &'b Body)>,
) {
    if !env.run.armed.wire_reasons.load(Ordering::Relaxed) {
        return;
    }
    let run = env.run;
    let reasons = |body: &Body| {
        let mut out = Vec::new();
        let topo = hd_tir::ir::Topology::new(body);
        hd_tir::own::copy_reasons(body, &topo, env, &mut out);
        out
    };
    let changed: Vec<String> = bodies()
        .into_iter()
        .filter(|(_, body)| {
            let wire = hd_tir::wire::write_body(body, &run.pool, &run.paths, &run.syms)
                .ok()
                .and_then(|bytes| {
                    hd_tir::wire::read_body(&bytes, &run.pool, &run.paths, &run.syms)
                });
            wire.is_none_or(|wire| reasons(&wire) != reasons(body))
        })
        .map(|(name, _)| name)
        .collect();
    lock(&env.run.armed.reworded).extend(changed);
}

/// Check, for each instance body the next builds on this thread link,
/// that pricing it (`hd_tir::inline::lowered_size`) and asking whether
/// each of its values lives in memory (`OptEnv::memory_value`) leave a
/// link's layout cache alone: the inliner asks both on threads that also
/// emit a link's units, whose emission would read what it left there.
pub fn arm_link_layouts() {
    ARMED.with(|a| {
        lock(&a.relaid).clear();
        a.link_layouts.store(true, Ordering::Relaxed);
    });
}

/// Disarm the check and take the names of the bodies whose queries
/// changed the link's cache.
#[must_use]
pub fn take_link_layouts() -> Vec<String> {
    ARMED.with(|a| {
        a.link_layouts.store(false, Ordering::Relaxed);
        std::mem::take(&mut *lock(&a.relaid))
    })
}

/// Asks each of `bodies`' price and its values' memory answers inside a
/// link's layout cache, and records each whose questions changed that
/// cache, when [`arm_link_layouts`] armed the run.
pub(crate) fn observe_link_layouts<'b>(
    env: &super::Env<'_>,
    bodies: impl FnOnce() -> Vec<(String, &'b Body)>,
) {
    use hd_opt::inline::OptEnv;
    if !env.run.armed.link_layouts.load(Ordering::Relaxed) {
        return;
    }
    let rows: &dyn hd_tir::inline::RowCost = env;
    let changed: Vec<String> = hd_layout::cached(|| {
        bodies()
            .into_iter()
            .filter(|(_, body)| {
                let before = hd_layout::cached_answers();
                let _ = hd_tir::inline::lowered_size(body, usize::MAX, rows);
                for &t in &body.ty {
                    let _ = env.memory_value(t);
                }
                hd_layout::cached_answers() != before
            })
            .map(|(name, _)| name)
            .collect()
    });
    lock(&env.run.armed.relaid).extend(changed);
}
