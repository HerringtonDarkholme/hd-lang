//! A sufficient condition for omitting an unread call, propagated
//! bottom-up with the write summary. As in LLVM `InstCombine`, zero
//! annihilates an integer product. A scalar zero can therefore decide
//! a guard even when the other factor is unknown. Keep one sufficient
//! argument, never a set of paths or a clone per argument.
use hd_mono::scalar::integer_bound;
use hd_tir::ir::{Body, PrimOp, Ref, Tag};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Removal {
    Never,
    Always,
    Zero(usize),
}
use Removal::{Always, Never, Zero};

impl Removal {
    pub(super) fn both(self, other: Self) -> Self {
        match (self, other) {
            (Always, x) | (x, Always) => x,
            (Zero(x), Zero(y)) if x == y => self,
            _ => Never,
        }
    }

    // Instantiate a requirement at a call. Only unmodified parameter
    // reads can forward an obligation to a surrounding constructor.
    pub(super) fn at(self, b: &Body, i: usize, params: &[Self]) -> Self {
        let Zero(k) = self else { return self };
        let Some(&arg) = b.call_args(i).get(k) else {
            return Never;
        };
        if literal_zero(b, arg) {
            return Always;
        }
        Ref(arg)
            .as_inst()
            .and_then(|row| b.local_read(row.0 as usize))
            .and_then(|id| params.get(id.idx()).copied())
            .unwrap_or(Never)
    }
}

fn literal_zero(b: &Body, word: u32) -> bool {
    word.checked_sub(Ref::CONST_BIT)
        .and_then(|c| b.consts.get(c as usize))
        .is_some_and(|&(_, bits)| bits == 0)
}

pub(super) fn parameters(b: &Body) -> Vec<Removal> {
    let mut local = vec![Never; b.local_ty.len()];
    for (i, l) in hd_tir::own::params(b).into_iter().enumerate() {
        local[l as usize] = Zero(i);
    }
    local
}

// Fresh describes the memory relation. It does not excuse an explicit
// size check. Prove a return before entering the allocation path. Read
// the scalar prefix in execution order; reject unknown effects, branches
// and trapping arithmetic. Both the prefix and the selected return arm
// are scanned at most once, independent of the number of parameters.
pub(super) fn early_return(b: &Body, t: hd_base::WasmTarget) -> Removal {
    let Some(&root) = b.sub_root.first() else {
        return Never;
    };
    let mut local = parameters(b);
    let mut required = Always;
    let mut zero = vec![Never; b.len()];
    let mut yes = vec![Never; b.len()];
    let at = |w: u32, values: &[Removal]| {
        if literal_zero(b, w) {
            Always
        } else {
            values.get(w as usize).copied().unwrap_or(Never)
        }
    };
    for &word in b.record(b.data[root as usize][0]) {
        crate::work::effect_step();
        let i = word as usize;
        let [a, arg] = b.data[i];
        match b.tags[i] {
            Tag::Block => {}
            Tag::Read => {
                let Some(l) = b.local_read(i) else {
                    return Never;
                };
                zero[i] = local[l.idx()];
            }
            Tag::Store => {
                let Some((l, true)) = b.stored_local(i) else {
                    return Never;
                };
                local[l.idx()] = at(arg, &zero);
            }
            Tag::Prim => match (PrimOp::from_u32(a), b.record(arg)) {
                (Some(PrimOp::Conv), [v])
                    if b.value_ty(*v).is_some_and(|src| {
                        integer_bound(src, true, t) == Some(0)
                            && integer_bound(b.ty[i], true, t) == Some(0)
                            && integer_bound(src, false, t) <= integer_bound(b.ty[i], false, t)
                    }) =>
                {
                    zero[i] = at(*v, &zero);
                }
                (Some(PrimOp::Mul), [x, y]) if integer_bound(b.ty[i], false, t).is_some() => {
                    let l = at(*x, &zero);
                    let r = at(*y, &zero);
                    zero[i] = if l == Always || r == Always {
                        Always
                    } else if l != Never {
                        l
                    } else {
                        r
                    };
                    // The product is nontrapping only under this condition.
                    if zero[i] == Never {
                        return Never;
                    }
                    required = required.both(zero[i]);
                }
                (Some(PrimOp::Eq), [x, y]) => {
                    yes[i] = at(*x, &zero).both(at(*y, &zero));
                }
                _ => return Never,
            },
            Tag::If => {
                let Some(&arm) = b.record(arg).first() else {
                    return Never;
                };
                if b.tags.get(arm as usize) != Some(&Tag::Block) {
                    return Never;
                }
                let Some(&guard) = yes.get(a as usize) else {
                    return Never;
                };
                for &item in b.record(b.data[arm as usize][0]) {
                    crate::work::effect_step();
                    let j = item as usize;
                    match b.tags[j] {
                        Tag::Read if b.local_read(j).is_some() => {}
                        Tag::Return => return required.both(guard),
                        _ => return Never,
                    }
                }
                return Never;
            }
            _ => return Never,
        }
    }
    Never
}
