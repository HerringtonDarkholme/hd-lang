//! `value_flow` (`crates/hd_opt/DESIGN.md` (optimization pipelines) §2.1): the body-unit analysis behind
//! the known-value decisions. It reads only the body's own TIR, so it runs
//! once per body, never per instance.

use hd_tir::ir::{Body, LocalStores, Tag};

/// What `devirt_known` and `closure_spec` read of a body's data flow
/// (options A1 and A2 of `crates/hd_opt/DESIGN.md` (known closure calls)).
#[derive(Default)]
pub struct ValueFlow {
    /// Per local: the `Store`s that write it or a field of it.
    sets: LocalStores,
    /// Each instruction's sub-body (`Body::inst_subs`).
    subs: Vec<u32>,
    /// The item's own parameter locals, in parameter order: those of sub 0,
    /// as `hd_wasm`'s `signature` lists them.
    params: Vec<u32>,
    /// Per sub-body, the sub holding its defining closure (0 for sub 0).
    parent: Vec<u32>,
    /// Each call of an item parameter (`ValueFlow::param`): the parameter's
    /// index and the sub-body the call is in.
    param_calls: Vec<(u32, u32)>,
}

impl ValueFlow {
    #[must_use]
    pub fn new(body: &Body) -> Self {
        use hd_tir::ir::local_flags::PARAM;
        let sets = LocalStores::new(body);
        let mut in_sub = vec![false; body.local_flags.len()];
        for sub in 1..body.sub_params.len() {
            for &l in body.sub_param_locals(sub) {
                if let Some(x) = in_sub.get_mut(l as usize) {
                    *x = true;
                }
            }
        }
        // cost: one existing local scan; retain the body's u32 ordinal
        // before filtering sub-body parameters out of the item signature.
        let params = (0u32..)
            .zip(&body.local_flags)
            .filter_map(|(l, &flags)| (flags & PARAM != 0 && !in_sub[l as usize]).then_some(l))
            .collect();
        let subs = body.inst_subs();
        // A sub's parent is the sub holding its defining closure, opened
        // before it, so it has the smaller number.
        let n = body.sub_root.len();
        let mut parent = vec![0u32; n];
        for (i, &s) in subs.iter().enumerate() {
            if body.tags[i] == Tag::Closure {
                let k = body.data[i][0] as usize;
                if k < n && s < body.data[i][0] {
                    parent[k] = s;
                }
            }
        }
        let mut flow = Self {
            sets,
            subs,
            params,
            parent,
            param_calls: Vec::new(),
        };
        for i in 0..body.len() {
            if body.tags[i] == Tag::CallValue
                && let Some(p) = flow.param(body, body.data[i][0])
            {
                flow.param_calls.push((p, flow.subs[i]));
            }
        }
        flow
    }

    /// How many parameters the item has.
    #[must_use]
    pub fn param_count(&self) -> usize {
        self.params.len()
    }

    /// Whether item parameter `p` is called in sub-body `k` or in a sub
    /// nested in it: the calls an instance of `k` specialized on `p` makes
    /// direct, itself or through the sub-bodies it creates (`crates/hd_opt/DESIGN.md` (known closure calls) §3.1).
    #[must_use]
    pub fn called_under(&self, p: u32, k: u32) -> bool {
        self.param_calls.iter().any(|&(q, s)| {
            if q != p {
                return false;
            }
            let mut c = s as usize;
            loop {
                if c == k as usize {
                    return true;
                }
                let up = self.parent[c] as usize;
                if c == 0 || up >= c {
                    return false;
                }
                c = up;
            }
        })
    }

    /// The `Closure` or `ItemRef` instruction whose value the operand
    /// `word` of instruction `at` is, made in `at`'s sub-body: the operand
    /// itself, or a local whose only write is one `Store` of it, not a
    /// parameter and never written through `mut` or from a closure. It has
    /// the operand's type. A closure made in an enclosing sub-body does not
    /// count: its key there may be under other type arguments than this
    /// instance's.
    #[must_use]
    pub fn made(&self, body: &Body, word: u32, at: usize) -> Option<u32> {
        use hd_tir::ir::local_flags::{CAPTURED_ASSIGNED, MUTATED, PARAM};
        let inst = |word: u32| hd_tir::ir::Ref(word).as_inst().map(|x| x.0);
        let operand = inst(word)?;
        let mut made = operand;
        if let Some(l) = body.local_read(made as usize) {
            let l = l.idx();
            let flags = body.local_flags.get(l).copied().unwrap_or(PARAM);
            let value = self.sets.unique(l)?;
            if flags & (PARAM | MUTATED | CAPTURED_ASSIGNED) != 0 {
                return None;
            }
            made = inst(value)?;
        }
        (matches!(body.tags[made as usize], Tag::Closure | Tag::ItemRef)
            && self.subs[made as usize] == self.subs[at]
            && body.ty[made as usize] == body.ty[operand as usize])
            .then_some(made)
    }

    /// The index of the item parameter that operand `word` reads, when it
    /// is a read of a parameter nothing writes (`Read [$n]`): in sub-body 0, or in a
    /// sub-body that captures it.
    #[must_use]
    pub fn param(&self, body: &Body, word: u32) -> Option<u32> {
        use hd_tir::ir::local_flags::{ASSIGNED, CAPTURED_ASSIGNED, MUTATED};
        let g = hd_tir::ir::Ref(word).as_inst()?.0 as usize;
        let l = body.local_read(g)?.raw();
        // cost: the same parameter lookup, carrying its u32 position.
        let p = (0u32..)
            .zip(&self.params)
            .find_map(|(p, &x)| (x == l).then_some(p))?;
        let flags = body.local_flags[l as usize];
        let written = !self.sets[l as usize].is_empty();
        (flags & (ASSIGNED | MUTATED | CAPTURED_ASSIGNED) == 0 && !written).then_some(p)
    }
}
