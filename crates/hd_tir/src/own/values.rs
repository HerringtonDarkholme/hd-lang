//! Value locals (`docs/compiler/ownership.md#ownership-per-instance`):
//! which locals of a body name one value at a time, so a later pass can
//! read them as values, and which stay places.
//!
//! A local is a **place** when its storage is reached other than by
//! reading or storing it whole or by a field path: a `Ref` rooted at it,
//! directly or through a chain of reads (`%r = Read [$l]`, then
//! `Ref [%r .a]`), with no dereference on the way; a closure that shares
//! it through a cell; a cleanup suite that reads or writes it, which runs
//! at its scope's exits; or a store into an element or a variant payload
//! of it, which changes its buffer or its tag in place. A `Ref` or a store
//! through a dereference reaches what the local refers to, not the local.
//! A local defined in more than one block (stored in match arms or a loop
//! body as well as before them) is a place too: a read after such stores
//! would join values, and TIR has no join form. Every other local is a
//! **value**. Its definitions are its stores, whole or through fields,
//! and its entry value when it is a parameter, all in one block. A read of
//! a value local is the value its last definition before it made.
//!
//! The ownership statements (`Drop`, `FlagSet`, `FlagClear`)
//! are not counted: the passes write them, and the classification is of
//! what the checker and the inliner leave. It reads a body before the
//! passes or after them alike.

use crate::ir::{Body, NONE, Proj, Root, Tag, Topology, u32_of};

/// What one local of a body is ([`classify`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Local {
    /// Its storage is reached other than whole or by a field path.
    Place,
    /// It names one value at a time, made by this many definitions: its
    /// stores, plus one for a parameter's entry value. Zero for a local
    /// the body never stores or reads.
    Value(u32),
}

/// The class of each local of `b`, in `out` (one per local).
pub fn classify(b: &Body, out: &mut Vec<Local>) {
    let n = b.local_ty.len();
    out.clear();
    out.extend((0..n).map(|l| {
        let param = b.local_flags[l] & crate::ir::local_flags::PARAM != 0;
        Local::Value(u32::from(param))
    }));
    let place = |out: &mut Vec<Local>, l: u32| {
        if let Some(c) = out.get_mut(l as usize) {
            *c = Local::Place;
        }
    };
    for i in 0..b.len() {
        match b.tags[i] {
            Tag::Ref => {
                if let Some(l) = storage_local(b, b.data[i][0]) {
                    place(out, l);
                }
            }
            Tag::Store => {
                let p = b.view(b.data[i][0]);
                let Some(l) = p.local() else {
                    continue;
                };
                if p.steps(b).all(|s| matches!(s, Proj::Field(_))) {
                    if let Some(Local::Value(d)) = out.get_mut(l as usize) {
                        *d += 1;
                    }
                } else if storage_local(b, b.data[i][0]).is_some() {
                    place(out, l);
                }
            }
            Tag::Closure => {
                let rec = b.record(b.data[i][1]);
                for c in rec[0]..rec[0] + rec[1] {
                    if b.cap_mode.get(c as usize).is_some_and(|m| m.shares()) {
                        place(out, b.cap_local[c as usize].raw());
                    }
                }
            }
            _ => {}
        }
    }
    joined_places(b, out);
}

/// Marks as places the value locals defined in more than one block: a
/// local stored on more than one path (match arms, loop iterations) has
/// reads that join values, which TIR has no form for. A parameter's
/// entry value is defined in its sub-body's root block.
fn joined_places(b: &Body, out: &mut [Local]) {
    if !out.iter().any(|c| matches!(c, Local::Value(d) if *d > 1)) {
        return;
    }
    let mut home = vec![NONE; out.len()];
    let root = b.sub_root.first().copied().unwrap_or(NONE);
    for (l, h) in home.iter_mut().enumerate() {
        if b.local_flags[l] & crate::ir::local_flags::PARAM != 0 {
            *h = root;
        }
    }
    for s in 1..b.sub_params.len() {
        for &l in b.sub_param_locals(s) {
            if let Some(h) = home.get_mut(l as usize) {
                *h = b.sub_root[s];
            }
        }
    }
    for i in 0..b.len() {
        if b.tags[i] != Tag::Block {
            continue;
        }
        for &m in b.record(b.data[i][0]) {
            let m = m as usize;
            if m >= b.len() || b.tags[m] != Tag::Store {
                continue;
            }
            let p = b.view(b.data[m][0]);
            let Some(l) = p.local().map(|l| l as usize) else {
                continue;
            };
            if !matches!(out[l], Local::Value(d) if d > 1)
                || !p.steps(b).all(|s| matches!(s, Proj::Field(_)))
            {
                continue;
            }
            if home[l] == NONE {
                home[l] = u32_of(i);
            } else if home[l] != u32_of(i) {
                out[l] = Local::Place;
            }
        }
    }
}

/// The local whose own storage place word `w` names, directly or through a
/// chain of reads, when no step on the way is a dereference, which leaves the local for what
/// its reference refers to (`[*$self .infos]`).
fn storage_local(b: &Body, mut w: u32) -> Option<u32> {
    for _ in 0..64 {
        let view = b.view(w);
        if view.steps(b).any(|s| matches!(s, Proj::Deref)) {
            return None;
        }
        match view.root {
            Root::Local(l) => return Some(l),
            Root::Value(r) if b.tags[r as usize] == Tag::Read => w = b.data[r as usize][0],
            _ => return None,
        }
    }
    None
}

/// One level of an instruction's statement chain: the block, the position
/// in it, and the statement there.
pub(crate) type Level = (u32, u32, u32);

/// The statements around instruction `i`, innermost first, as (block,
/// position, statement), to its sub-body's root.
pub(crate) fn statement_chain(topo: &Topology, i: u32, out: &mut Vec<Level>) {
    out.clear();
    let mut x = i;
    loop {
        let blk = topo.blk[x as usize];
        if blk == NONE {
            return;
        }
        out.push((blk, topo.pos[x as usize], x));
        if topo.is_root[blk as usize] || topo.owner[blk as usize] == NONE {
            return;
        }
        x = topo.owner[blk as usize];
    }
}
