//! A build constant's guards (`module.rt.thread.reachable`): the blocks
//! of a body that run only for one value of a constant such as
//! `threads_reachable()`, which is known once collection has seen the
//! whole program. Collection skips the blocks that do not run for the
//! value it holds, and the emitter builds only the arm that runs, so code
//! under a false guard is never built, in any build.
//!
//! A `bool` value implies the constant's value through `!`, `&&` and
//! `||`, so `!(threaded() && adopted())` and `threaded() && table == 0`
//! guard as `threaded()` does. Cost: one pass over the instructions, and
//! one more over the blocks that do not run.

use super::{Body, Callee, NONE, PrimOp, Ref, Tag, Word};
use hd_base::DefId;

/// What a `bool` value says about the constant: its value wherever the
/// value is true, and wherever it is false.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Implies {
    on_true: Option<bool>,
    on_false: Option<bool>,
}

/// Per instruction, what its value implies about the constant whose
/// calls `is_guard` names; empty when the body calls none.
#[derive(Default)]
pub struct Guards(Vec<Implies>);

impl Guards {
    #[must_use]
    pub fn new(b: &Body, is_guard: impl Fn(DefId) -> bool) -> Self {
        Self::indexed(b, |_, d| is_guard(d))
    }

    /// Like [`Self::new`], naming each query by its call row so a
    /// stored analysis can validate just the answers it used.
    #[must_use]
    pub fn indexed(b: &Body, mut is_guard: impl FnMut(usize, DefId) -> bool) -> Self {
        let guard: Vec<bool> = (0..b.len())
            .map(|i| {
                b.tags[i] == Tag::Call
                    && matches!(
                        b.callee(i),
                        Some(Callee::Item { def, .. }) if is_guard(i, def)
                    )
            })
            .collect();
        if !guard.contains(&true) {
            return Self::default();
        }
        let mut f = vec![Implies::default(); b.len()];
        let at = |f: &[Implies], v: u32| {
            Ref(v)
                .as_inst()
                .and_then(|r| f.get(r.0 as usize).copied())
                .unwrap_or_default()
        };
        // An operand comes before its user, so one forward pass sees it;
        // one that does not is read as implying nothing.
        for i in 0..b.len() {
            let [a, w] = b.data[i];
            f[i] = match b.tags[i] {
                _ if guard[i] => Implies {
                    on_true: Some(true),
                    on_false: Some(false),
                },
                Tag::Prim if PrimOp::from_u32(a) == Some(PrimOp::Not) => {
                    let x = b
                        .record(w)
                        .first()
                        .map_or_else(Implies::default, |&x| at(&f, x));
                    Implies {
                        on_true: x.on_false,
                        on_false: x.on_true,
                    }
                }
                Tag::Block => at(&f, w),
                // `a && b` is true only where both are, false where either is.
                Tag::And => {
                    let (x, y) = (at(&f, a), at(&f, w));
                    Implies {
                        on_true: x.on_true.or(y.on_true),
                        on_false: x.on_false.filter(|_| x.on_false == y.on_false),
                    }
                }
                Tag::Or => {
                    let (x, y) = (at(&f, a), at(&f, w));
                    Implies {
                        on_true: x.on_true.filter(|_| x.on_true == y.on_true),
                        on_false: x.on_false.or(y.on_false),
                    }
                }
                _ => Implies::default(),
            };
        }
        Self(f)
    }

    /// The value of `bool` value `v` where the constant is `g`, when its
    /// guards decide it.
    #[must_use]
    pub fn value(&self, v: u32, g: bool) -> Option<bool> {
        let f = Ref(v).as_inst().and_then(|r| self.0.get(r.0 as usize))?;
        if f.on_true == Some(!g) {
            Some(false)
        } else if f.on_false == Some(!g) {
            Some(true)
        } else {
            None
        }
    }

    /// Per instruction, whether it lies in a block that does not run where
    /// the constant is `g`: an `If` arm, or the right side of `&&` or
    /// `||`, that its decided condition skips. Empty when none does.
    #[must_use]
    pub fn dead(&self, b: &Body, g: bool) -> Vec<bool> {
        if self.0.is_empty() {
            return Vec::new();
        }
        let mut stack = Vec::new();
        for i in 0..b.len() {
            let [a, w] = b.data[i];
            let tag = b.tags[i];
            // An `If` skips the arm its decided condition does not take;
            // `&&` skips its right side on a false left, `||` on a true one.
            let skipped = match (tag, self.value(a, g)) {
                (Tag::If, Some(on)) => b.record(w).get(usize::from(on)).copied(),
                (Tag::And | Tag::Or, Some(left)) => (left == (tag == Tag::Or)).then_some(w),
                (_, None | Some(_)) => None,
            };
            stack.extend(skipped);
        }
        let mut dead = vec![false; b.len()];
        while let Some(blk) = stack.pop() {
            if blk == NONE || dead.get(blk as usize) != Some(&false) {
                continue;
            }
            dead[blk as usize] = true;
            for &x in b.record(b.data[blk as usize][0]) {
                if b.tags.get(x as usize) == Some(&Tag::Block) {
                    stack.push(x);
                    continue;
                }
                let Some(d) = dead.get_mut(x as usize) else {
                    continue;
                };
                *d = true;
                super::slots(b, x as usize, |_, inner, word| {
                    if word == Word::Block {
                        stack.push(inner);
                    }
                });
            }
        }
        dead
    }
}
