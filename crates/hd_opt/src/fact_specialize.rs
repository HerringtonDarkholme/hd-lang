//! Declaration-fact folds using the same source proof as mono's
//! argument-context specialization. Fact values still evaluate normally.

use hd_base::{Hash128, HashMap, HashSet, StableHasher};
use hd_tir::ir::{Body, Callee, PrimOp, Ref, Tag};
use hd_types::Ty;

use crate::inline::OptEnv;
use crate::inline::recorded;

/// A transparent record constructor. Each field is a direct read of
/// the corresponding parameter. Reject stores, calls and control flow:
/// even a constant result cannot justify discarding an effect.
fn constructor(body: &Body) -> Option<(Ty, usize)> {
    let &[root] = body.sub_root.as_slice() else {
        return None;
    };
    let mut i = root as usize;
    while body.tags.get(i) == Some(&Tag::Block) {
        i = Ref(body.data[i][1]).as_inst()?.0 as usize;
    }
    if body.tags.get(i) != Some(&Tag::NewStruct)
        || body.tags.iter().enumerate().any(|(k, tag)| match tag {
            Tag::Block => false,
            Tag::Read => body.local_read(k).is_none(),
            Tag::NewStruct => k != i,
            _ => true,
        })
    {
        return None;
    }
    let fields = body.record(body.data[i][1]);
    let params = hd_tir::own::params(body);
    if fields.len() != params.len() {
        return None;
    }
    for (&field, param) in fields.iter().zip(params) {
        let row = Ref(field).as_inst()?.0 as usize;
        if body.local_read(row)?.idx() != param as usize {
            return None;
        }
    }
    Some((body.ty[i], fields.len()))
}

pub fn specialize_calls(env: &dyn OptEnv, body: &mut Body, hash: Hash128) -> Hash128 {
    recorded(env, "fact_calls", body, hash, |env, body| {
        calls(env, body, hash)
    })
}

fn calls(env: &dyn OptEnv, body: &mut Body, hash: Hash128) -> Hash128 {
    if env.memo().is_none() {
        return hash;
    }
    let mut lookup = false;
    let mut emptiness = false;
    for i in 0..body.len() {
        if let Some(Callee::Item { def, .. }) = hd_tir::inline::plain_call(body, i) {
            lookup |= env.reads_fact(def);
            emptiness |= env.list_is_empty(def);
        }
    }
    if !lookup && !emptiness {
        return hash;
    }
    let mut origins = hd_mono::facts::Origins::for_local_folding();
    let mut sources = HashMap::default();
    let mut constructors = HashMap::default();
    hd_mono::facts::prepare_sources_with(&mut origins, &mut sources, env, body, &mut |source| {
        if source.kind != hd_tir::BodyKind::Fact {
            return;
        }
        // cost: one scan per distinct direct constructor in this proof.
        // Fields map one-to-one onto arguments. Total added words are
        // bounded by the operand count of these factory calls.
        for i in 0..source.len() {
            let Some(Callee::Item {
                def,
                targs: hd_types::TyList::EMPTY,
            }) = hd_tir::inline::plain_call(source, i)
            else {
                continue;
            };
            let args = source.call_args(i);
            if args.is_empty() || args.iter().any(|v| v & Ref::CONST_BIT == 0) {
                continue;
            }
            let shape = constructors.entry(def).or_insert_with(|| {
                env.reads_bodies(&[def]);
                constructor(&env.checked_body(def)?.0)
            });
            if *shape == Some((source.ty[i], args.len())) {
                let fields = args.to_vec();
                let record = source.push_record(&fields);
                source.tags[i] = Tag::NewStruct;
                source.data[i] = [hd_tir::ir::NONE, record];
            }
        }
    });
    // A lookup may fold through a member or variant handle: the fold
    // keeps the handle's factory call, which builds the handle and so
    // evaluates its facts (`annot.fact.eval.lazy`), and only an inert
    // one is ever dropped. A facts factory this body calls is quiet, so
    // a lookup on its list folds only when reading it evaluates nothing:
    // an empty list or one of literal records. The factories a handle's
    // own factory calls stay behind that call. Emptiness folds read no
    // fact and take every source.
    let mut excluded = HashSet::default();
    if lookup {
        for key in hd_mono::facts::factory_calls(body) {
            let Some(&origin) = sources.get(&key) else {
                continue;
            };
            let list = origins.read_list(origin);
            if origins.contains_facts(origin)
                && env.inert_handle(key.0, key.1).is_none()
                && !origins.literal_list(list)
            {
                excluded.insert(list);
            }
        }
    }
    let values = origins.analyze(
        env.fact_pool(),
        &env.fact_shapes(false),
        &|ty| env.fact_type_hash(ty),
        body,
        &[],
        &sources,
    );
    let mut dependencies = Vec::new();
    let mut sites = Vec::new();
    let mut unwrapped = None;
    let mut folded = vec![false; body.len()];
    // cost: two linear walks of the operands. Bound total new constant
    // words by the caller's row count: repeated reads of a wide record
    // cannot multiply that width by the number of callers' lookups.
    let mut room = body.len();
    let mut strings = HashMap::default();
    let mut erased = vec![false; body.len()];
    let mut uses = vec![0usize; if lookup { body.len() } else { 0 }];
    let mut operands = Vec::new();
    for i in 0..uses.len() {
        hd_tir::own::operands(body, i, &mut operands);
        for op in &operands {
            if let Some(count) = uses.get_mut(op.value as usize) {
                *count += 1;
            }
        }
    }
    for call in 0..body.len() {
        let Some(Callee::Item { def, targs }) = hd_tir::inline::plain_call(body, call) else {
            continue;
        };

        let Some(&receiver) = body.call_args(call).first() else {
            continue;
        };
        let Some(&origin) = values.get(receiver as usize) else {
            continue;
        };
        if lookup && env.reads_fact(def) {
            let Some(&want) = env.fact_pool().list_items(targs).last() else {
                continue;
            };
            let at = receiver as usize;
            if uses[at] != 1
                || body.tags[at] != Tag::Ref
                || body.data[at][1] != hd_tir::ir::ref_word::LOCAL
            {
                continue;
            }
            if excluded.contains(&origins.read_list(origin)) {
                continue;
            }
            let identity = origins.type_identity(&|ty| env.fact_type_hash(ty), want);
            let found = origins.find(origin, identity);
            let Some(slot) = found else {
                continue;
            };
            // A sole-use shared borrow and its call give us two rows
            // for the literal and Some. Keep the factory in place:
            // only inert_handle may later prove its effects removable.
            if let Some(slot) = slot {
                let Some(fields) = origins.literal_fields(origin, slot, want) else {
                    // A present fact whose value the proof does not hold,
                    // such as one a fact function made: the lookup is
                    // `.Some` of what the same lookup finds, so its variant
                    // is known here and only a read of the payload runs
                    // the lookup. A call already in that form stays.
                    let unwrapped = unwrapped.get_or_insert_with(|| unwrapped_calls(body));
                    if !(uses[call] == 1 && unwrapped[call])
                        && let Some(copy) = present_copy(body, call, want)
                    {
                        sites.push(hd_tir::inline::Site {
                            call,
                            copy,
                            by_value: 0,
                            by_ref: 0,
                            places: 0,
                            callee: false,
                        });
                        dependencies.push(origins.signature(&[origin]));
                    }
                    continue;
                };
                let Some(left) = room.checked_sub(fields.len()) else {
                    continue;
                };
                room = left;
                let mut args = Vec::with_capacity(fields.len());
                for &field in fields {
                    args.push(Ref::konst(hd_tir::ir::u32_of(body.consts.len())).0);
                    let local = origins.copy_field(field, body, &mut strings);
                    body.consts.push(local);
                }
                let rec = body.push_record(&args);
                body.tags[at] = Tag::NewStruct;
                body.data[at] = [hd_tir::ir::NONE, rec];
                body.ty[at] = want;
                let payload = body.push_record(&[receiver]);
                body.data[call] = [1, payload];
            } else {
                let empty = body.push_record(&[]);
                body.tags[at] = Tag::Block;
                body.data[at] = [empty, hd_tir::ir::NONE];
                body.ty[at] = Ty::VOID;
                body.data[call] = [0, empty];
            }
            body.tags[call] = Tag::NewVariant;
            erased[at] = true;
            folded[call] = true;
            dependencies.push(origins.signature(&[origin]));
            continue;
        }
        if !env.list_is_empty(def) {
            continue;
        }
        let Some(empty) = origins.items_empty(origin) else {
            continue;
        };
        // Keep the original receiver/producer instructions in the suite:
        // knowing an answer never permits deleting an initializer or panic.
        let input = hd_tir::ir::u32_of(body.consts.len());
        body.consts.push((Ty::BOOL, u64::from(!empty)));
        let args = body.push_record(&[Ref::konst(input).0]);
        body.tags[call] = Tag::Prim;
        body.data[call] = [PrimOp::Not as u32, args];
        dependencies.push(origins.signature(&[origin]));
        folded[call] = true;
    }
    if dependencies.is_empty() {
        return hash;
    }
    // LoanBegin names its reference, LoanClose its earlier LoanBegin.
    // Forward order removes both without disturbing any other loan.
    if erased.contains(&true) {
        let empty = body.push_record(&[]);
        for i in 0..body.len() {
            if matches!(body.tags[i], Tag::LoanBegin | Tag::LoanClose)
                && erased[body.data[i][0] as usize]
            {
                erased[i] = true;
                body.tags[i] = Tag::Block;
                body.data[i] = [empty, hd_tir::ir::NONE];
                body.ty[i] = Ty::VOID;
            }
        }
    }
    // A folded call is a call no more: its call-loan rows go with it
    // (invariant 16).
    body.loan_slots.retain(|r| !folded[r.call as usize]);
    if !sites.is_empty() {
        sites.reverse();
        if hd_tir::inline::inline_calls(body, sites).is_err() {
            // ruled out: each copy is the lookup's own known-slot instance,
            // whose one parameter is the call's one argument.
            debug_assert!(false, "a known-slot fact lookup copy does not inline");
        }
    }
    let mut key = StableHasher::new("declaration-fact-specialize-v3");
    key.hash(hash);
    for dependency in dependencies {
        key.hash(dependency);
    }
    key.finish()
}

/// Per instruction: whether some `Read` takes its `.Some` payload, the
/// form [`present_copy`] leaves, so a later run keeps a sole-use lookup
/// read so. One walk, O(rows + place words).
fn unwrapped_calls(body: &Body) -> Vec<bool> {
    let mut out = vec![false; body.len()];
    for i in 0..body.len() {
        if body.tags[i] != Tag::Read {
            continue;
        }
        if let Some(p) = body.decode_place(body.data[i][0])
            && let hd_tir::ir::PlaceRoot::Value(Ref(at)) = p.root
            && p.proj.first() == Some(&hd_tir::ir::Proj::Variant(1))
            && let Some(slot) = out.get_mut(at as usize)
        {
            *slot = true;
        }
    }
    out
}

/// A copy of lookup `call` for a fact the proof finds but whose value it
/// does not hold: `.Some` of the payload the same lookup returns.
fn present_copy(body: &Body, call: usize, want: Ty) -> Option<Body> {
    use hd_tir::ir::{Providers, ReadMode, TirBuilder, local_flags};
    let callee = body.callee(call)?;
    let &arg = body.call_args(call).first()?;
    let receiver = body.value_ty(arg)?;
    let ret = body.ty[call];
    let syn = hd_base::NodeIdx::NONE;
    let mut b = TirBuilder::new(body.item, hd_tir::BodyKind::Fn);
    let this = b.local(
        receiver,
        hd_base::Symbol::from_raw(0),
        local_flags::PARAM,
        syn,
    );
    let block = b.open_block();
    let read = b.get(this, ReadMode::Copy, receiver, syn);
    let found = b.call(&callee, &[read], Providers::None, ret, syn);
    // `find` asks `F < Copy`, so the payload copies out of the result.
    let value = b.payload(found, (1, 0), ReadMode::Copy, want, syn);
    let values = b.refs_record(&[value]);
    let made = b.emit(Tag::NewVariant, 1, values, ret, syn);
    let root = b.close_block(block, Some(made), ret, syn);
    b.finish(root, &[]).ok()
}

/// The folds a lookup takes once inlining has put its handle in place
/// ([`specialize_calls`] over the inlined body); whether anything changed.
/// Cost: one scan for lookups, then one use count and the lookups' origin
/// walk only when the body holds one.
pub fn after_inline(env: &dyn OptEnv, body: &mut Body) -> bool {
    let before = Hash128::default();
    specialize_calls(env, body, before) != before
}
