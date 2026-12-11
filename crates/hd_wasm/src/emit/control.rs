//! Structured conditional emission with explicit continuations. Literal-match
//! decision chains may contain one If per arm; they consume heap work entries,
//! rather than one native `inst/block_into` call frame per arm.

use super::{Ctl, Em, Instruction, NONE, Reason, Tag};
use hd_base::StageResult;

/// Each open target's current absolute position. Entries remember shadowed
/// positions, so popping restores a prior target without searching the stack.
#[derive(Default)]
pub struct Stack {
    entries: Vec<(Ctl, Option<usize>)>,
    targets: hd_base::HashMap<Ctl, usize>,
    plain: Option<usize>,
}

impl Stack {
    #[must_use]
    #[cfg_attr(
        feature = "testing",
        expect(
            clippy::len_without_is_empty,
            reason = "no caller asks whether it is empty"
        )
    )]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn push(&mut self, target: Ctl) {
        crate::work::control(1);
        let at = self.entries.len();
        let prior = if target == Ctl::Plain {
            self.plain.replace(at)
        } else {
            self.targets.insert(target, at)
        };
        self.entries.push((target, prior));
    }

    pub fn pop(&mut self) -> Option<Ctl> {
        crate::work::control(1);
        let (target, prior) = self.entries.pop()?;
        if target == Ctl::Plain {
            self.plain = prior;
        } else if let Some(prior) = prior {
            self.targets.insert(target, prior);
        } else {
            self.targets.remove(&target);
        }
        Some(target)
    }

    #[must_use]
    pub fn position(&self, target: Ctl) -> Option<usize> {
        crate::work::control(1);
        if target == Ctl::Plain {
            self.plain
        } else {
            self.targets.get(&target).copied()
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct InstState {
    pub(super) at: Option<u32>,
    pub(super) origin_at: Option<u32>,
    pub(super) reason: Option<Reason>,
}

pub(super) enum Task {
    Block(u32, Option<u32>),
    EndBlock {
        blk: u32,
        dest: Option<u32>,
        tail: u32,
        labelled: bool,
    },
    Inst(u32),
    If(u32),
    Else,
    /// An arm that a build constant's guard skips.
    Skipped,
    Close,
    EndIfInst(u32, InstState),
}

impl Em<'_, '_, '_> {
    pub(super) fn control(&mut self, first: Task) -> StageResult<()> {
        let mut work = vec![first];
        while let Some(task) = work.pop() {
            crate::work::control(1);
            match task {
                Task::Block(blk, dest) => {
                    // ruled out: block_into and conditional scheduling filter
                    // absent blocks before constructing a Block task.
                    assert_eq!(self.b.tags[blk as usize], Tag::Block);
                    let [list, mut tail] = self.b.data[blk as usize];
                    let labelled = self.topo.label_of[blk as usize] != NONE;
                    if labelled {
                        self.open(Ctl::Brk(blk));
                    }
                    let mut items = self.items(list);
                    if let Some(k) = self.dead_from(&items, tail) {
                        tail = items[k];
                        items.truncate(k + 1);
                    }
                    work.push(Task::EndBlock {
                        blk,
                        dest,
                        tail,
                        labelled,
                    });
                    if self.range(blk).is_some() {
                        self.resume_list(&items)?;
                    } else {
                        self.int_runs(&items);
                        work.extend(items.into_iter().rev().map(Task::Inst));
                    }
                }
                Task::EndBlock {
                    blk,
                    dest,
                    tail,
                    labelled,
                } => {
                    self.end_block(blk, dest, tail, labelled)?;
                }
                Task::Inst(i) => {
                    if self.int_skip.contains(&i) {
                        continue;
                    }
                    if self.b.tags[i as usize] != Tag::If {
                        self.inst(i)?;
                        continue;
                    }
                    let state = self.begin_inst(i)?;
                    // count::read_after only names a Read. An If never consumes
                    // that cached place walk; inst's ordinary fallback discards it.
                    self.walked = None;
                    self.borrow_access(i)?;
                    work.push(Task::EndIfInst(i, state));
                    work.push(Task::If(i));
                }
                Task::If(i) => {
                    let [a, bw] = self.b.data[i as usize];
                    let r = self.rec(bw);
                    self.branch_value(i)?;
                    // A run of tests on one integer, or a chain of them,
                    // branches once (`int_switch`).
                    if let Some(run) = self.int_runs.remove(&i) {
                        self.int_switch(&run, None)?;
                        continue;
                    }
                    if let Some(chain) = self.int_chain(i) {
                        self.int_switch(&chain, Some(i))?;
                        continue;
                    }
                    // Known at link time: only the arm that runs.
                    // As in V8 CommonOperatorReducer::ReduceBranch, a known
                    // condition selects its control edge. Operand effects
                    // are separate instructions and have already executed.
                    if let Some(owned) = self.param_owned(a).or_else(|| self.no_thread_value(a)) {
                        let arm = r.get(usize::from(!owned)).copied();
                        work.extend(arm.filter(|&x| x != NONE).map(|x| Task::Block(x, Some(i))));
                        continue;
                    }
                    // Preserve the existing threaded-build lowering.
                    let skipped = self.guard_value(a).map(usize::from);
                    let arm = |k: usize, blk: u32| {
                        if skipped == Some(k) {
                            Task::Skipped
                        } else {
                            Task::Block(blk, Some(i))
                        }
                    };
                    self.push(a)?;
                    self.resume_branch(i, r[0]);
                    self.open_if();
                    work.push(Task::Close);
                    if let Some(&els) = r.get(1).filter(|e| **e != NONE) {
                        work.push(arm(1, els));
                        work.push(Task::Else);
                    }
                    if r[0] != NONE {
                        work.push(arm(0, r[0]));
                    }
                }
                Task::Else => self.f.op(Instruction::Else),
                Task::Skipped => {}
                Task::Close => self.close(),
                Task::EndIfInst(i, state) => {
                    self.end_inst(i, state, Ok(()))?;
                }
            }
        }
        Ok(())
    }
}
