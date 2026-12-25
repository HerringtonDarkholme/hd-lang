//! The collection requests of one instance, in instruction order.
//! Like rustc's `items_of_instance`, the scan has no worklist. A request
//! names its operands by row in the immutable body. Only the drain assigns
//! instance keys, resolves choices and numbers crossings and vtables.

use hd_base::{
    DefId, Hash128, HashSet,
    wire::{Reader, Writer},
};
use hd_tir::ir::{Body, Callee, Coercion, Tag, guard::Guards, u32_of};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Type,
    Dead,
    Call,
    CallValue,
    Primitive,
    Default,
    Closure,
    Adapter,
    VTable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Effect {
    pub at: u32,
    /// Request layout, table slots, data and drop glue before the action.
    /// Distinct source types can coincide after substitution, so the drain
    /// still deduplicates the concrete layouts it hashes.
    pub first: bool,
    pub action: Action,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Effects {
    /// Direct calls inspected by guard analysis, including negative answers.
    guards: Vec<(u32, bool)>,
    pub(super) rows: Vec<Effect>,
    /// Even a guard outside a selected closure used to schedule a revisit.
    pub(super) guarded: bool,
}

/// A collection's cache. Only a successful walk publishes its entries.
pub trait Store {
    fn effects(&mut self, input: Scan<'_>) -> hd_base::StageResult<Effects>;
    fn finish(self: Box<Self>);
}

/// The instance key includes the definition, sub-body and type arguments.
/// The scope map is derived entirely from the body.
#[derive(Clone, Copy)]
pub struct Scan<'a> {
    pub instance: Hash128,
    pub args: hd_types::TyList,
    pub body: &'a Body,
    pub scope: Option<(u32, &'a [u32])>,
    pub threads: bool,
}

/// The bytes of [`Effects::write`], which name rows alone, as a list with
/// a word for each.
impl hd_tir::replay::Put for Effects {
    fn put(&self, s: &mut hd_tir::replay::Sink<'_>) {
        let mut w = Writer::default();
        self.write(&mut w);
        let words: Vec<u32> = w.bytes.into_iter().map(u32::from).collect();
        words.put(s);
    }
}

impl Scan<'_> {
    /// [`Scan::run`], recorded over the program's tables `names`.
    pub fn recorded<'p>(
        self,
        names: impl FnOnce() -> Option<hd_tir::replay::Names<'p>>,
        is_guard: impl Fn(DefId) -> bool,
    ) -> Effects {
        hd_tir::replay::observe(names, "effects", self.body, |_, rec| {
            rec.given("scope", self.scope.map(|(own, _)| own));
            rec.given("threads", self.threads);
            self.run(|d| rec.ask("is_guard", d, || is_guard(d)))
        })
    }

    /// Cost: one guard analysis and one linear scan. A repeated type cannot
    /// introduce data or drop glue its first use did not already reach.
    pub fn run(self, is_guard: impl Fn(DefId) -> bool) -> Effects {
        let Self {
            body,
            scope,
            threads,
            ..
        } = self;
        let mut guards = Vec::new();
        let dead = Guards::indexed(body, |i, d| {
            let answer = is_guard(d);
            guards.push((u32_of(i), answer));
            answer
        })
        .dead(body, threads);
        let mut seen = HashSet::default();
        let mut rows = Vec::new();
        for i in 0..body.len() {
            if scope.is_some_and(|(own, subs)| subs[i] != own) {
                continue;
            }
            let at = u32_of(i);
            if dead.get(i) == Some(&true) {
                rows.push(Effect {
                    at,
                    first: false,
                    action: Action::Dead,
                });
                continue;
            }
            let first = seen.insert(body.ty[i]);
            let Some(action) = action(body, i, first) else {
                continue;
            };
            rows.push(Effect { at, first, action });
        }
        Effects {
            guards,
            rows,
            guarded: !threads && dead.contains(&true),
        }
    }
}

fn action(body: &Body, i: usize, first: bool) -> Option<Action> {
    Some(match body.tags[i] {
        Tag::Call | Tag::Await => Action::Call,
        Tag::CallValue => Action::CallValue,
        Tag::Prim => Action::Primitive,
        Tag::DefaultCall => Action::Default,
        Tag::Closure => Action::Closure,
        Tag::ItemRef => Action::Adapter,
        Tag::Coerce
            if body.record(body.data[i][1]).first()
                == Some(&(Coercion::RefToTraitValue as u32)) =>
        {
            Action::VTable
        }
        _ if first => Action::Type,
        _ => return None,
    })
}

impl Effects {
    /// Only body-relative rows and flags cross builds. No interned IDs.
    pub fn write(&self, w: &mut Writer) {
        w.u8(u8::from(self.guarded));
        w.len_of(&self.guards);
        for &(row, answer) in &self.guards {
            w.u32(row);
            w.u8(u8::from(answer));
        }
        w.len_of(&self.rows);
        for row in &self.rows {
            w.u32(row.at);
            w.u8(if row.action == Action::Dead {
                2
            } else {
                u8::from(row.first)
            });
        }
    }

    /// Replay the guard queries against this run's declarations. The key
    /// covers the body, the instance and the value of the thread constant.
    pub fn read(
        bytes: &[u8],
        body: &Body,
        unchanged: impl Fn(DefId, bool) -> bool,
    ) -> Option<Self> {
        let mut r = Reader::new(bytes);
        let guarded = match r.u8() {
            0 => false,
            1 => true,
            _ => return None,
        };
        let n = r.count();
        if n > body.len() {
            return None;
        }
        let mut guards = Vec::with_capacity(n);
        for _ in 0..n {
            let at = r.u32();
            let i = at as usize;
            if body.tags.get(i) != Some(&Tag::Call) {
                return None;
            }
            let Callee::Item { def, .. } = body.callee(i)? else {
                return None;
            };
            let answer = match r.u8() {
                0 => false,
                1 => true,
                _ => return None,
            };
            if !unchanged(def, answer) {
                return None;
            }
            guards.push((at, answer));
        }
        let n = r.count();
        if n > body.len() {
            return None;
        }
        let mut rows = Vec::with_capacity(n);
        let mut prev = None;
        for _ in 0..n {
            let at = r.u32();
            if at as usize >= body.len() || prev.is_some_and(|x| x >= at) {
                return None;
            }
            prev = Some(at);
            let flag = r.u8();
            let first = flag == 1;
            let action = match flag {
                0 | 1 => action(body, at as usize, first)?,
                2 => Action::Dead,
                _ => return None,
            };
            rows.push(Effect { at, first, action });
        }
        (r.ok() && r.at_end()).then_some(Self {
            guards,
            rows,
            guarded,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hd_base::NodeIdx;
    use hd_tir::ir::{BodyKind, Callee, Providers, TirBuilder};
    use hd_types::{Ty, TyList};

    #[test]
    fn effects_keep_first_types_and_every_call_in_sub_body_order() {
        for width in [8, 128] {
            let item = DefId::from_raw(1);
            let mut b = TirBuilder::new(item, BodyKind::Fn);
            let mut subs = Vec::new();
            for i in 0..width {
                let block = b.open_block();
                b.close_block(block, None, Ty::VOID, NodeIdx::NONE);
                b.call(
                    &Callee::Item {
                        def: item,
                        targs: TyList::EMPTY,
                    },
                    &[],
                    Providers::None,
                    Ty::VOID,
                    NodeIdx::NONE,
                );
                subs.extend([i % 2; 2]);
            }
            let effects = Scan {
                instance: Hash128::default(),
                args: hd_types::TyList::EMPTY,
                body: b.body(),
                scope: Some((1, &subs)),
                threads: false,
            }
            .run(|_| false);
            let mut w = Writer::default();
            effects.write(&mut w);
            assert_eq!(
                Effects::read(&w.bytes, b.body(), |_, old| !old).as_ref(),
                Some(&effects)
            );
            assert!(Effects::read(&w.bytes, b.body(), |_, old| old).is_none());
            w.bytes.pop();
            assert!(Effects::read(&w.bytes, b.body(), |_, old| !old).is_none());
            assert!(!effects.guarded);
            assert_eq!(effects.rows.len(), width as usize / 2 + 1);
            assert_eq!(
                effects.rows[0],
                Effect {
                    at: 2,
                    first: true,
                    action: Action::Type
                }
            );
            for (k, row) in effects.rows[1..].iter().enumerate() {
                assert_eq!(
                    *row,
                    Effect {
                        at: u32_of(4 * k + 3),
                        first: false,
                        action: Action::Call
                    }
                );
            }
        }
    }
}
