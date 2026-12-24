//! Which instructions may change a buffer room a local owns, besides the
//! writes at the owner that the derivation's links already record
//! (`docs/compiler/ownership.md`, "Elements of a room a local owns").
//!
//! A room has one owner, the storage holding its buffer
//! (`module.rt.buffer.not-copyable`), and its memory is reached only
//! through an address made from a read of that buffer's room pointer
//! ([`OwnCx::room_pointer`]). So the derivation reads a room a local owns
//! as part of the local's storage, as rustc's borrow checker reads
//! `&v[i]` as a borrow of `v`, once three more ways to change it are
//! known:
//!
//! - a raw memory write anywhere: a call the intrinsic table gives a raw
//!   address ([`OwnCx::raw_addresses`]) that may write, whatever its address;
//! - a call that may write and is given a value an address into a room may
//!   be made from, or a reference to a place holding one;
//! - nothing else, unless such an address goes where this walk cannot
//!   follow it: stored through a reference or into a local others reach,
//!   kept by a call, captured, or put in a context. Its owner is then
//!   **exposed**, and the derivation reads its room as any heap memory.
//!
//! The walk is forward over def-use, as sparse conditional constant
//! propagation is: a value's taint only grows (clean, an address, a holder
//! of one; and its owner local, or many), so it changes at most a few
//! times, and each change revisits its users. A local holds taint per
//! field path, as `frame::addresses` records a local's addressed places,
//! so `xs.len` stays clean while `xs.buffer` holds an address. Past
//! [`PATHS`] paths, one record of the whole local stands for them. Cost:
//! O(instructions + operand uses) for the values, each revisited at most
//! four times (two kinds, two owners), plus each local's reads and
//! references revisited at most `4 * (PATHS + 1)` times, as its records
//! rise.

use super::super::{CallMemory, OwnCx};
use crate::ir::slots;
use crate::ir::{Body, DEREF, IntrinsicOp, NONE, Root, Tag, u32_of};

/// The owner of a value made from the room pointers of more than one
/// local, or of rooms both a local and something else own.
pub(crate) const MANY: u32 = NONE - 1;
/// The owner of a room behind a reference that no local of the body holds,
/// as `[*$self .items .buffer .ptr]` reads: exposing it exposes no local.
pub(crate) const OTHER: u32 = NONE - 2;

/// What a value may carry: nothing, an address into a room, or a holder of
/// one (a struct with a `Ptr` field, a reference to a place that holds
/// one). A read through an address reads the room's elements, which are no
/// address into it; a read through a holder may read the address itself.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
enum Kind {
    #[default]
    Clean,
    Address,
    Holder,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Taint {
    kind: Kind,
    owner: u32,
}

const CLEAN: Taint = Taint {
    kind: Kind::Clean,
    owner: NONE,
};

impl Taint {
    /// The least taint above both.
    fn join(self, other: Self) -> Self {
        if other.kind == Kind::Clean {
            return self;
        }
        if self.kind == Kind::Clean {
            return other;
        }
        Self {
            kind: self.kind.max(other.kind),
            owner: if self.owner == other.owner {
                self.owner
            } else {
                MANY
            },
        }
    }
}

/// The facts [`reach`] gives the derivation and the verifier.
#[derive(Default)]
pub(crate) struct Rooms {
    /// Per instruction: it may change the room of a local the derivation
    /// reads as the local's storage.
    pub(crate) at: Vec<bool>,
    /// Per local: an address into its room went where [`reach`] cannot
    /// follow it, so its room is heap memory.
    pub(crate) exposed: Vec<bool>,
    /// Per value: when it may be an address into a room, the local whose
    /// room it is, or [`MANY`]; else `NONE`.
    pub(crate) owner: Vec<u32>,
    /// Per local: the same, for an address it may hold in any field.
    pub(crate) local_owner: Vec<u32>,
}

impl Rooms {
    /// The owner of the room a place through `root` dereferences first,
    /// or `NONE` when its first dereference is no room address.
    pub(crate) fn room_of(&self, root: Root) -> u32 {
        match root {
            Root::Value(v) => self.owner.get(v as usize).copied().unwrap_or(NONE),
            Root::Local(l) => self.local_owner.get(l as usize).copied().unwrap_or(NONE),
            _ => NONE,
        }
    }
}

/// The most field paths a local keeps apart before one record of all of it
/// stands for them.
const PATHS: usize = 8;

/// One local's tainted field path: step codes up to its first dereference.
struct Record {
    path: Vec<u32>,
    taint: Taint,
}

/// The [`Rooms`] of `b`. The derivation and the verifier both call it, so
/// they agree on every fact.
pub(crate) fn reach(b: &Body, cx: &dyn OwnCx) -> Rooms {
    let n = b.len();
    let locals = b.local_ty.len();
    // A closure reads a local it captures with no operand naming it, so a
    // store into one exposes. A reference to a local is a `Ref`, which
    // carries what the local holds.
    let mut shared = vec![false; locals];
    for &(_, c) in &b.inlined.shared {
        shared[b.cap_local[c as usize].idx()] = true;
    }
    let mut out = Rooms {
        at: vec![false; n],
        exposed: vec![false; locals],
        owner: vec![NONE; n],
        local_owner: vec![NONE; locals],
    };
    // A raw memory write changes any room, whatever its address.
    let mut seeded = false;
    for i in 0..n {
        crate::ir::flow::charge(1);
        if b.tags[i] == Tag::Call
            && let Some(c) = b.callee(i)
        {
            if cx.raw_addresses(&c) != 0 && cx.may_write(&c) {
                out.at[i] = true;
            }
        } else if b.tags[i] == Tag::Read && cx.room_pointer(b, b.data[i][0]) {
            seeded = true;
        } else if b.tags[i] == Tag::Closure {
            let rec = b.record(b.data[i][1]);
            for c in rec[0] as usize..(rec[0] + rec[1]) as usize {
                shared[b.cap_local[c].idx()] = true;
            }
        }
    }
    if !seeded {
        return out;
    }
    // A closure may change a room its owner's capture reaches, with no
    // instruction of this body naming it.
    out.exposed.clone_from(&shared);
    // Users of each value, and the reads and references of each local.
    let mut user_start = vec![0u32; n + 1];
    let mut users = Vec::new();
    let mut local_start = vec![0u32; locals + 1];
    let mut local_uses = Vec::new();
    let mut pairs: Vec<(u32, u32)> = Vec::new();
    for i in 0..n {
        slots(b, i, |_, v, word| {
            if word.uses_value()
                && let Some(x) = crate::ir::Ref(v).as_inst()
                && (x.0 as usize) < n
            {
                pairs.push((x.0, u32_of(i)));
            }
        });
        if matches!(b.tags[i], Tag::Read | Tag::Ref)
            && let Root::Local(l) = b.view(b.data[i][0]).root
        {
            local_start[l as usize + 1] += 1;
        }
    }
    for &(v, _) in &pairs {
        user_start[v as usize + 1] += 1;
    }
    for k in 1..=n {
        user_start[k] += user_start[k - 1];
    }
    users.resize(pairs.len(), NONE);
    let mut at = user_start.clone();
    for &(v, i) in &pairs {
        users[at[v as usize] as usize] = i;
        at[v as usize] += 1;
    }
    for k in 1..=locals {
        local_start[k] += local_start[k - 1];
    }
    local_uses.resize(local_start[locals] as usize, NONE);
    let mut at = local_start.clone();
    for i in 0..n {
        if matches!(b.tags[i], Tag::Read | Tag::Ref)
            && let Root::Local(l) = b.view(b.data[i][0]).root
        {
            local_uses[at[l as usize] as usize] = u32_of(i);
            at[l as usize] += 1;
        }
    }
    let mut taint = vec![CLEAN; n];
    // Each local holds an address into its own room at each path its room
    // pointer is read from: a read of a shorter path, or a reference to
    // one, holds that address too.
    let mut records: Vec<Vec<Record>> = (0..locals).map(|_| Vec::new()).collect();
    let mut steps = Vec::new();
    for i in 0..n {
        if b.tags[i] == Tag::Read && cx.room_pointer(b, b.data[i][0]) {
            let p = b.view(b.data[i][0]);
            steps.clear();
            p.push_steps(b, &mut steps);
            if let Root::Local(l) = p.root
                && !steps.contains(&DEREF)
                && !records[l as usize].iter().any(|r| r.path == steps)
            {
                records[l as usize].push(Record {
                    path: steps.clone(),
                    taint: Taint {
                        kind: Kind::Address,
                        owner: l,
                    },
                });
            }
        }
    }
    let mut exposed_all = false;
    let mut queue: Vec<u32> = (0..u32_of(n)).collect();
    queue.reverse();
    let mut queued = vec![true; n];
    let mut path = Vec::new();
    let mut ops = Vec::new();
    while let Some(x) = queue.pop() {
        crate::ir::flow::charge(1);
        let i = x as usize;
        queued[i] = false;
        let [a, w] = b.data[i];
        let tag = b.tags[i];
        let mut expose = |owner: u32, out: &mut Rooms| {
            if owner == MANY {
                exposed_all = true;
            } else if owner == OTHER {
            } else if let Some(e) = out.exposed.get_mut(owner as usize) {
                *e = true;
            }
        };
        let value = |v: u32, taint: &[Taint]| {
            crate::ir::Ref(v)
                .as_inst()
                .and_then(|r| taint.get(r.0 as usize).copied())
                .unwrap_or(CLEAN)
        };
        // The taint of `i`'s place word: what it reads or refers to, and
        // whether a dereference lies on the way.
        let place = |path: &mut Vec<u32>, taint: &[Taint], records: &[Vec<Record>]| {
            let p = b.view(a);
            path.clear();
            p.push_steps(b, path);
            let deref = path.iter().position(|&c| c == DEREF);
            let held = match p.root {
                Root::Value(v) => value(v, taint),
                Root::Local(l) => {
                    let own = &path[..deref.unwrap_or(path.len())];
                    records[l as usize]
                        .iter()
                        .filter(|r| {
                            let k = r.path.len().min(own.len());
                            r.path[..k] == own[..k]
                        })
                        .fold(CLEAN, |t, r| {
                            // A part of the local that holds the path holds
                            // the address; a part of the address is it.
                            t.join(if own.len() < r.path.len() {
                                Taint {
                                    kind: Kind::Holder,
                                    owner: r.taint.owner,
                                }
                            } else {
                                r.taint
                            })
                        })
                }
                _ => CLEAN,
            };
            (held, deref.is_some(), p)
        };
        let mut result = CLEAN;
        match tag {
            Tag::Read => {
                let (held, deref, p) = place(&mut path, &taint, &records);
                result = if cx.room_pointer(b, a) {
                    // The room pointer of the local read, or of the one a
                    // holder read through names, or of a room behind a
                    // reference no local here owns.
                    let owner = match p.root {
                        Root::Local(l) if !deref => l,
                        _ if held.kind != Kind::Clean => held.owner,
                        _ => OTHER,
                    };
                    Taint {
                        kind: Kind::Address,
                        owner,
                    }
                } else {
                    // Through an address, a room's elements, which hold
                    // values of the element type and no address into the
                    // room their owner's buffer is; through a holder, what
                    // may hold one.
                    match (held.kind, deref) {
                        (Kind::Address, true) => CLEAN,
                        _ => held,
                    }
                };
            }
            Tag::Ref => {
                let (held, deref, _) = place(&mut path, &taint, &records);
                if held.kind != Kind::Clean {
                    result = Taint {
                        kind: if deref && held.kind == Kind::Address {
                            Kind::Address
                        } else {
                            Kind::Holder
                        },
                        owner: held.owner,
                    };
                }
            }
            Tag::Store => {
                let t = value(w, &taint);
                if t.kind != Kind::Clean {
                    let p = b.view(a);
                    path.clear();
                    p.push_steps(b, &mut path);
                    match p.root {
                        Root::Local(l) if !path.contains(&DEREF) && !shared[l as usize] => {
                            let rows = &mut records[l as usize];
                            // A record of the whole local takes every store.
                            let grew = match rows
                                .iter()
                                .position(|r| r.path == path || r.path.is_empty())
                            {
                                Some(k) => {
                                    let r = &mut rows[k];
                                    // All of the local holds what a part does.
                                    let t = if r.path == path {
                                        t
                                    } else {
                                        Taint {
                                            kind: Kind::Holder,
                                            owner: t.owner,
                                        }
                                    };
                                    let grew = r.taint.join(t) != r.taint;
                                    r.taint = r.taint.join(t);
                                    grew
                                }
                                // Past `PATHS` paths, one record of the whole
                                // local, a holder of every address its rows
                                // held, keeps the requeues per local bounded.
                                None if rows.len() >= PATHS => {
                                    let all = rows.iter().fold(t, |a, r| a.join(r.taint));
                                    rows.clear();
                                    rows.push(Record {
                                        path: Vec::new(),
                                        taint: Taint {
                                            kind: Kind::Holder,
                                            owner: all.owner,
                                        },
                                    });
                                    true
                                }
                                None => {
                                    rows.push(Record {
                                        path: path.clone(),
                                        taint: t,
                                    });
                                    true
                                }
                            };
                            if grew {
                                let (lo, hi) =
                                    (local_start[l as usize], local_start[l as usize + 1]);
                                for &u in &local_uses[lo as usize..hi as usize] {
                                    if !queued[u as usize] {
                                        queued[u as usize] = true;
                                        queue.push(u);
                                    }
                                }
                            }
                        }
                        // Through a reference, into a global or raw memory,
                        // or into a local something else reaches.
                        _ => expose(t.owner, &mut out),
                    }
                }
            }
            Tag::Break => {
                let t = value(w, &taint);
                if let Some(&to) = b.label_inst.get(a as usize)
                    && (to as usize) < n
                    && taint[to as usize].join(t) != taint[to as usize]
                {
                    taint[to as usize] = taint[to as usize].join(t);
                    push_users(to, &user_start, &users, &mut queued, &mut queue);
                }
            }
            _ => {
                ops.clear();
                slots(b, i, |_, v, word| {
                    if word.uses_value() {
                        ops.push(v);
                    }
                });
                let held = ops.iter().fold(CLEAN, |t, &v| t.join(value(v, &taint)));
                if held.kind != Kind::Clean {
                    match tag {
                        Tag::Call | Tag::CallValue | Tag::DefaultCall | Tag::Intrinsic => {
                            let callee = (tag == Tag::Call).then(|| b.callee(i)).flatten();
                            let may = match tag {
                                Tag::Call => callee.as_ref().is_none_or(|c| cx.may_write(c)),
                                Tag::Intrinsic => {
                                    IntrinsicOp::from_u32(a) == Some(IntrinsicOp::Item)
                                }
                                _ => true,
                            };
                            // A pure call keeps nothing; one that writes may
                            // write the room, and may keep the address.
                            if may {
                                out.at[i] = true;
                                match &callee {
                                    Some(c) => {
                                        let args = b.call_args(i);
                                        for (k, &v) in args.iter().enumerate() {
                                            let t = value(v, &taint);
                                            if t.kind != Kind::Clean && cx.keeps(c, k, args.len()) {
                                                expose(t.owner, &mut out);
                                            }
                                        }
                                    }
                                    // Not a direct call: nothing says what it keeps.
                                    None => expose(held.owner, &mut out),
                                }
                            }
                            let derives = callee.as_ref().is_some_and(|c| {
                                matches!(cx.call_memory(c), CallMemory::Derive(_))
                                    || cx.plain_result(c)
                            });
                            result = Taint {
                                kind: if derives { Kind::Address } else { Kind::Holder },
                                owner: held.owner,
                            };
                        }
                        Tag::Prim
                        | Tag::And
                        | Tag::Or
                        | Tag::Is
                        | Tag::Coerce
                        | Tag::NewStruct
                        | Tag::CopyStruct
                        | Tag::NewVariant
                        | Tag::NewTuple
                        | Tag::RefIdentity
                        | Tag::Vector
                        | Tag::Block
                        | Tag::Scope
                        | Tag::If
                        | Tag::Loop
                        | Tag::Match => result = held,
                        // Uses that end, test or count a value carry nothing.
                        Tag::Drop
                        | Tag::LoanEnd
                        | Tag::LoanBegin
                        | Tag::LoanClose
                        | Tag::OwnLoans
                        | Tag::Retain
                        | Tag::Release
                        | Tag::SwitchTag
                        | Tag::SwitchInt
                        | Tag::Guard
                        | Tag::ToArm
                        | Tag::FlagSet
                        | Tag::FlagClear
                        | Tag::Return
                        | Tag::Continue
                        | Tag::Unreachable
                        | Tag::Box => {}
                        // A capture, a context, a suspension, or anything
                        // else may carry the address past this walk.
                        _ => {
                            expose(held.owner, &mut out);
                            result = Taint {
                                kind: Kind::Holder,
                                owner: held.owner,
                            };
                        }
                    }
                }
            }
        }
        if taint[i].join(result) != taint[i] {
            taint[i] = taint[i].join(result);
            push_users(x, &user_start, &users, &mut queued, &mut queue);
        }
    }
    if exposed_all {
        out.exposed.fill(true);
    }
    let address = |t: Taint| {
        if t.kind == Kind::Address {
            t.owner
        } else {
            NONE
        }
    };
    for (o, &t) in out.owner.iter_mut().zip(&taint) {
        *o = address(t);
    }
    for (o, rows) in out.local_owner.iter_mut().zip(&records) {
        *o = address(rows.iter().fold(CLEAN, |t, r| t.join(r.taint)));
    }
    out
}

fn push_users(v: u32, start: &[u32], users: &[u32], queued: &mut [bool], queue: &mut Vec<u32>) {
    for &u in &users[start[v as usize] as usize..start[v as usize + 1] as usize] {
        if !queued[u as usize] {
            queued[u as usize] = true;
            queue.push(u);
        }
    }
}
