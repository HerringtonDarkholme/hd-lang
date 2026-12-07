//! Explicit continuations for structured forward dataflow. Like rustc's
//! MIR dataflow engine, scheduling lives on the heap, independently of the
//! native call stack. hd retains lexical scope/suite callbacks instead of
//! flattening them into CFG blocks; transfers and loop joins are unchanged.
use super::{Flow, Forward, Jumps, Suites, charge};
use crate::ir::{Body, NONE, Tag, Topology, halts, u32_of};

struct Block {
    blk: u32,
    st: usize,
    first: usize,
    saved: Jumps,
    next: usize,
    valued: bool,
}
enum Blocks {
    Pair([u32; 2]),
    List(u32),
    Cases(u32),
}
impl Blocks {
    fn next(&self, body: &Body, at: &mut usize) -> Option<u32> {
        loop {
            charge(1);
            let block = match *self {
                Self::Pair(pair) => pair.get(*at).copied(),
                Self::List(word) => body.record(word).get(*at).copied(),
                Self::Cases(word) => {
                    let record = body.record(word);
                    if *at >= record.len().div_ceil(2) {
                        return None;
                    }
                    Some(record[(2 * *at + 1).min(record.len() - 1)])
                }
            }?;
            *at += 1;
            if !matches!(self, Self::Cases(_)) || body.tags.get(block as usize) == Some(&Tag::Block)
            {
                return Some(block);
            }
        }
    }
}
struct Any {
    blocks: Blocks,
    next: usize,
    st: usize,
    from: usize,
    at: usize,
    falls: bool,
    valued: bool,
    case: Option<u32>,
}
struct Repeat {
    x: u32,
    st: usize,
    first: usize,
    head: usize,
    cont: usize,
    end: usize,
    saved: Jumps,
    round: usize,
}
struct Match {
    x: u32,
    st: usize,
    first: usize,
    saved: Jumps,
    arms: usize,
    hit: usize,
    next: usize,
    falls: bool,
}
struct Scope {
    x: u32,
    st: usize,
    from: usize,
    at: usize,
    next: usize,
    falls: bool,
}
enum Task {
    Block(u32, usize, bool),
    Members(Block),
    Inst(u32, usize),
    Leave(u32, usize),
    Stmt(u32, usize, usize),
    /// A `Return` that leaves after its exit chain ran.
    Jump(u32, usize),
    AnyNext(Any),
    AnyJoin(Any),
    Guard(u32, usize),
    LoopNext(Repeat),
    LoopJoin(Repeat),
    MatchStart(Match),
    MatchNext(Match),
    MatchJoin(Match),
    ScopeStart(u32, usize, usize),
    ScopeNext(Scope),
    ScopeJoin(Scope),
}
struct Walk<'a, Analysis> {
    b: &'a Body,
    topo: &'a Topology,
    s: &'a mut Flow,
    a: &'a mut Analysis,
}

pub(super) fn run<Analysis: Forward>(
    b: &Body,
    topo: &Topology,
    s: &mut Flow,
    a: &mut Analysis,
    blk: u32,
    st: usize,
) -> bool {
    let mut walk = Walk { b, topo, s, a };
    let mut tasks = vec![Task::Block(blk, st, false)];
    let mut falls = true;
    // cost: one explicit continuation per structural edge/callback. A loop
    // keeps its existing finite-height bound (64 * words + 2 rounds); no
    // continuation calls another walk, and storage follows lexical depth.
    while let Some(task) = tasks.pop() {
        charge(1);
        match task {
            Task::Block(blk, st, valued) => {
                falls = true;
                if b.tags.get(blk as usize) != Some(&Tag::Block) {
                    continue;
                }
                let first = walk.s.arena.top();
                let saved = walk.s.open(topo, blk, None, NONE);
                tasks.push(Task::Members(Block {
                    blk,
                    st,
                    first,
                    saved,
                    next: 0,
                    valued,
                }));
            }
            Task::Members(mut frame) => {
                let members = b.record(b.data[frame.blk as usize][0]);
                let mut next = None;
                while falls && frame.next < members.len() {
                    let x = members[frame.next];
                    frame.next += 1;
                    if b.tags[x as usize] != Tag::Block && !walk.a.skip(x) {
                        next = Some(x);
                        break;
                    }
                }
                if let Some(x) = next {
                    let st = frame.st;
                    tasks.push(Task::Members(frame));
                    tasks.push(Task::Inst(x, st));
                } else {
                    walk.close(frame.blk, frame.saved, frame.first, frame.st, &mut falls);
                    if falls && frame.valued {
                        walk.a.tail(b, frame.blk, &mut walk.s.arena, frame.st);
                    }
                }
            }
            Task::Inst(x, st) => walk.inst(x, st, &mut tasks, &mut falls),
            Task::Leave(x, st) => {
                if falls {
                    walk.a.leave(b, x, &mut walk.s.arena, st);
                }
            }
            Task::Stmt(x, st, at) => {
                walk.s.arena.free(at);
                falls = walk.jump(x, st);
            }
            Task::Jump(x, st) => falls = falls && walk.jump(x, st),
            Task::AnyNext(mut frame) => {
                if let Some(blk) = frame.blocks.next(b, &mut frame.next) {
                    walk.s.arena.copy(frame.at, frame.from);
                    if let Some(x) = frame.case {
                        walk.a.case(b, x, blk, &mut walk.s.arena, frame.at);
                    }
                    let (at, valued) = (frame.at, frame.valued);
                    tasks.push(Task::AnyJoin(frame));
                    tasks.push(Task::Block(blk, at, valued));
                } else {
                    walk.s.arena.free(frame.from);
                    falls = frame.falls;
                }
            }
            Task::AnyJoin(mut frame) => {
                if falls {
                    walk.s.arena.join(frame.st, &mut frame.falls, frame.at);
                }
                tasks.push(Task::AnyNext(frame));
            }
            Task::Guard(w, st) => {
                if falls {
                    walk.any(Blocks::List(w), st, false, None, &mut tasks);
                }
            }
            Task::LoopNext(frame) => {
                let label = topo.label_of[frame.x as usize] as usize;
                if let Some(jump) = walk.s.jumps.get_mut(label) {
                    jump[0].1 &= Analysis::ALL_ROUNDS;
                    jump[1].1 = false;
                }
                walk.s.arena.copy(frame.end, frame.head);
                let (body, at) = (b.data[frame.x as usize][0], frame.end);
                tasks.push(Task::LoopJoin(frame));
                tasks.push(Task::Block(body, at, false));
            }
            Task::LoopJoin(mut frame) => {
                let mut grew = false;
                if falls {
                    walk.a
                        .back(b, frame.x, frame.x, &mut walk.s.arena, frame.end);
                    grew = walk.s.arena.union(frame.head, frame.end);
                }
                let label = topo.label_of[frame.x as usize] as usize;
                if let Some(&[_, (_, true)]) = walk.s.jumps.get(label) {
                    grew |= walk.s.arena.union(frame.head, frame.cont);
                }
                frame.round += 1;
                if grew && frame.round < walk.s.arena.words * 64 + 2 {
                    tasks.push(Task::LoopNext(frame));
                } else {
                    falls = false;
                    walk.close(frame.x, frame.saved, frame.first, frame.st, &mut falls);
                }
            }
            Task::MatchStart(frame) => {
                walk.s.arms.pop();
                tasks.push(Task::MatchNext(frame));
            }
            Task::MatchNext(mut frame) => {
                let record = b.record(b.data[frame.x as usize][1]);
                let mut next = None;
                while frame.next + 1 < record.len() {
                    let index = frame.next;
                    frame.next += 1;
                    if walk.s.hit[frame.hit + index] {
                        next = Some((index, record[index + 1]));
                        break;
                    }
                }
                if let Some((index, arm)) = next {
                    let at = frame.arms + index * walk.s.arena.words;
                    tasks.push(Task::MatchJoin(frame));
                    tasks.push(Task::Block(arm, at, true));
                } else {
                    walk.s.hit.truncate(frame.hit);
                    falls = frame.falls;
                    walk.close(frame.x, frame.saved, frame.first, frame.st, &mut falls);
                }
            }
            Task::MatchJoin(mut frame) => {
                let at = frame.arms + (frame.next - 1) * walk.s.arena.words;
                if falls {
                    walk.s.arena.join(frame.st, &mut frame.falls, at);
                }
                tasks.push(Task::MatchNext(frame));
            }
            Task::ScopeStart(x, st, from) => {
                let exits = matches!(Analysis::SUITES, Suites::FromExits);
                if exits {
                    walk.s.scopes.pop();
                }
                if falls {
                    walk.s.arena.union(from, st);
                }
                if (falls || exits) && b.data[x as usize][1] != NONE {
                    let at = walk.s.arena.alloc(None);
                    walk.a.suites(true);
                    tasks.push(Task::ScopeNext(Scope {
                        x,
                        st,
                        from,
                        at,
                        next: 0,
                        falls,
                    }));
                } else {
                    walk.s.arena.free(from);
                }
            }
            Task::ScopeNext(mut frame) => {
                let suites = b.record(b.data[frame.x as usize][1]);
                if let Some(&suite) = suites.get(frame.next) {
                    frame.next += 1;
                    walk.s.arena.copy(frame.at, frame.from);
                    let at = frame.at;
                    tasks.push(Task::ScopeJoin(frame));
                    tasks.push(Task::Block(suite, at, false));
                } else {
                    walk.a.suites(false);
                    walk.s.arena.free(frame.from);
                    falls = frame.falls;
                }
            }
            Task::ScopeJoin(frame) => {
                if falls && frame.falls {
                    if matches!(Analysis::SUITES, Suites::FromEnd { union: false }) {
                        walk.s.arena.copy(frame.st, frame.at);
                    } else {
                        walk.s.arena.union(frame.st, frame.at);
                    }
                }
                tasks.push(Task::ScopeNext(frame));
            }
        }
    }
    falls
}
impl<Analysis: Forward> Walk<'_, Analysis> {
    fn close(&mut self, x: u32, old: Jumps, first: usize, st: usize, falls: &mut bool) {
        let label = self.topo.label_of[x as usize] as usize;
        if let Some(&[(at, true), _]) = self.s.jumps.get(label) {
            self.s.arena.join(st, falls, at as usize);
        }
        self.s.restore(self.topo, x, old, first);
    }
    fn any(
        &mut self,
        blocks: Blocks,
        st: usize,
        valued: bool,
        case: Option<u32>,
        tasks: &mut Vec<Task>,
    ) {
        let from = self.s.arena.alloc(Some(st));
        let at = self.s.arena.alloc(None);
        tasks.push(Task::AnyNext(Any {
            blocks,
            next: 0,
            st,
            from,
            at,
            falls: false,
            valued,
            case,
        }));
    }
    fn inst(&mut self, x: u32, st: usize, tasks: &mut Vec<Task>, falls: &mut bool) {
        let b = self.b;
        let [p, w] = b.data[x as usize];
        let tag = b.tags[x as usize];
        if !matches!(
            tag,
            Tag::If
                | Tag::And
                | Tag::Or
                | Tag::With
                | Tag::RefDyn
                | Tag::Loop
                | Tag::Match
                | Tag::SwitchTag
                | Tag::SwitchInt
                | Tag::Scope
                | Tag::Guard
        ) {
            self.a.stmt(b, x, &mut self.s.arena, st);
            if tag.is_await()
                && let Some(blk) = b.cancel_block(x)
            {
                let at = self.s.arena.alloc(Some(st));
                self.a.cancel(b, x, &mut self.s.arena, at);
                tasks.push(Task::Stmt(x, st, at));
                tasks.push(Task::Block(blk, at, false));
            } else if tag == Tag::Return && b.exits.binary_search_by_key(&x, |r| r.0).is_ok() {
                // Its exit chain's nodes run, in order, before it leaves
                // (`Body::exit_tree`).
                tasks.push(Task::Jump(x, st));
                let from = tasks.len();
                tasks.extend(b.exit_chain(x).map(|blk| Task::Block(blk, st, false)));
                tasks[from..].reverse();
            } else {
                *falls = self.jump(x, st);
            }
            return;
        }
        self.a.enter(b, x, &mut self.s.arena, st);
        if tag != Tag::Guard {
            tasks.push(Task::Leave(x, st));
        }
        match tag {
            Tag::If => {
                let record = b.record(w);
                self.any(
                    Blocks::Pair([0, 1].map(|index| record.get(index).copied().unwrap_or(NONE))),
                    st,
                    true,
                    Some(x),
                    tasks,
                );
            }
            Tag::And | Tag::Or => self.any(Blocks::Pair([NONE, w]), st, true, None, tasks),
            Tag::With | Tag::RefDyn => {
                tasks.push(Task::Block(if tag == Tag::With { w } else { p }, st, true));
            }
            Tag::Loop => {
                let first = self.s.arena.top();
                let head = self.s.arena.alloc(Some(st));
                let cont = self.s.arena.alloc(None);
                let end = self.s.arena.alloc(None);
                let saved = self.s.open(self.topo, x, None, u32_of(cont));
                tasks.push(Task::LoopNext(Repeat {
                    x,
                    st,
                    first,
                    head,
                    cont,
                    end,
                    saved,
                    round: 0,
                }));
            }
            Tag::Match => {
                let record = b.record(w);
                let Some((&decision, arms)) = record.split_first() else {
                    *falls = true;
                    return;
                };
                let first = self.s.arena.top();
                let saved = self.s.open(self.topo, x, None, NONE);
                let arms_at = self.s.arena.top();
                for _ in arms {
                    self.s.arena.alloc(None);
                }
                let hit = self.s.hit.len();
                self.s.hit.resize(hit + arms.len(), false);
                self.s.arms.push((u32_of(arms_at), u32_of(arms.len())));
                tasks.push(Task::MatchStart(Match {
                    x,
                    st,
                    first,
                    saved,
                    arms: arms_at,
                    hit,
                    next: 0,
                    falls: false,
                }));
                tasks.push(Task::Block(decision, st, false));
            }
            Tag::SwitchTag | Tag::SwitchInt => {
                self.any(Blocks::Cases(w), st, true, Some(x), tasks);
            }
            Tag::Scope => {
                let from = self.s.arena.alloc(None);
                if matches!(Analysis::SUITES, Suites::FromExits) {
                    self.s.scopes.push(u32_of(from));
                }
                tasks.push(Task::ScopeStart(x, st, from));
                tasks.push(Task::Block(p, st, true));
            }
            Tag::Guard => {
                tasks.push(Task::Guard(w, st));
                tasks.push(Task::Block(p, st, true));
            }
            // ruled out: the control-tag classification above is exhaustive.
            _ => {
                *falls = self.jump(x, st);
            }
        }
    }
    fn jump(&mut self, x: u32, st: usize) -> bool {
        let b = self.b;
        let s = &mut *self.s;
        let p = b.data[x as usize][0] as usize;
        let tag = b.tags[x as usize];
        match tag {
            Tag::ToArm => {
                if let Some(&(first, count)) = s.arms.last()
                    && p < count as usize
                {
                    let hit = s.hit.len() - count as usize + p;
                    s.arena
                        .join(first as usize + p * s.arena.words, &mut s.hit[hit], st);
                }
            }
            Tag::Break | Tag::Continue | Tag::Return => {
                let from = s.depth.get(p).filter(|_| tag != Tag::Return);
                for &at in s.scopes.iter().skip(from.copied().unwrap_or(0) as usize) {
                    s.arena.union(at as usize, st);
                }
                if tag == Tag::Return {
                    self.a.exit(b, x, &mut s.arena, st);
                    return false;
                }
                if tag == Tag::Continue {
                    let lp = b.label_inst.get(p).copied().unwrap_or(NONE);
                    self.a.back(b, x, lp, &mut s.arena, st);
                }
                let which = usize::from(tag == Tag::Continue);
                if let Some(jump) = s.jumps.get_mut(p)
                    && jump[which].0 != NONE
                {
                    s.arena.join(jump[which].0 as usize, &mut jump[which].1, st);
                }
            }
            _ => return !halts(b, x),
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BodyKind, TirBuilder};
    use hd_base::{DefId, NodeIdx};
    use hd_types::Ty;

    #[derive(Default)]
    struct Visits {
        enter: usize,
        leave: usize,
        tail: usize,
    }
    impl Forward for Visits {
        const SUITES: Suites = Suites::FromEnd { union: true };
        fn stmt(&mut self, _: &Body, _: u32, _: &mut super::super::BitArena, _: usize) {}
        fn enter(&mut self, _: &Body, _: u32, _: &mut super::super::BitArena, _: usize) {
            self.enter += 1;
        }
        fn leave(&mut self, _: &Body, _: u32, _: &mut super::super::BitArena, _: usize) {
            self.leave += 1;
        }
        fn tail(&mut self, _: &Body, _: u32, _: &mut super::super::BitArena, _: usize) {
            self.tail += 1;
        }
    }
    fn branches(width: usize, depth: usize) -> Result<Body, String> {
        let mut build = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let condition = build.const_value(Ty::BOOL, 1);
        let root = build.open_block();
        for _ in 0..width {
            let mut blocks = Vec::new();
            for _ in 0..depth {
                blocks.push(build.open_block());
            }
            while let Some(block) = blocks.pop() {
                let yes = build.close_block(block, None, Ty::VOID, NodeIdx::NONE);
                let no = build.open_block();
                let no = build.close_block(no, None, Ty::VOID, NodeIdx::NONE);
                let arms = build.refs_record(&[yes, no]);
                build.emit(Tag::If, condition.0, arms, Ty::VOID, NodeIdx::NONE);
            }
        }
        let root = build.close_block(root, None, Ty::VOID, NodeIdx::NONE);
        build
            .finish(root, &[])
            .map_err(|errors| format!("builder error: {:?}", errors.first()))
    }
    #[test]
    fn continuations_count_linear_work_at_width_and_depth() -> Result<(), String> {
        for depth in [1, 20] {
            let mut costs = Vec::new();
            for width in [100, 1000] {
                let body = branches(width, depth)?;
                let topo = Topology::new(&body);
                let mut state = Flow::default();
                state.arena.words = 1;
                let at = state.arena.alloc(None);
                state.arena.set(at, 0, true);
                let mut visits = Visits::default();
                let (falls, work) = super::super::work::measure(|| {
                    super::super::forward(
                        &body,
                        &topo,
                        &mut state,
                        &mut visits,
                        body.sub_root[0],
                        at,
                    )
                });
                assert!(falls && state.arena.get(at, 0));
                assert_eq!(
                    (visits.enter, visits.leave, visits.tail),
                    (width * depth, width * depth, 2 * width * depth)
                );
                assert_eq!(state.arena.top(), 1, "every branch state was freed");
                costs.push(work);
            }
            assert!(
                costs[0] > 0 && costs[1] <= 10 * costs[0],
                "depth {depth}: {costs:?}"
            );
        }
        Ok(())
    }
    #[test]
    fn a_hundred_thousand_nested_branches_use_heap_continuations() -> Result<(), String> {
        std::thread::Builder::new()
            .stack_size(256 << 10)
            // cost: one stress-test worker, with one generated tree walk.
            .spawn(|| {
                let body = branches(1, 100_000)?;
                let topo = Topology::new(&body);
                let mut state = Flow::default();
                let at = state.arena.alloc(None);
                let mut visits = Visits::default();
                assert!(super::super::forward(
                    &body,
                    &topo,
                    &mut state,
                    &mut visits,
                    body.sub_root[0],
                    at
                ));
                assert_eq!((visits.enter, visits.leave), (100_000, 100_000));
                Ok(())
            })
            .map_err(|error| error.to_string())?
            .join()
            .map_err(|_| "forward walk overflowed".to_owned())?
    }
}
