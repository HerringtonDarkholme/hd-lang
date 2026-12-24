//! Equality chains on one integer (#2912): a `match` on literals, an `if`
//! / `else if` chain, and a run of `if x == C: return`, each a test of one
//! integer, byte or char against a constant, branch once on the value.
//!
//! Formation reads the checked shapes. A test is an `If` whose condition
//! is `x == K` for a constant `K` and an integer `x`. Two tests are on one
//! value when their `x` is the same instruction, or reads the same place
//! with nothing between (only the tests' own reads and compares run). A
//! chain links a test to the one its `else` block holds alone; a run links
//! a statement test whose `then` leaves (`return`, `break`, a panic) to
//! the next statement of its block. Each later test's read and compare
//! are skipped, since the branch reads the value once. A last test whose
//! two results are plain values is a `select` by then, not an `If`: the
//! chain ends before it, and the default runs it.
//!
//! Lowering is LLVM's jump table for a switch (`SwitchLoweringUtils`'s
//! `findJumpTables`, `TargetLoweringBase::isSuitableForJumpTable`): one
//! `br_table` on the value less the least case when the chain has at
//! least [`TABLE_MIN`] cases that fill at least [`DENSITY`]
//! percent of the span. Every other chain keeps its compares. hd differs
//! from LLVM in two places, both measured on Cranelift and V8. LLVM's
//! wasm target makes a table of any switch of two or more cases and
//! leaves the rest to the engine; Cranelift's table (a clamp, a load and
//! an indirect jump) costs more than a chain of predicted compares until
//! 33 to 40 cases. And a sparse chain is no balanced search, as LLVM's
//! `splitWorkItem` and `cranelift_frontend::Switch` build: each level of
//! the search is a branch an unpredictable value mispredicts half the
//! time, where the chain mispredicts once, so the search was slower on
//! random input at every width measured (16 to 128 cases).
//!
//! A table holds at most [`MAX_TABLE`] entries, V8's limit. A wider span
//! is cut into windows of that many entries, each trimmed to its cases
//! and tried in turn: a value outside one window falls through to the
//! next. LLVM's `findJumpTables` partitions such a range by a quadratic
//! search for the fewest suitable tables; hd's chain already passes the
//! density test as a whole, so the windows only bound each table's size,
//! and one pass over the cases places them. Every `br_table` the emitter
//! writes on a value goes through these windows ([`Em::br_tables`],
//! #3036): the enum-tag switches (`switch_to_arms`, `cell_switch`) and
//! a `SwitchInt` on 0, 1, ...; each only says how to push its value's
//! index. Two other tables stay under the limit by other bounds: a
//! suspending body's resume table by the function size (`resume_list`),
//! and the runtime's test dispatch by its 256 arms (`rt::DISPATCH_ARMS`).
//!
//! Cost: one walk per chain head and one scan per block's statements,
//! each test visited once (`int_walked`); the table is O(n + span) in a
//! chain's n cases, and the density bounds the span by 100 n / density.
//! The windows are one more pass over the cases.

use crate::op::Op as I;
use hd_base::{HashSet, StageResult};
use hd_tir::ir::{NONE, Place, PrimOp, ReadMode, Ref, Tag};
use hd_types::{Prim, TyData};

use super::{Ctl, Em};
use crate::module::Val;

/// The fewest cases a chain branches once on (the profitability rule).
/// Measured on chains of 4 to 128 dense cases, on random, cyclic and
/// skewed (7 in 8 the first case) input, against the compares. On
/// wasmtime the table is slower through 32 cases (+1.5% at 32 on random
/// input, +21% at 16 on a cycle) and faster from 40 (-2% random, -26%
/// cyclic, -4% skewed) to 128 (-40% random, -72% cyclic). V8 crosses at
/// about 32; at 40 it is -3% random, -16% cyclic and +3% skewed.
const TABLE_MIN: usize = 40;

/// The least share, in percent, of a table's entries that are cases.
/// A compare costs about eight bytes of Wasm and of machine code per
/// case, an entry one byte of Wasm and four of Cranelift's table, so a
/// table of at least 40% cases is no larger than the chain on either
/// side: LLVM's optimize-for-size density. Speed does not depend on it:
/// 64 cases at 14% ran as fast as 64 dense ones.
const DENSITY: usize = 40;

/// The most entries one `br_table` holds: V8's
/// `kV8MaxWasmFunctionBrTableSize` (`src/wasm/wasm-limits.h`), 65,520.
/// V8 rejects a module with a longer table; wasmtime's validator
/// (`wasmparser::limits::MAX_WASM_BR_TABLE_SIZE`) allows 7,654,321.
const MAX_TABLE: usize = 65_520;

/// A test identifies its subject, optional place, comparison and key.
/// Integer tests use the literal bits. String tests group by byte length.
struct Test<K = u64> {
    place: Option<Place>,
    x: u32,
    cmp: u32,
    bits: K,
}

/// A chain or run to branch on once.
pub(super) struct Chain {
    /// The value the branch reads: the first test's, already computed.
    x: u32,
    /// Whether the value is a 64-bit Wasm word.
    wide: bool,
    /// The least case's constant, as the value's Wasm word holds it.
    lo_bits: u64,
    /// The entries from the least case to the greatest.
    span: usize,
    /// Each case, the first of a repeated constant only.
    cases: Vec<Case>,
    /// The block every other value runs, `NONE` for none: a run's other
    /// values go on to the statement after it.
    default: u32,
}

/// One case of a [`Chain`]: its entry past the least case, its block,
/// and the test it came from.
struct Case {
    at: usize,
    block: u32,
    test: u32,
}

/// Constant `bits` as an ordered number of a type whose Wasm word is
/// `wide` and whose values are `signed`.
fn ordered(wide: bool, signed: bool, bits: u64) -> i128 {
    match (wide, signed) {
        (true, true) => i128::from(bits.cast_signed()),
        (true, false) => i128::from(bits),
        (false, true) => i128::from(super::low_u32(bits).cast_signed()),
        (false, false) => i128::from(super::low_u32(bits)),
    }
}

impl Em<'_, '_, '_> {
    /// `If` `i` as a test ([`Test`]), when its condition is `x == K` of an
    /// integer `x` held in one Wasm value and a constant `K`.
    fn int_test(&self, i: u32) -> Option<Test> {
        if self.b.tags[i as usize] != Tag::If {
            return None;
        }
        let cmp = self.b.data[i as usize][0];
        Ref(cmp).as_inst()?;
        if self.b.tags[cmp as usize] != Tag::Prim
            || PrimOp::from_u32(self.b.data[cmp as usize][0]) != Some(PrimOp::Eq)
        {
            return None;
        }
        let ops = self.b.record(self.b.data[cmp as usize][1]);
        let (x, k) = match *ops {
            [x, k] if Ref(k).as_inst().is_none() && Ref(x).as_inst().is_some() => (x, k),
            [k, x] if Ref(k).as_inst().is_none() && Ref(x).as_inst().is_some() => (x, k),
            _ => return None,
        };
        let t = hd_mono::layout::strip_newtype(self.pool(), self.env(), self.ty_of(x));
        let TyData::Prim(p) = self.pool().get(t) else {
            return None;
        };
        if matches!(p, Prim::Bool | Prim::String | Prim::F32 | Prim::F64) {
            return None;
        }
        let bits = self.b.consts[(k & !Ref::CONST_BIT) as usize].1;
        let bits = match self.vals(t).ok()?.as_slice() {
            [Val::I32] => u64::from(super::low_u32(bits)),
            [Val::I64] => bits,
            _ => return None,
        };
        let place = (self.b.tags[x as usize] == Tag::Read
            && ReadMode::from_u32(self.b.data[x as usize][1]) != Some(ReadMode::Move))
        .then(|| self.b.decode_place(self.b.data[x as usize][0]))
        .flatten();
        Some(Test {
            place,
            x,
            cmp,
            bits,
        })
    }

    /// Test `t`'s own instructions, when it tests `head`'s value: its
    /// compare, after its read of the place `head` reads unless it
    /// compares `head`'s value itself. Each is used only by the next, so
    /// skipping them drops no other use.
    fn own_test<K>(&self, head: &Test<K>, t: &Test<K>) -> Option<Vec<u32>> {
        let uses = &self.uses.value_uses;
        if uses[t.cmp as usize] != 1 {
            return None;
        }
        if t.x == head.x {
            return Some(vec![t.cmp]);
        }
        match (&head.place, &t.place) {
            (Some(a), Some(b)) if a == b && uses[t.x as usize] == 1 => Some(vec![t.x, t.cmp]),
            _ => None,
        }
    }

    /// Whether block `b` may be skipped or entered as a target: no label
    /// and no suspension point inside.
    fn plain_block(&self, b: u32) -> bool {
        b != NONE
            && self.b.tags[b as usize] == Tag::Block
            && self.topo.label_of[b as usize] == NONE
            && self.range(b).is_none()
    }

    /// The chain from `If` `i` ([`Chain`]): each `else` that holds only
    /// the next test on the value, its read and compare, and that test.
    /// `None` when `i` is no test, was walked as a later link, or the
    /// profitability rule keeps the chain's compares ([`Em::chain_of`]).
    pub(super) fn int_chain(&mut self, i: u32) -> Option<Chain> {
        if self.range(i).is_some() || !self.int_walked.insert(i) {
            return None;
        }
        let head = self.int_test(i)?;
        let ty = self.ty(i);
        let mut cases = Vec::new();
        let mut cur = i;
        let mut seen = HashSet::default();
        loop {
            crate::work::switches(1);
            let r = self.rec(self.b.data[cur as usize][1]);
            let then = r[0];
            let other = r.get(1).copied().unwrap_or(NONE);
            let bits = if cur == i {
                head.bits
            } else {
                self.int_test(cur)?.bits
            };
            if seen.insert(bits) {
                cases.push((bits, then, cur));
            }
            let Some(next) = self.chain_link(&head, other, ty) else {
                return self.chain_of(&head, cases, other);
            };
            self.int_walked.insert(next);
            cur = next;
        }
    }

    /// The next test of a chain on `head`'s value: the one test `else`
    /// block `e` holds, with only its read and compare, of type `ty`.
    fn chain_link(&self, head: &Test, e: u32, ty: hd_types::Ty) -> Option<u32> {
        if !self.plain_block(e) || self.ty(e) != ty {
            return None;
        }
        let [list, tail] = self.b.data[e as usize];
        let all = self.b.record(list);
        let items: Vec<u32> = all
            .iter()
            .copied()
            .filter(|&k| self.b.tags[k as usize] != Tag::Block)
            .collect();
        let &j = items.last()?;
        if !(tail == NONE || tail == j) || self.placed.contains_key(&j) || self.range(j).is_some() {
            return None;
        }
        let t = self.int_test(j)?;
        let own = self.own_test(head, &t)?;
        (items[..items.len() - 1] == *own && (tail == NONE || self.ty(j) == ty)).then_some(j)
    }

    // An exact string comparison and a literal slot. Keep all ownership
    // instructions and comparisons in place. Only their scalar loads
    // are shared. A moved place cannot start a second read.
    fn text_test(&self, i: u32) -> Option<Test<usize>> {
        if self.b.tags[i as usize] != Tag::If || self.range(i).is_some() {
            return None;
        }
        let cmp = self.b.data[i as usize][0];
        Ref(cmp).as_inst()?;
        let [op, args] = self.b.data[cmp as usize];
        if self.b.tags[cmp as usize] != Tag::Intrinsic
            || op != hd_tir::ir::IntrinsicOp::StrEq as u32
            || self.uses.value_uses[cmp as usize] != 1
        {
            return None;
        }
        let (x, k) = match *self.b.record(args) {
            [x, k] if Ref(k).as_inst().is_none() && Ref(x).as_inst().is_some() => (x, k),
            [k, x] if Ref(k).as_inst().is_none() && Ref(x).as_inst().is_some() => (x, k),
            _ => return None,
        };
        let &(hd_types::Ty::STRING, slot) = self.b.consts.get((k & !Ref::CONST_BIT) as usize)?
        else {
            return None;
        };
        let size = self.b.strings.get(usize::try_from(slot).ok()?)?.len();
        if size == 0 || size > super::text::INLINE_STRING_BYTES {
            return None;
        }
        let place = (self.b.tags[x as usize] == Tag::Read
            && ReadMode::from_u32(self.b.data[x as usize][1]) != Some(ReadMode::Move))
        .then(|| self.b.decode_place(self.b.data[x as usize][0]))
        .flatten();
        Some(Test {
            place,
            x,
            cmp,
            bits: size,
        })
    }

    // Like LLVM EarlyCSE, share loads only along a dominating path
    // without intervening writes. A miss either enters an else block
    // or follows a diverging then. Nothing except the next test's own
    // read and comparison may run. No loads move ahead of a length test.
    // cost: mark each reached If once. Successors cost at most three
    // executable rows, plus one scan of each nested else block.
    fn text_chain(&mut self, items: &[u32], pos: usize, mut head: Test<usize>) {
        if pos < 2 || items[pos - 2] != head.x {
            head.place = None;
        }
        let mut first = [NONE; super::text::INLINE_STRING_BYTES + 1];
        first[head.bits] = head.cmp;
        let mut cur = items[pos];
        let mut rest = &items[pos + 1..];
        loop {
            crate::work::switches(1);
            let arms = self.b.record(self.b.data[cur as usize][1]);
            let nested;
            let next = if let Some(&other) = arms.get(1).filter(|&&b| b != NONE) {
                if !self.plain_block(other) {
                    break;
                }
                nested = self.items(self.b.data[other as usize][0]);
                rest = &[];
                &nested[..]
            } else if self.plain_block(arms[0]) && self.diverges(arms[0]) {
                rest
            } else {
                break;
            };
            let Some(&j) = next
                .iter()
                .take(3)
                .find(|&&k| self.b.tags[k as usize] == Tag::If)
            else {
                break;
            };
            let Some(t) = self.text_test(j) else { break };
            let Some(own) = self.own_test(&head, &t) else {
                break;
            };
            if next.get(..own.len()) != Some(&own[..])
                || next.get(own.len()) != Some(&j)
                || !self.int_walked.insert(j)
            {
                break;
            }
            if !rest.is_empty() {
                rest = &rest[own.len() + 1..];
            }
            let src = &mut first[t.bits];
            if *src == NONE {
                *src = t.cmp;
            } else {
                self.text_groups.insert(*src, *src);
                self.text_groups.insert(t.cmp, *src);
            }
            cur = j;
        }
    }

    /// The statement runs in block items `items` ([`Chain`]): from a test
    /// whose `then` leaves and that has no `else`, each next test of the
    /// value that follows with only its read and compare. Each run the
    /// profitability rule takes ([`Em::chain_of`]) is kept for its first
    /// test, and the later tests and their instructions go in `int_skip`.
    /// One scan of the items.
    pub(super) fn int_runs(&mut self, items: &[u32]) {
        let leaves = |em: &Self, i: u32| -> Option<Test> {
            let r = em.rec(em.b.data[i as usize][1]);
            let then = r[0];
            if r.get(1).is_some_and(|&e| e != NONE)
                || !em.plain_block(then)
                || !em.diverges(then)
                || em.range(i).is_some()
            {
                return None;
            }
            em.int_test(i)
        };
        let mut p = 0;
        while p < items.len() {
            crate::work::switches(1);
            let i = items[p];
            p += 1;
            if self.b.tags[i as usize] != Tag::If {
                continue;
            }
            if let Some(head) = self.text_test(i) {
                if self.int_walked.insert(i) && p >= 2 && items[p - 2] == head.cmp {
                    self.text_chain(items, p - 1, head);
                }
                continue;
            }
            let Some(head) = leaves(self, i) else {
                continue;
            };
            let mut cases = vec![(head.bits, self.rec(self.b.data[i as usize][1])[0], i)];
            let mut seen: HashSet<u64> = HashSet::default();
            seen.insert(head.bits);
            let mut skip = Vec::new();
            // Each next test: its read when it reads anew, its compare,
            // and the test.
            while let Some(j) = items[p..]
                .iter()
                .take(3)
                .copied()
                .find(|&k| self.b.tags[k as usize] == Tag::If)
            {
                let Some(t) = leaves(self, j) else {
                    break;
                };
                let Some(own) = self.own_test(&head, &t) else {
                    break;
                };
                if items[p..].get(..own.len()) != Some(&own[..])
                    || items.get(p + own.len()) != Some(&j)
                {
                    break;
                }
                crate::work::switches(1);
                skip.extend_from_slice(&items[p..=p + own.len()]);
                if seen.insert(t.bits) {
                    cases.push((t.bits, self.rec(self.b.data[j as usize][1])[0], j));
                }
                p += own.len() + 1;
            }
            if let Some(chain) = self.chain_of(&head, cases, NONE) {
                self.int_skip.extend(skip);
                self.int_runs.insert(i, chain);
            }
        }
    }

    /// The chain of `cases` on `head`'s value with default block `default`,
    /// when it branches once: at least [`TABLE_MIN`] cases, filling at
    /// least [`DENSITY`] percent of their span, as LLVM's
    /// `isSuitableForJumpTable` asks.
    fn chain_of(&self, head: &Test, cases: Vec<(u64, u32, u32)>, default: u32) -> Option<Chain> {
        if cases.len() < TABLE_MIN {
            return None;
        }
        let t = hd_mono::layout::strip_newtype(self.pool(), self.env(), self.ty_of(head.x));
        let (_, signed, _) = self.num(t);
        let wide = matches!(self.vals(t).ok()?.as_slice(), [Val::I64]);
        let (lo, lo_bits, hi) = cases.iter().fold(
            (i128::MAX, 0, i128::MIN),
            |(lo, lo_bits, hi), &(bits, _, _)| {
                let v = ordered(wide, signed, bits);
                if v < lo {
                    (v, bits, hi.max(v))
                } else {
                    (lo, lo_bits, hi.max(v))
                }
            },
        );
        // NumCases * 100 >= Range * DENSITY, as a bound on the range; a
        // range too wide for a `usize` is past it too.
        let most = cases.len().saturating_mul(100) / DENSITY;
        let range = usize::try_from(hi - lo)
            .ok()
            .filter(|&range| range < most)?;
        // Each case is at most `range` past the least, which fit.
        let cases = cases
            .into_iter()
            .map(|(bits, block, test)| {
                let at = usize::try_from(ordered(wide, signed, bits) - lo).ok()?;
                Some(Case { at, block, test })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Chain {
            x: head.x,
            wide,
            lo_bits,
            span: range + 1,
            cases,
            default,
        })
    }

    /// Branches once on chain `c`, whose value each target gives when
    /// `dest` names it: one jump table, then the targets' blocks. A target
    /// that only goes to an arm of the match being decided is that arm;
    /// the default with no block is the end.
    pub(super) fn int_switch(&mut self, c: &Chain, dest: Option<u32>) -> StageResult<()> {
        let m = self.deciding.last().copied();
        // Each target: its block and whether it is an arm. The default's
        // block, when it has one, is the last.
        let mut targets: Vec<u32> = c.cases.iter().map(|case| case.block).collect();
        let default_at = (c.default != NONE).then(|| {
            targets.push(c.default);
            targets.len() - 1
        });
        let direct: Vec<Option<u32>> = targets
            .iter()
            .map(|&b| m.and_then(|_| self.sole_to_arm(b)))
            .collect();
        let coded: Vec<usize> = (0..targets.len())
            .filter(|&j| direct[j].is_none())
            .collect();
        let n = hd_tir::ir::u32_of(coded.len());
        let end = n > 0 || default_at.is_none();
        for _ in 0..n + u32::from(end) {
            self.open(Ctl::Plain);
        }
        // Each target's depth from here; the end is `n` out.
        let mut label = Vec::with_capacity(targets.len());
        let mut k = 0u32;
        for arm in &direct {
            if let (Some(arm), Some(m)) = (arm, m) {
                label.push(self.depth(Ctl::Arm(m, *arm)));
            } else {
                label.push(k);
                k += 1;
            }
        }
        let other = default_at.map_or(n, |j| label[j]);
        self.int_table(c, &label, other)?;
        for (pos, &j) in (0u32..).zip(&coded) {
            self.close();
            let b = targets[j];
            let to = if Some(j) == default_at {
                dest
            } else {
                dest.or(Some(c.cases[j].test))
            };
            self.block_into(b, to)?;
            if !self.diverges(b) {
                self.f.op(I::Br(n - 1 - pos));
            }
        }
        if end {
            self.close();
        }
        Ok(())
    }

    /// Pushes the chain's value.
    fn int_value(&mut self, c: &Chain) -> StageResult<()> {
        self.push(c.x)
    }

    /// The `br_table`s on the chain's value ([`Em::br_tables`]): its
    /// `k`th case goes to `label[k]` and every other value to `other`. A
    /// 64-bit value is first checked against the window, and then
    /// wrapped to the 32-bit index.
    fn int_table(&mut self, c: &Chain, label: &[u32], other: u32) -> StageResult<()> {
        let cases: Vec<(usize, u32)> = c
            .cases
            .iter()
            .map(|case| case.at)
            .zip(label.iter().copied())
            .collect();
        self.br_tables(c.span, &cases, other, |em, start, len, out| {
            em.int_value(c)?;
            if c.wide {
                let lo = c.lo_bits.wrapping_add(u64::from(start));
                em.f.op(I::I64Const(lo.cast_signed()));
                em.f.op(I::I64Sub);
                em.f.op(I::I64Const(i64::from(len - 1)));
                em.f.op(I::I64GtU);
                em.f.op(I::BrIf(out));
                em.int_value(c)?;
                em.f.op(I::I32WrapI64);
            }
            // The window's least entry as the value's own Wasm word.
            let low = super::low_u32(c.lo_bits).wrapping_add(start);
            if low != 0 {
                em.f.u32(low);
                em.f.op(I::I32Sub);
            }
            Ok(())
        })
    }

    /// The `br_table`s of a switch over `span` entries: entry `at` of each
    /// case `(at, label)` goes to `label`, and every other entry and
    /// value to `other`. One table per window of at most [`MAX_TABLE`]
    /// entries that holds a case, trimmed to its cases, in entry order:
    /// a single window below four entries uses direct comparisons
    /// instead. Each window but the
    /// last is in a block it leaves for the next one when the value is
    /// outside it. `index(em, start, len, out)` pushes the value's `i32`
    /// index less entry `start`, of a window of `len` entries, whose
    /// values outside it may branch to `out`; an index past the window
    /// takes `out` too. The cases are not empty, and lie in the span.
    ///
    /// Cost: one pass over the cases, and one table entry written per
    /// entry of each window from its first case to its last, so O(cases +
    /// span).
    pub(super) fn br_tables(
        &mut self,
        span: usize,
        cases: &[(usize, u32)],
        other: u32,
        mut index: impl FnMut(&mut Self, u32, u32, u32) -> StageResult<()>,
    ) -> StageResult<()> {
        crate::work::switches(span);
        let mut windows: Vec<Vec<(usize, u32)>> = Vec::new();
        windows.resize_with(span.div_ceil(MAX_TABLE), Vec::new);
        for &(at, l) in cases {
            windows[at / MAX_TABLE].push((at, l));
        }
        windows.retain(|w| !w.is_empty());
        for (k, window) in windows.iter().enumerate() {
            let more = k + 1 < windows.len();
            let shift = u32::from(more);
            // Out of this window: the next one, or the default.
            let out = if more { 0 } else { other };
            let (first, last) = window
                .iter()
                .fold((usize::MAX, 0), |(first, last), &(at, _)| {
                    (first.min(at), last.max(at))
                });
            let mut table = vec![other + shift; last - first + 1];
            for &(at, l) in window {
                table[at - first] = l + shift;
            }
            if more {
                self.open(Ctl::Plain);
            }
            index(
                self,
                hd_tir::ir::u32_of(first),
                hd_tir::ir::u32_of(table.len()),
                out,
            )?;
            // Follow LLVM TargetLoweringBase's default minimum of four
            // jump-table entries. For a smaller single window, skip the
            // indirect jump. Even a niche load or checked conversion
            // must run exactly once, before any of the direct tests.
            // cost: at most three tests, none for a default target.
            if windows.len() == 1 && table.len() < 4 {
                let key = self.f.local(Val::I32);
                self.f.set(key);
                for (tag, &target) in (0_u32..).zip(&table) {
                    if target == out {
                        continue;
                    }
                    self.f.get(key);
                    if tag == 0 {
                        self.f.op(I::I32Eqz);
                    } else {
                        self.f.u32(tag);
                        self.f.op(I::I32Eq);
                    }
                    self.f.op(I::BrIf(target));
                }
                self.f.op(I::Br(out));
            } else {
                self.f.br_table(table, out);
            }
            if more {
                self.close();
            }
        }
        Ok(())
    }
}
