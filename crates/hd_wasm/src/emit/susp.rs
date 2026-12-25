//! Suspending bodies (`crates/hd_wasm/DESIGN.md` §23.21, job 13): the
//! state machine of §14.2 over a frame in linear memory. A frame is a
//! counted object: the task prefix (`selfhost/src/emit/rt/task.hd`, `F_POLL` to `F_CHILD`), then a
//! scalar region with resident slots for values required on resume. A point
//! records child/state metadata; accesses use the resident slots rather than
//! serializing a row. A resume branches through the structural state numbering
//! of [`plan`]: a block list that holds states is entered by one
//! `br_table` on `pc`, and a branch that holds the resumed state is taken
//! whatever its condition was.

use hd_base::HashMap;
use hd_mono::{Target, TargetKind};
use hd_tir::ir::{Body, NONE, Tag};

use crate::Input;

/// Whether instruction `i` of body `b`, whose call targets are `calls`,
/// may wait: a suspension point other than a bang call of an instance that
/// completes at once ([`ready_callee`]).
pub(super) fn waits(input: &Input<'_>, calls: &HashMap<u32, Target>, b: &Body, i: u32) -> bool {
    hd_opt::whole::is_point(b.tags[i as usize])
        && ready_callee(input, calls, b, i).is_none()
        && !ready_slot(input, calls, b, i)
}

/// The callee of bang call `i` when it completes at once (`Input::ready`,
/// #2419): the call is a plain call of its body, not a suspension point.
pub(super) fn ready_callee<'c>(
    input: &Input<'_>,
    calls: &'c HashMap<u32, Target>,
    b: &Body,
    i: u32,
) -> Option<&'c hd_mono::CallTarget> {
    match (b.tags[i as usize], calls.get(&i)) {
        (Tag::Await, Some(Target::Call(t)))
            if t.kind == TargetKind::Instance && input.ready.contains(&t.key) =>
        {
            Some(t)
        }
        _ => None,
    }
}

/// A dynamic await whose entire closed-world drive slot completes at once.
pub(super) fn ready_slot(
    input: &Input<'_>,
    calls: &HashMap<u32, Target>,
    b: &Body,
    i: u32,
) -> bool {
    b.tags[i as usize] == Tag::Await
        && matches!(calls.get(&i), Some(Target::Dyn))
        && crate::drive::callee(b, b.data[i as usize][0])
            .is_some_and(|(_, method)| input.ready_slots.contains(&method))
}

/// The blocks instruction `i` runs, in the order emission enters them.
fn operand_blocks(b: &Body, i: u32) -> Vec<u32> {
    let [a, bw] = b.data[i as usize];
    let rec = |x: u32| {
        if x == NONE {
            vec![]
        } else {
            b.record(x).to_vec()
        }
    };
    let mut out = match b.tags[i as usize] {
        Tag::If | Tag::Match => rec(bw),
        Tag::Loop => vec![a],
        Tag::Scope | Tag::Guard => [vec![a], rec(bw)].concat(),
        Tag::SwitchTag | Tag::SwitchInt => {
            let record = rec(bw);
            let mut blocks: Vec<_> = record.iter().skip(1).step_by(2).copied().collect();
            blocks.extend(record.last().copied());
            blocks
        }
        Tag::And | Tag::Or | Tag::With => vec![bw],
        // A point's cancel block runs the cleanup suites around it, which
        // may wait (`own::scopes`).
        _ => b.cancel_block(i).into_iter().collect(),
    };
    out.retain(|x| *x != NONE && b.tags.get(*x as usize) == Some(&Tag::Block));
    out
}

/// Each suspension point's state, each block's and instruction's range
/// of states, when it holds one, and those that hold a bang call, one that
/// completes at once too.
pub(super) type Plan = (
    HashMap<u32, u32>,
    HashMap<u32, (u32, u32)>,
    hd_base::HashSet<u32>,
);

/// Numbers the suspension points of the body under `root` that `waits`
/// in structural order, from 1, and records the range of states each block
/// and instruction holds: a subtree's states are contiguous (§14.2).
pub(super) fn plan(b: &Body, root: u32, waits: &dyn Fn(u32) -> bool) -> Plan {
    fn join(r: Option<(u32, u32)>, x: Option<(u32, u32)>) -> Option<(u32, u32)> {
        match (r, x) {
            (Some(a), Some(c)) => Some((a.0.min(c.0), a.1.max(c.1))),
            (a, c) => a.or(c),
        }
    }
    let mut p = (
        HashMap::default(),
        HashMap::default(),
        hd_base::HashSet::default(),
    );
    let mut next = 0;
    let mut stack = vec![(root, false)];
    while let Some((i, ready)) = stack.pop() {
        let is_block = b.tags[i as usize] == Tag::Block;
        if !ready {
            stack.push((i, true));
            if is_block {
                for &child in b.record(b.data[i as usize][0]).iter().rev() {
                    if b.tags[child as usize] != Tag::Block {
                        stack.push((child, false));
                    }
                }
            } else {
                for child in operand_blocks(b, i).into_iter().rev() {
                    stack.push((child, false));
                }
            }
            continue;
        }
        let mut range = None;
        let mut bang = false;
        if is_block {
            for child in b.record(b.data[i as usize][0]) {
                if b.tags[*child as usize] != Tag::Block {
                    range = join(range, p.1.get(child).copied());
                    bang |= p.2.contains(child);
                }
            }
        } else {
            for child in operand_blocks(b, i) {
                range = join(range, p.1.get(&child).copied());
                bang |= p.2.contains(&child);
            }
            bang |= hd_opt::whole::is_point(b.tags[i as usize]);
            if waits(i) {
                // Each point has a distinct u32 instruction identity.
                next += 1;
                p.0.insert(i, next);
                range = join(range, Some((next, next)));
            }
        }
        if let Some(range) = range {
            p.1.insert(i, range);
        }
        if bang {
            p.2.insert(i);
        }
    }
    p
}
