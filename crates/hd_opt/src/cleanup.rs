//! TIR cleanup shared by prepared inline copies and final instances.
//! Keep the pass order and the hashes of the facts each rewrite reads together.
use crate::inline::OptEnv;
use crate::steps::{Gates, Step, fact};
use hd_base::{DefId, Hash128, NotImplemented, Stage, StageResult};
use hd_tir::ir::{Body, Callee, Tag};
use hd_tir::own::{CallMemory, OwnCx, Tri, full_copy::sink::Action};
use hd_tir::replay::{PlaceAt, pass};
use hd_types::{Ty, TyData, TyList};
use std::borrow::Cow;

/// Which body [`CleanupEnv::simplify_inlined`] cleans up after the inliner.
#[derive(Clone, Copy)]
pub enum Cleanup {
    /// A final body, including generated decisions and copied clone receivers.
    Instance {
        inlined: bool,
        decided: bool,
        clone_read: bool,
    },
    /// Delay SROA and variant decisions until the caller supplies storage
    /// and dominating tests. Premature folds can retain a redundant match
    /// or make a borrowed list unique for every derived comparison.
    Copy { inlined: bool },
}

/// Additional body and layout queries that require the active build.
pub trait CleanupEnv: OptEnv + OwnCx + Sized {
    fn returns_guard(&self, def: DefId) -> bool;
    fn stream_summary(&self, callee: &Callee) -> Option<(Action, u64)>;
    fn declared_write(&self, callee: &Callee) -> bool;
    fn has_intrinsic(&self, def: DefId) -> bool;
    fn ctor_payload(&self) -> hd_base::Symbol;
    fn lane_shape(&self, t: Ty) -> Option<hd_mono::lanes::Shape>;
    fn facts_factory(&self, def: DefId) -> bool;
    fn dead_access(&self, body: &Body, word: u32) -> bool;
    /// User Drop and a counted access are separate effects. Cache each packed
    /// place once: O(rows + distinct projection words), with existing cached
    /// field-type queries and no recursive type/provenance search.
    fn discard_dead(&self, b: &mut Body) {
        let places = std::cell::RefCell::new(hd_base::HashMap::default());
        let access = |body: &Body, i: usize| {
            if !matches!(body.tags[i], hd_tir::Tag::Read | hd_tir::Tag::Ref) {
                return OwnCx::counted(self, body.ty[i]);
            }
            let word = body.data[i][0];
            *places
                .borrow_mut()
                .entry(word)
                .or_insert_with(|| self.dead_access(body, word))
        };
        pass(
            || OwnCx::names(self),
            "dead",
            b,
            |b, rec| {
                crate::dead::run(
                    b,
                    &|b, i| rec.ask("quiet", i, || self.quiet_call(b, i)),
                    &|t| rec.ask("drops", t, || self.drops(t)),
                    &|b, i| rec.ask("access", i, || access(b, i)),
                )
            },
        );
    }

    /// Whether a dead value of type `t` drops something: a local
    /// reference drops nothing, whatever it refers to.
    fn drops(&self, t: Ty) -> bool {
        !matches!(
            OptEnv::pool(self).get(t),
            TyData::Ref { counted: false, .. }
        ) && self.holds_drop(t) != Tri::No
    }

    /// Whether the call at `i` writes nothing, so its unread result goes.
    /// A facts factory builds a record of type facts and runs no user
    /// code; a fact lookup (`Facts.find`) only reads the shared list and
    /// copies what it finds. A handle factory's record evaluates its
    /// fields' annotations, which may write (`@stamp()`); only
    /// `drop_unread_records` drops one, once `inert_handle` proves it runs
    /// nothing and keys the body on that proof.
    fn quiet_call(&self, b: &Body, i: usize) -> bool {
        b.tags[i] == hd_tir::Tag::Call
            && matches!(
                b.callee(i),
                Some(hd_tir::ir::Callee::Item { def, .. })
                    if self.facts_factory(def) || self.reads_fact(def)
            )
    }

    /// Remove guards only for proven non-transferring exits. One caller
    /// scan plus one cached scan per distinct callee, without recursion.
    fn prune_result_guards(&self, body: &mut Body, hash: Hash128) -> StageResult<Hash128> {
        use hd_tir::ir::{Topology, loan_word, u32_of};
        let mut removed = Vec::new();
        let mut empty = hd_base::HashSet::default();
        let mut topo = None;
        let mut last_transfer = None;
        for (i, &tag) in body.tags.iter().enumerate() {
            let [site, word] = body.data[i];
            if tag == Tag::LoanClose {
                if empty.contains(&site) {
                    removed.push(u32_of(i));
                } else if word == loan_word::TRANSFER {
                    last_transfer = Some(u32_of(i));
                }
                continue;
            }
            if tag != Tag::LoanBegin || word & loan_word::RESULT == 0 {
                continue;
            }
            let call = site as usize;
            if body.tags[call] == Tag::Scope {
                // An inlined call is a contiguous scope. Its surviving
                // transfers precede its result begin, so the most recent
                // one suffices even for nested scopes.
                let first = topo.get_or_insert_with(|| Topology::new(body)).first[call];
                if last_transfer.is_none_or(|t| t < first) {
                    empty.insert(u32_of(i));
                    removed.push(u32_of(i));
                }
                continue;
            }
            if !matches!(body.tags[call], Tag::Call | Tag::Await) {
                continue;
            }
            let def = match body.callee(call) {
                Some(Callee::Item { def, .. }) => Some(def),
                Some(c) => self.impl_target(&c).map(|pair| pair.0),
                None => None,
            };
            if def.is_some_and(|d| !self.returns_guard(d)) {
                empty.insert(u32_of(i));
                removed.push(u32_of(i));
            }
        }
        if removed.is_empty() {
            return Ok(hash);
        }
        let mut key = hd_base::StableHasher::new("empty-result-guards-v1");
        key.hash(hash);
        for &i in &removed {
            key.u32(i);
        }
        // The position table still addresses the checked instructions.
        // Preserve those indices before the first renumbering.
        if body.anchors.is_empty() {
            body.anchors = (0..u32_of(body.len())).collect();
        }
        let topo = topo.unwrap_or_else(|| Topology::new(body));
        hd_tir::own::edit_batch(body, &topo, &[], &removed)
            .map_err(|e| NotImplemented::bug(Stage::Collect, e))?;
        Ok(key.finish())
    }

    /// Lowering identifies only the producer. Prove the consumer and
    /// each writer from its resolved body. Two calls in one body may
    /// gain or lose the proof independently, so key the transformed body
    /// on the exact answers, in instruction order.
    fn stream_pieces(&self, body: &mut Body, hash: Hash128) -> Result<Option<Hash128>, String> {
        use hd_tir::own::full_copy::{Piece, sink::Action, stream};
        // A scalar-only concatenation already has a single measured
        // extent. Keep it intact for whole-copy motion after inlining.
        if !(0..body.len()).any(|i| body.piece(i) == Piece::Finish) {
            return Ok(None);
        }
        let mut pieces = Vec::with_capacity(body.len());
        let mut writers = vec![0u64; body.len()];
        let mut consumers = vec![false; body.len()];
        let mut digest = hd_base::StableHasher::new("stream-pieces-v1");
        digest.hash(hash);
        let mut found = false;
        for i in 0..body.len() {
            let piece = body.piece(i);
            pieces.push(piece);
            if piece != Piece::Other || body.tags[i] != hd_tir::Tag::Call {
                continue;
            }
            let Some((action, appends)) = body.callee(i).and_then(|c| self.stream_summary(&c))
            else {
                continue;
            };
            consumers[i] = action == Action::Append;
            found |= consumers[i];
            writers[i] = appends;
            digest.len(i);
            digest.u8(u8::from(consumers[i]));
            digest.u64(writers[i]);
        }
        if !found {
            return Ok(None);
        }
        let pool = OptEnv::pool(self);
        let changed = stream(
            body,
            |i| pieces[i],
            |i| consumers[i],
            |i, arg| arg < 64 && writers[i] & (1u64 << arg) != 0,
            |ty| matches!(pool.get(ty), TyData::Ref { counted: false, .. }),
            |ty| {
                let TyData::Ref {
                    inner,
                    mutable: false,
                    counted: false,
                } = pool.get(ty)
                else {
                    return false;
                };
                !self.is_open(inner) && !self.tracked(inner)
            },
        )?;
        Ok(changed.then(|| digest.finish()))
    }

    /// Clean up before pricing a copy or emitting an instance. Keep the
    /// hash in step with each pass that consults another body.
    fn simplify_inlined(
        &self,
        body: &mut Body,
        cleanup: Cleanup,
        hash: Hash128,
        gates: &Gates,
    ) -> StageResult<Hash128> {
        let (inlined, decided, instance, clone_read) = match cleanup {
            Cleanup::Instance {
                inlined,
                decided,
                clone_read,
            } => (inlined, decided, true, clone_read),
            Cleanup::Copy { inlined } => (inlined, false, false, false),
        };
        let folding = gates.runs(Step::Fold);
        let at = |pairs: &[(bool, u16)]| {
            fact::of(pairs)
                | fact::of(&[
                    (instance, fact::INSTANCE),
                    (inlined, fact::INLINED),
                    (decided, fact::DECIDED),
                    (clone_read, fact::CLONE_READ),
                    (folding, fact::FOLDING),
                    (inlined && folding, fact::FOLDED_INLINE),
                ])
        };
        let hash = self.prune_result_guards(body, hash)?;
        if gates.runs_on(Step::Sroa, at(&[])) {
            let copies = |t| OwnCx::copies(self, t) == Tri::Yes;
            let spill = gates.knobs(Step::Sroa).cold_spill;
            pass(
                || OwnCx::names(self),
                "sroa",
                body,
                |body, rec| {
                    rec.given("spill", spill);
                    crate::sroa::run(
                        body,
                        OptEnv::pool(self),
                        &|t| rec.ask("copies", t, || copies(t)),
                        spill,
                        &|def| rec.ask("intrinsic", def, || self.has_intrinsic(def)),
                    )
                },
            )
            .map_err(|e| NotImplemented::bug(Stage::Collect, e))?;
        }
        // A match on an inlined body's constructors jumps to its arms.
        if gates.runs_on(Step::KnownCtor, at(&[])) {
            let copies = |t| OwnCx::copies(self, t) == Tri::Yes;
            let payload = self.ctor_payload();
            let target = OptEnv::pool(self).target();
            pass(
                || OwnCx::names(self),
                "map_returns",
                body,
                |body, rec| {
                    crate::known_ctor::map_returns(
                        body,
                        &|t| rec.ask("copies", t, || copies(t)),
                        &|t| {
                            rec.ask("plain", t, || {
                                !OwnCx::counted(self, t) && self.holds_drop(t) == Tri::No
                            })
                        },
                        target,
                    )
                },
            );
            pass(
                || OwnCx::names(self),
                "known_ctor",
                body,
                |body, rec| {
                    rec.given("temp", payload);
                    let copies = |t| rec.ask("copies", t, || copies(t));
                    crate::known_ctor::run(body, &copies, payload)
                },
            )
            .map_err(|e| NotImplemented::bug(Stage::Collect, e))?;
        }
        // In a release build, the result's integer operators and its
        // `std.simd` operations on known operands fold too, lane by lane.
        let mut hash = hash;
        let mut known = false;
        let mut expanded = false;
        let folded = if folding {
            // Only the final instance grows. Priced callee copies cannot
            // expand again in each parent.
            expanded = gates.runs_on(Step::Unroll, at(&[]))
                && pass(
                    || OwnCx::names(self),
                    "unroll",
                    body,
                    |body, _| crate::unroll::run(body, OptEnv::pool(self).target()),
                )
                .map_err(|e| NotImplemented::bug(Stage::Collect, e))?;
            // A tag test a dominating test on the same place decides goes
            // to its known arm (#2993), before the folder settles what that
            // decides and sweeps what it leaves unreached.
            // So does a comparison, or a bounds check, a dominating
            // comparison of the same operands decides (#3015).
            let access = |c: &Callee| {
                let Callee::Item { def, .. } = *c else {
                    return None;
                };
                match self.intrinsic(def).as_deref()? {
                    "bytes_len" => Some(crate::known_variant::Check::Len),
                    "bytes_at" => Some(crate::known_variant::Check::At),
                    "bytes_slice" => Some(crate::known_variant::Check::Slice),
                    _ => None,
                }
            };
            known = gates.runs_on(Step::KnownVariant, at(&[]))
                && pass(
                    || OwnCx::names(self),
                    "known_variant",
                    body,
                    |body, rec| {
                        crate::known_variant::run(
                            body,
                            &|c| rec.ask("writes", c, || self.declared_write(c)),
                            &|c| rec.ask("access", c, || access(c)),
                            OptEnv::pool(self).target(),
                        )
                    },
                );
            known |= expanded;
            fold(self, body, known)
        } else if gates.runs_on(Step::Specialize, at(&[])) {
            pass(
                || OwnCx::names(self),
                "specialize",
                body,
                |body, _| {
                    let target = OptEnv::pool(self).target();
                    replace(body, hd_mono::defaults::specialize(body, &[], target))
                },
            )
        } else {
            false
        };
        let changed = folded;
        // What the decided tests read, and the loans and locals that
        // carried it, go (`crate::dead`).
        // So does the loan a builtin `clone`'s receiver took.
        let facts = at(&[
            (known, fact::KNOWN),
            (expanded, fact::EXPANDED),
            (changed, fact::CHANGED),
        ]);
        if gates.runs_on(Step::DiscardDead, facts) {
            self.discard_dead(body);
            if gates.runs_on(Step::FoldInitializers, facts) {
                let next =
                    crate::inline::recorded(self, "fold_initializers", body, hash, |env, body| {
                        crate::inline::fold_initializers(env, body, hash)
                    });
                if next != hash {
                    hash = next;
                    fold(self, body, true);
                    self.discard_dead(body);
                }
            }
            // Sinking arithmetic past a reservation must never delay an
            // overflow panic. Optimization and overflow mode are independent.
            if gates.runs_on(Step::ForwardCopies, facts) {
                use hd_tir::own::full_copy::{self, Memory};
                let memory = |callee: &Callee| {
                    let Callee::Item { def, .. } = *callee else {
                        return Memory::Other;
                    };
                    match self.intrinsic(def).as_deref() {
                        Some("mem_new_string") => Memory::Fresh,
                        Some("ptr_offset") => Memory::Offset,
                        Some("mem_string_bytes") => Memory::Base,
                        Some("bytes_len") => Memory::Length,
                        Some("mem_copy") => Memory::Copy,
                        Some(
                            "mem_store_u8" | "mem_store_u16" | "mem_store_u32" | "mem_store_u64"
                            | "mem_fill",
                        ) => Memory::Write,
                        _ => Memory::Other,
                    }
                };
                if pass(
                    || OwnCx::names(self),
                    "forward_copies",
                    body,
                    |body, rec| {
                        full_copy::forward(
                            body,
                            &|c| rec.ask("memory", c, || memory(c)),
                            &|b, word| {
                                rec.ask("room_pointer", PlaceAt(b, word), || {
                                    self.room_pointer(b, word)
                                })
                            },
                        )
                    },
                )
                .map_err(|e| NotImplemented::bug(Stage::Collect, e))?
                {
                    self.discard_dead(body);
                }
                // Only ordinary writes to fresh storage and its
                // deallocator can go. Atomics and copies may observe
                // other storage even though they write argument zero.
                let plain = |callee: &Callee| {
                    let op = self.call_memory(callee);
                    if matches!(op, CallMemory::Write(_))
                        && !matches!(memory(callee), Memory::Write)
                        && !matches!(callee, Callee::Item { def, .. } if self.frees(*def))
                    {
                        CallMemory::None
                    } else {
                        op
                    }
                };
                if pass(
                    || OwnCx::names(self),
                    "dead_allocations",
                    body,
                    |body, rec| {
                        crate::dead::allocations(
                            body,
                            &|c| rec.ask("call_memory", c, || plain(c)),
                            &|t| rec.ask("drops", t, || self.drops(t)),
                        )
                    },
                ) {
                    self.discard_dead(body);
                }
            }
        }
        // Copies, folds and sweeps leave capture facts behind the closures
        // and references they removed: recompute them from what is left
        // (`hd_tir::inline::settle_captures`), once, for every later pass.
        if gates.runs_on(Step::SettleCaptures, facts) {
            pass(
                || OwnCx::names(self),
                "settle_captures",
                body,
                |body, _| hd_tir::inline::settle_captures(body),
            );
        }
        // Those folds can decide what read a copied walk's handle record.
        let variants = instance && body.tags.contains(&Tag::NewVariant);
        let hash = if gates.runs_on(
            Step::DropUnreadRecords,
            facts | fact::of(&[(variants, fact::VARIANTS)]),
        ) {
            crate::structure_specialize::drop_unread_records(self, body, hash)
        } else {
            hash
        };
        // Inlining can leave constant assignments behind the calls it
        // erased. Fold them before judging this copy at its caller.
        if gates.runs_on(Step::TagMap, facts) {
            pass(
                || OwnCx::names(self),
                "tag_map",
                body,
                |body, rec| {
                    crate::tag_map::run(body, &|ty| {
                        rec.ask("variants", ty, || self.logical_variants(ty))
                    })
                },
            )
            .map_err(|e| NotImplemented::bug(Stage::Collect, e))?;
        }
        // Price the same void continuation graph that will be spliced.
        // This keeps lexical scopes and explicit cleanup operations intact.
        if gates.runs_on(Step::Control, facts) {
            pass(
                || OwnCx::names(self),
                "control",
                body,
                |body, _| crate::control::run(body, OptEnv::pool(self).target()),
            )
            .map_err(|e| NotImplemented::bug(Stage::Collect, e))?;
        }
        Ok(hash)
    }
}

/// Puts `made` in place of `body`; whether there was one.
fn replace(body: &mut Body, made: Option<Body>) -> bool {
    let changed = made.is_some();
    if let Some(made) = made {
        *body = made;
    }
    changed
}

/// The default folder with the target's vector shapes; whether it folded.
fn fold(env: &impl CleanupEnv, body: &mut Body, swept: bool) -> bool {
    pass(
        || OwnCx::names(env),
        "fold",
        body,
        |body, rec| {
            rec.given("swept", swept);
            let shapes = |t| rec.ask("shape", t, || env.lane_shape(t));
            let target = OptEnv::pool(env).target();
            let made = hd_mono::defaults::fold(body, &shapes, swept, target);
            replace(body, made)
        },
    )
}

/// Specialize a proven fact slot, preserving the promoted receiver ABI.
/// A missing template or cast leaves the generic lookup intact.
pub fn fact_find_tir(
    env: &dyn OptEnv,
    def: DefId,
    args: TyList,
    slot: Option<usize>,
    by_value: bool,
    (list, index_trait, option): (DefId, DefId, DefId),
) -> Option<StageResult<(Body, Hash128)>> {
    use hd_tir::ir::{
        ChoiceKind, Coercion, NONE, Place, PlaceRoot, Proj, Providers, ReadMode, TirBuilder,
        local_flags, ref_word,
    };
    let reads = env.reads_fact(def);
    let (raw, hash) = env.checked_body(def)?;
    let pool = env.pool();
    let pick = |t, s, a| OptEnv::select_choice(env, t, s, a);
    let raw = hd_mono::instantiate(pool, env, def, args, Cow::Borrowed(raw), &pick);
    let receiver_ty = *raw
        .local_ty
        .get(*hd_tir::own::params(&raw).first()? as usize)?;
    let ret = *raw.ty.get(*raw.sub_root.first()? as usize)?;
    let (receiver_ty, borrowed) = match pool.get(receiver_ty) {
        TyData::Ref { inner, .. } if by_value => (inner, false),
        TyData::Ref { .. } => (receiver_ty, true),
        _ => (receiver_ty, false),
    };
    let syn = hd_base::NodeIdx::NONE;
    let mut b = TirBuilder::new(def, raw.kind);
    let this = b.local(
        receiver_ty,
        hd_base::Symbol::from_raw(0),
        local_flags::PARAM,
        syn,
    );
    let block = b.open_block();
    let result = if let Some(slot) = slot {
        let (site, callee, targs) = (0..raw.len())
            .filter(|&i| raw.tags[i] == Tag::Call)
            .find_map(|i| {
                let callee @ Callee::Item { def, targs, .. } = raw.callee(i)? else {
                    return None;
                };
                (env.intrinsic(def).as_deref() == Some("downcast_ref"))
                    .then_some((i, callee, targs))
            })?;
        let downcast_ty = raw.ty[site];
        let recv_ty = raw.value_ty(*raw.call_args(site).first()?)?;
        let field_ty = hd_mono::facts::SourceEnv::fact_items_type(env)?;
        let elem_ty = pool.sole_arg(field_ty, list)?;
        // The slot proof names the lookup argument. Only synthesize
        // a cast to that exact type, even if the template changes.
        if pool.list_items(targs).first() != pool.list_items(args).last() {
            return None;
        }
        // `Index::index(&self.items, slot)`: the context proves the
        // literal list complete and the fact in this slot; the index
        // keeps its one bounds check.
        let mut proj = if borrowed {
            vec![Proj::Deref]
        } else {
            Vec::new()
        };
        // `items` is the `*List` every copy of the `Facts` shares.
        proj.extend([Proj::Field(0), Proj::Deref]);
        let place = b.place(&Place {
            root: PlaceRoot::Local(this),
            proj,
        });
        let items_ref = pool.reference(field_ty, false, false);
        let items = b.emit(Tag::Ref, place, ref_word::LOCAL, items_ref, syn);
        let usize_ty = Ty::prim(hd_types::Prim::Usize);
        let index = b.const_value(usize_ty, slot as u64);
        let index_call = Callee::TraitMethod {
            trait_: index_trait,
            method: env.index_method(),
            self_ty: field_ty,
            targs: pool.list(&[usize_ty]),
            choice: (ChoiceKind::Bound, 0),
        };
        let elem_ref = pool.reference(elem_ty, false, false);
        let at = b.call(&index_call, &[items, index], Providers::None, elem_ref, syn);
        let place = b.place(&Place {
            root: PlaceRoot::Value(at),
            proj: vec![Proj::Deref],
        });
        let item = b.emit(Tag::Read, place, ReadMode::Borrow as u32, elem_ty, syn);
        let receiver = b.coerce(Coercion::Weaken, NONE, item, recv_ty, syn);
        let found = b.call(&callee, &[receiver], Providers::None, downcast_ty, syn);
        if reads {
            let ref_ty = pool.sole_arg(downcast_ty, option)?;
            let ty = pool.sole_arg(ret, option)?;
            let reference = b.payload(found, (1, 0), ReadMode::Move, ref_ty, syn);
            let place = b.place(&Place {
                root: PlaceRoot::Value(reference),
                proj: vec![Proj::Deref],
            });
            let value = b.emit(Tag::Read, place, ReadMode::Copy as u32, ty, syn);
            let values = b.refs_record(&[value]);
            b.emit(Tag::NewVariant, 1, values, ret, syn)
        } else {
            found
        }
    } else {
        let values = b.refs_record(&[]);
        b.emit(Tag::NewVariant, 0, values, ret, syn)
    };
    let root = b.close_block(block, Some(result), ret, syn);
    Some(
        b.finish(root, &[])
            .map(|mut body| {
                hd_tir::inline::rechoose(&mut body, &pick);
                (body, *hash)
            })
            .map_err(|e| NotImplemented::bug(Stage::Collect, format!("fact slot body: {e:?}"))),
    )
}
