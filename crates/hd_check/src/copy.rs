//! Whether a value of a type copies (`ref.move`, `ref.copy`), as the passes
//! over checked bodies ask it: hd's checker (`selfhost/src/check`) has judged
//! every move by then.

use hd_base::HashMap;
use hd_iface::{Item, ItemData};
use hd_types::ANON_SUM;
use hd_types::AdtId;
use hd_types::{CopyDecl, ParamRef, Ty, TyData, Types};

/// A member type's own answer ([`blocker`]): the blocker it holds, if
/// any, and whether that answer depends on the body (`open`).
#[derive(Clone, Copy)]
pub struct CopyAnswer {
    pub blocker: Option<Ty>,
    pub open: bool,
}

type CopyContext<'w, 'p> = (
    Types<'p>,
    &'w dyn Fn(hd_base::DefId) -> Option<&'p Item>,
    hd_base::DefId, // the `Copy` trait
);

/// The checker's Copy rule for compiler ownership after checking. Local
/// references are reborrowed bits here; the checker already checked their
/// exclusive moves. Nominal `!Copy` and open parameter rules remain shared.
/// Callers share the checker's published closed answers and cache each newly
/// answered member. The same iterative walk handles instantiated types not
/// visited while checking a generic body; no second ownership rule is needed.
pub fn copy_answer<'p>(
    pool: Types<'p>,
    item: &dyn Fn(hd_base::DefId) -> Option<&'p Item>,
    copy: hd_base::DefId,
    t: Ty,
    normalize: &mut dyn FnMut(Ty) -> Ty,
    known: &mut dyn FnMut(Ty) -> Option<CopyAnswer>,
    done: &mut dyn FnMut(Ty, CopyAnswer),
) -> CopyAnswer {
    known(t).unwrap_or_else(|| blocker((pool, item, copy), t, normalize, known, done))
}

/// One type the walk of [`blocker`] has entered and not finished: its
/// member types not yet asked, its answer so far, and the shallowest
/// stack level a member on the stack (a cycle) reached.
struct CopyFrame {
    t: Ty,
    members: Vec<Ty>,
    next: usize,
    answer: CopyAnswer,
    low: usize,
}

/// What `t` holds by itself, before its member types: a blocker, or the
/// member types to ask in field order. A reference copies: a local `&mut` is
/// bits that a use reborrows here.
fn copy_step(cx: CopyContext<'_, '_>, t: Ty) -> Result<Option<Ty>, Vec<Ty>> {
    let (pool, find, copy) = cx;
    match pool.get(t) {
        TyData::Ref { .. } => Ok(None),

        // A closure copies when its captures do (`fn.closure.copy`).
        TyData::Adt(ANON_SUM | AdtId::Product { .. }, args)
        | TyData::Closure { captures: args, .. } => Err(pool.list_items(args).to_vec()),
        TyData::Param(p) => Ok((!param_copies((pool, find, copy), p)).then_some(t)),
        // An opaque result copies only when its written bound implies
        // `Copy`: the hidden type's copies do not leak (`ref.copy.opaque`).
        TyData::Opaque { bound, .. } => {
            let copies = pool.trait_value(bound).is_some_and(|(trait_, _)| {
                hd_iface::iface::trait_implies_copy(pool, find, copy, trait_)
            });
            Ok((!copies).then_some(t))
        }
        TyData::Assoc { assoc, .. } => {
            let copies = find(assoc).is_some_and(|item| match &item.data {
                ItemData::AssocType { bounds, .. } => bounds.iter().any(|&bound| {
                    pool.trait_value(bound).is_some_and(|(trait_, _)| {
                        hd_iface::iface::trait_implies_copy(pool, find, copy, trait_)
                    })
                }),
                _ => false,
            });
            Ok((!copies).then_some(t))
        }
        TyData::Adt(AdtId::Declared(def), args) => {
            let Some(item) = find(def) else {
                return Ok(None);
            };
            match item.copy_decl() {
                CopyDecl::Copies => Ok(None),
                CopyDecl::NotCopy(_) => Ok(Some(t)),
                CopyDecl::Members(ms) => {
                    let type_items = pool.list_items(args);
                    Err(ms
                        .iter()
                        .map(|&m| pool.subst_owner(m, def, type_items))
                        .collect())
                }
            }
        }
        // Values that copy, or hold no value of their own here.
        TyData::Prim(_)
        | TyData::Never
        | TyData::Poison
        | TyData::Fn { .. }
        | TyData::TraitValue { .. }
        | TyData::Const(_)
        | TyData::Infer(_)
        | TyData::Canon(_)
        | TyData::Row(_)
        | TyData::Context(_) => Ok(None),
    }
}

/// The part of `t` that keeps a value of it from being copied
/// (`ref.move.holds`, `ref.copy.structure`): a `&mut`, a type declared
/// `!Copy`, or a type parameter that is not `Copy`, held by value in a
/// struct, enum, tuple, optional or union: the first one in field order.
///
/// An iterative post-order over the member types, as rustc's
/// `is_copy_raw` query answers each type once and caches it: each type
/// entered gets its own answer, its first member's blocker in field order
/// or none, and `done` receives it, clear or blocked, so every level of a
/// nest is answered by one walk and a later question about any of them is
/// one probe. `known` answers a member type asked before, and a known
/// answer is not walked again. A type's answer is `open` when it met a
/// type parameter or a projection, whose answer depends on the body. A
/// member already on the stack (a type that holds itself, which the
/// value rule rejects) counts as clear, as a depth-first walk's visited
/// set did; the types of that cycle do not reach `done`, since their
/// answer assumed it. Work: one step per distinct member type entered,
/// at any depth, with no native recursion.
fn blocker(
    cx: CopyContext<'_, '_>,
    t: Ty,
    normalize: &mut dyn FnMut(Ty) -> Ty,
    known: &mut dyn FnMut(Ty) -> Option<CopyAnswer>,
    done: &mut dyn FnMut(Ty, CopyAnswer),
) -> CopyAnswer {
    let mut walk = CopyWalk {
        cx,
        normalize,
        known,
        done,
        finished: HashMap::default(),
        on_stack: HashMap::default(),
        stack: Vec::new(),
    };
    match walk.enter(t) {
        Some((a, _)) => a,
        None => walk.run(),
    }
}

/// The state of one [`blocker`] walk.
struct CopyWalk<'w, 'p> {
    cx: CopyContext<'w, 'p>,
    normalize: &'w mut dyn FnMut(Ty) -> Ty,
    known: &'w mut dyn FnMut(Ty) -> Option<CopyAnswer>,
    done: &'w mut dyn FnMut(Ty, CopyAnswer),
    /// Each type answered by this walk, for a type met twice, with the
    /// shallowest stack level its answer assumed (`usize::MAX`: none).
    finished: HashMap<Ty, (CopyAnswer, usize)>,
    /// Each type entered and not finished, by its stack level.
    on_stack: HashMap<Ty, usize>,
    stack: Vec<CopyFrame>,
}

impl CopyWalk<'_, '_> {
    /// Asks member type `u`: its answer and the shallowest stack level it
    /// assumed, or `None` when it was pushed to be walked.
    fn enter(&mut self, u: Ty) -> Option<(CopyAnswer, usize)> {
        let pool = self.cx.0;
        let mut open = false;
        let u = if matches!(pool.get(u), TyData::Assoc { .. }) {
            open = true;
            (self.normalize)(u)
        } else {
            u
        };
        let depth = self.stack.len();
        let answered = if let Some(&d) = self.on_stack.get(&u) {
            Some((
                CopyAnswer {
                    blocker: None,
                    open,
                },
                d,
            ))
        } else if let Some(&a) = self.finished.get(&u) {
            Some(a)
        } else if depth > 0
            && let Some(a) = (self.known)(u)
        {
            Some((a, usize::MAX))
        } else {
            None
        };
        if let Some((a, low)) = answered {
            let open = a.open || open;
            return Some((
                CopyAnswer {
                    blocker: a.blocker,
                    open,
                },
                low,
            ));
        }
        // Count actual member expansion, after all memo/cycle answers.
        // Both checker and ownership queries now use this shared walk.
        hd_types::work::type_node();
        open |= matches!(pool.get(u), TyData::Param(_) | TyData::Assoc { .. });
        match copy_step(self.cx, u) {
            Ok(blocker) => {
                let a = CopyAnswer { blocker, open };
                self.finished.insert(u, (a, usize::MAX));
                (self.done)(u, a);
                Some((a, usize::MAX))
            }
            Err(members) => {
                self.on_stack.insert(u, depth);
                self.stack.push(CopyFrame {
                    t: u,
                    members,
                    next: 0,
                    answer: CopyAnswer {
                        blocker: None,
                        open,
                    },
                    low: depth,
                });
                None
            }
        }
    }

    /// Walks the frames on the stack to the root's answer: each frame
    /// takes its member's answer, then asks its next member or finishes.
    fn run(&mut self) -> CopyAnswer {
        let mut result: Option<(CopyAnswer, usize)> = None;
        let mut root = CopyAnswer {
            blocker: None,
            open: false,
        };
        while let Some(mut top) = self.stack.pop() {
            if let Some((a, low)) = result.take() {
                top.answer.open |= a.open;
                top.low = top.low.min(low);
                if a.blocker.is_some() {
                    top.answer.blocker = a.blocker;
                    // An ownership query keeps looking past a parameter blocker:
                    // a concrete !Copy part makes every instance noncopyable.
                    if a.blocker.is_some_and(|t| {
                        !matches!(self.cx.0.get(t), TyData::Param(_) | TyData::Assoc { .. })
                    }) {
                        top.next = top.members.len();
                    }
                }
            }
            if top.next < top.members.len() {
                let u = top.members[top.next];
                top.next += 1;
                self.stack.push(top);
                result = self.enter(u);
                continue;
            }
            self.on_stack.remove(&top.t);
            // A clear answer that assumed a type still on the stack is
            // clear only if that type is: it stays out of the memo.
            let low = if top.low >= self.stack.len() || top.answer.blocker.is_some() {
                (self.done)(top.t, top.answer);
                usize::MAX
            } else {
                top.low
            };
            self.finished.insert(top.t, (top.answer, low));
            root = top.answer;
            result = Some((top.answer, low));
        }
        root
    }
}

/// Whether type parameter `p` is `Copy`: it has a bound on a trait that
/// implies it (`ref.copy.generic.explicit`). A trait's `Self` is `Copy`
/// only when the trait implies it (`ref.copy.trait.explicit`).
fn param_copies<'p>(
    (pool, find, copy): (
        Types<'p>,
        &dyn Fn(hd_base::DefId) -> Option<&'p Item>,
        hd_base::DefId,
    ),
    p: ParamRef,
) -> bool {
    let Some(item) = find(p.owner) else {
        return true;
    };
    if matches!(item.data, ItemData::Trait(_)) && p.index == 0 {
        return hd_iface::iface::trait_implies_copy(pool, find, copy, p.owner);
    }
    let generics = item.sig().map_or(&item.generics[..], |s| &s.generics[..]);
    let at = usize::from(p.index) - usize::from(matches!(item.data, ItemData::Trait(_)));
    generics.get(at).is_none_or(|g| {
        g.bounds.iter().any(|&b| {
            pool.trait_value(b)
                .is_some_and(|(d, _)| hd_iface::iface::trait_implies_copy(pool, find, copy, d))
        })
    })
}
