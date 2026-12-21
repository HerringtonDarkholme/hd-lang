//! A snapshot for one rewrite. Like wasmparser's operator validator,
//! use the open control stack to resolve a depth at the branch. Keep
//! instruction indices so later decisions need no stack replay.
use super::{
    Func, I, Ins,
    chains::{FUNC, NONE, word},
};

pub struct Structure {
    pub end: Vec<usize>,
    pub depth: Vec<usize>,
    /// True for a loop containing another loop.
    pub nested: Vec<bool>,
    /// Parent arm (owner or Else). Else and End stand outside their construct.
    pub arm: Vec<u32>,
    pub opener: Vec<u32>,
    pub inner: Vec<u32>,
    other: Vec<u32>,
    /// Opener name, branch destination, or index into tables.
    pub of: Vec<u32>,
    pub tables: Vec<(Vec<u32>, u32)>,
    pub targeted: Vec<bool>,
    pub valid: bool,
}

impl Structure {
    pub fn of(f: &Func) -> Self {
        Self::scan(&f.body, Some(&f.labels), &mut || {})
    }

    /// Range-only clients need no decoded tables.
    pub fn new(body: &[Ins], visit: &mut impl FnMut()) -> Option<Self> {
        let s = Self::scan(body, None, visit);
        s.valid.then_some(s)
    }

    pub fn scan(body: &[Ins], labels: Option<&[Vec<u32>]>, visit: &mut impl FnMut()) -> Self {
        Self::walk(body, labels, visit, |_, _| {})
    }

    /// For passes with mutable state per label, assign compact frame
    /// numbers during the scan. Frame zero denotes the function.
    pub fn frames(
        f: &Func,
        visit: &mut impl FnMut(),
        mut row: impl FnMut(&Self, usize, &[usize]),
    ) -> Option<Vec<usize>> {
        let mut ids = vec![0; f.body.len()];
        let mut count = 0;
        let s = Self::walk(&f.body, Some(&f.labels), visit, |s, i| {
            let o = s.opener[i] as usize;
            if o == i {
                count += 1;
                ids[i] = count;
            } else if o < i {
                ids[i] = ids[o];
            }
            row(s, i, &ids);
        });
        s.valid.then_some(ids)
    }

    // Cost: O(instructions + referenced table entries), one stack slot
    // per active block. Else changes arms without consuming a label.
    fn walk(
        body: &[Ins],
        labels: Option<&[Vec<u32>]>,
        visit: &mut impl FnMut(),
        mut row: impl FnMut(&Self, usize),
    ) -> Self {
        let n = body.len();
        let mut s = Self {
            end: vec![usize::MAX; n],
            depth: vec![0; n],
            nested: vec![false; n],
            arm: vec![FUNC; n],
            opener: vec![FUNC; n],
            inner: vec![FUNC; n],
            other: vec![FUNC; n],
            of: vec![NONE; n],
            tables: Vec::new(),
            targeted: vec![false; n],
            valid: true,
        };
        let mut stack: Vec<u32> = Vec::new();
        let mut arm = FUNC;
        let mut inner = FUNC;
        for (at, ins) in body.iter().enumerate() {
            visit();
            let k = word(at);
            s.depth[at] = stack.len();
            s.arm[at] = arm;
            s.inner[at] = inner;
            let mut target = |d: u32| {
                let depth = d as usize;
                if depth >= stack.len() {
                    s.valid &= depth == stack.len();
                    return FUNC;
                }
                let open = stack[stack.len() - 1 - depth];
                s.targeted[open as usize] = true;
                open
            };
            match ins {
                Ins::Op(I::Block(_) | I::If(_) | I::Loop(_)) => {
                    if matches!(ins, Ins::Op(I::Loop(_))) {
                        if inner != FUNC {
                            s.nested[inner as usize] = true;
                        }
                        inner = k;
                    }
                    stack.push(k);
                    s.opener[at] = k;
                    s.of[at] = k;
                    arm = k;
                }
                Ins::Op(I::Else | I::End) => {
                    let Some(&o) = stack.last() else {
                        s.valid = false;
                        continue;
                    };
                    let start = o as usize;
                    s.opener[at] = o;
                    s.arm[at] = s.arm[start];
                    if matches!(ins, Ins::Op(I::Else)) {
                        s.valid &= matches!(body[start], Ins::Op(I::If(_))) && arm == o;
                        s.other[start] = k;
                        arm = k;
                    } else {
                        stack.pop();
                        s.end[start] = at;
                        s.end[arm as usize] = at;
                        arm = s.arm[start];
                        inner = s.inner[start];
                    }
                }
                Ins::Op(I::Br(d) | I::BrIf(d)) => s.of[at] = target(*d),
                Ins::Op(I::BrTable(id, d)) => {
                    if let Some(labels) = labels {
                        let list = labels[id.0 as usize]
                            .iter()
                            .map(|&depth| {
                                visit();
                                target(depth)
                            })
                            .collect();
                        visit();
                        s.of[at] = word(s.tables.len());
                        s.tables.push((list, target(*d)));
                    }
                }
                _ => {}
            }
            row(&s, at);
        }
        s.valid &= stack.is_empty();
        s
    }

    pub fn otherwise(&self, at: usize) -> Option<usize> {
        (self.other[at] != FUNC).then_some(self.other[at] as usize)
    }
    pub fn close(&self, arm: usize) -> usize {
        self.otherwise(arm).unwrap_or(self.end[arm])
    }
    pub fn plain_end(&self, at: usize) -> Option<usize> {
        (self.otherwise(at).is_none() && self.end[at] != usize::MAX).then_some(self.end[at])
    }
}
