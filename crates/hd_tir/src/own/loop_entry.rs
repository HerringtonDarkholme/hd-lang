//! A loop's entry test: the first `If` of its body block with an arm that
//! leaves the loop, which `hd_opt::prove` reads to bound a loop's
//! induction variables.

use crate::ir::{Body, NONE, Tag, Topology};

/// A loop's entry test: the first
/// `If` of the loop's body block with an exiting arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryTest {
    /// The `If`.
    pub test: u32,
    /// The arm that goes on: the iteration block.
    pub iteration: u32,
    /// Whether the loop leaves when the condition holds (the `If`'s first
    /// arm breaks).
    pub leaves_on_true: bool,
    /// How many statements of the body block stand before the `If`.
    pub prefix: usize,
}

/// The entry test of `Loop` `l`, if it has one: its [`loop_test`], with
/// an arm that goes on.
#[must_use]
pub fn entry_test(b: &Body, topo: &Topology, l: u32) -> Option<EntryTest> {
    let (test, prefix, [then, els]) = loop_test_with(b, l, |exit| {
        // The exit suite may do work before the final break. No edge
        // may resume this loop or bypass the suite into its iteration.
        let start = topo.first[exit as usize];
        (start..exit).all(|i| {
            let tag = b.tags[i as usize];
            if !matches!(tag, Tag::Break | Tag::Continue) {
                return true;
            }
            let label = b.data[i as usize][0];
            b.label_inst.get(label as usize).is_some_and(|&target| {
                (target != l || tag == Tag::Break)
                    && (target < topo.first[l as usize]
                        || target >= l
                        || (start..=exit).contains(&target))
            })
        })
    })?;
    let arms = b.record(b.data[test as usize][1]);
    let iteration = arms.get(usize::from(then)).copied().unwrap_or(NONE);
    (then != els && iteration != NONE).then_some(EntryTest {
        test,
        iteration,
        leaves_on_true: then,
        prefix,
    })
}

/// The statements of `Loop` `l`'s body block, without the blocks among
/// them.
pub fn loop_statements(b: &Body, l: u32) -> impl Iterator<Item = u32> + '_ {
    let body = b.data[l as usize][0];
    b.record(b.data[body as usize][0])
        .iter()
        .copied()
        .filter(|&x| b.tags[x as usize] != Tag::Block)
}

/// The test of `Loop` `l`: the first `If` among its statements, how many
/// statements stand before it, and whether each of its arms (then, else)
/// only breaks out of the loop.
#[must_use]
pub fn loop_test(b: &Body, l: u32) -> Option<(u32, usize, [bool; 2])> {
    loop_test_with(b, l, |_| false)
}

fn loop_test_with(
    b: &Body,
    l: u32,
    exit_prefix: impl Fn(u32) -> bool,
) -> Option<(u32, usize, [bool; 2])> {
    if b.tags.get(l as usize) != Some(&Tag::Loop) {
        return None;
    }
    let (prefix, test) = loop_statements(b, l)
        .enumerate()
        .find(|&(_, x)| b.tags[x as usize] == Tag::If)?;
    let arms = b.record(b.data[test as usize][1]);
    let breaks = |k: usize| {
        let Some(&blk) = arms.get(k).filter(|&&a| a != NONE) else {
            return false;
        };
        if b.tags.get(blk as usize) != Some(&Tag::Block) {
            return false;
        }
        let mut items = b
            .record(b.data[blk as usize][0])
            .iter()
            .filter(|&&x| b.tags[x as usize] != Tag::Block);
        let Some(&x) = items.next_back() else {
            return false;
        };
        let label = b.data[x as usize][0];
        b.tags[x as usize] == Tag::Break
            && b.label_inst.get(label as usize) == Some(&l)
            && (items.next().is_none() || exit_prefix(blk))
    };
    Some((test, prefix, [breaks(0), breaks(1)]))
}
