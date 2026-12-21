//! A function's local cleanup before encoding (`crates/hd_wasm/DESIGN.md`
//! §23.22): emission gives every TIR value a fresh local, so most values
//! pass through a `local.set` and a `local.get` that follow each other.
//! Each rule below keeps what every path through the function computes:
//!
//! 1. `local.set t; local.get t`, where that get is `t`'s only read, is the
//!    value left on the stack;
//! 2. another `local.set t; local.get t` is `local.tee t`;
//! 3. a `local.set t` of a local no instruction reads is a `drop`, and a
//!    constant or `local.get` it drops goes too;
//! 4. a copy `P; local.set t`, where `P` pushes a local, a global or a
//!    constant and that set is `t`'s only write, moves to `t`'s only read
//!    when the read follows in the same straight-line run of
//!    instructions and nothing between writes what `P` reads;
//!    constant bulk widths may also enter empty blocks on that run;
//! 5. `if A else br N end`, with `N` past the `if` and no branch in `A`
//!    to the `if` itself, is `i32.eqz; br_if N-1; A`, and `if br N else A
//!    end` is `br_if N-1; A`, `A` empty when there is no `else`: the shape
//!    of a `while` loop's test. The first form stays an `if` where `A`
//!    reaches its end and `N` is a block inside the innermost loop around
//!    it whose code goes on to that loop's backedge: the arms meet before
//!    it, and the `if` keeps `A` the arm Cranelift lays out next to where
//!    they meet ([`branch_shapes`], #3040);
//! 6. `if A; local.set x else B; local.set x end; local.get x`, where
//!    those are `x`'s only writes and that get its only read and neither
//!    arm branches to the `if` itself, is `if (result T) A else B end`;
//! 7. constants fold: a nonzero constant's zero check goes, two constants
//!    joined by `+`, `-` or `*` are one constant, adding 0 on either side
//!    goes, `+ a ± b` is one addition, `x == 0` is `i32.eqz`, a test or a
//!    zero check of `x != 0`, `x >u 0` or `!!x` is one of `x`, a
//!    multiplication, quotient or remainder by
//!    a power of two is a shift or a mask, a constant added to a load's
//!    address is its offset (a store's is rule 8's), an `if (result
//!    i32)` whose arms are the constants 1 and 0 is its test as a `bool`
//!    (an integer comparison inverted where the arms are 0 and 1), and a
//!    `bool`'s `!= 0` is the `bool`;
//! 8. `i32.const c; i32.add; R; store`, where `R` is a straight-line run
//!    that pushes one value over what it found, is `R` and the store at
//!    `c` more offset; through a later `R; i32.add` (`x + c + y` is
//!    `x + y + c`) the constant reaches a store or a load of the sum;
//! 9. `X; local.set a; P; local.get a`, where those are `a`'s only write
//!    and read, `X` is a straight-line run that pushes one value and `P`
//!    pushes a local, a global or a constant that `X` cannot change, is
//!    `P; X`;
//! 10. a local no instruction names is not declared, and the others are
//!     numbered again in order;
//! 11. a release of zero, a redundant store of zero and an `if` with no
//!     `else` on a local of zero go when forward local facts prove them
//!     zero on every path, including loop backedges;
//! 12. a `local.set` or `local.tee` of a local that no path reads before
//!     its next write goes, a set's value dropped: the zero a move leaves
//!     in a local stays only where some release still reads it;
//! 13. in `local.set t; R; local.get t`, with that get the first access
//!     of `t` after the set and `R` a straight-line run (panic guards
//!     included), a pure push before the set moves to the get when `t`
//!     is dead after it; else, when `R` leaves the stack as it found it,
//!     the get goes, the value staying under `R`, and the set goes too,
//!     or becomes a tee when `t` is read again;
//! 14. once the rules are done ([`coalesce`]), locals of one type whose
//!     values are never live at once share one local, and a copy between
//!     two locals that share one goes;
//! 15. a `drop` takes back the instruction that pushed its value when
//!     that instruction has no other effect: a push without operands goes
//!     with it, a load or another operation that cannot trap becomes the
//!     drop of its operands, and `local.tee t; drop` is `local.set t`. A
//!     load cannot trap here: emitted code loads only from a place it
//!     holds or an index it checked. An `if` with nothing in it drops its
//!     test. The instruction may also stand earlier in the `drop`'s
//!     straight-line run, under values sets took off since, as a struct
//!     read's unread leaves do ([`buried`], #2928);
//! 16. a count whose every operand is a constant, pushed directly, held
//!     in a local that only constants are written to, or received by a
//!     closed-world function at only constant call sites, goes
//!     ([`static_values`], [`static_counts`]): a constant address is null
//!     or static data;
//! 17. `local.set r_k; ...; local.set r_1; br L`, where `L` is a block
//!     whose `end` only `local.get r_1; ...; local.get r_k` follows to the
//!     function's end, is `return`: the values the exit would read back
//!     are on the stack already ([`exits`]);
//! 18. a `br 0` straight before the `end` or `else` of a block or an `if`
//!     goes when the stack holds exactly the label's values there, or no
//!     more of them in unreachable code: it jumps where falling through
//!     goes.
//!     An `else` straight before the `end` of a void `if` goes, and a void
//!     block that loses its last branch this way goes too ([`blocks`]);
//! 19. a short-circuit value `if (result i32) X else i32.const K end`
//!     (`&&` for K = 0, `||` for K = 1) whose result only feeds a
//!     `br_if`, an `if`, or either after an `i32.eqz` is a chain of
//!     branches: no join of the two arms, and no test of the joined value
//!     ([`chains`]);
//! 20. a local whose only write is the frame base plus a constant, and
//!     whose every read that write dominates, is read as that sum, so the
//!     constant reaches a load's or a store's offset ([`frame`]);
//! 21. a mask `x & m` that keeps every bit a narrow store writes goes when
//!     it feeds the store, or a local only narrow stores read. A wrapping
//!     update used only by a narrow store and an equality test can test
//!     the original load against an adjusted constant ([`narrow`]);
//! 22. in an innermost loop, a local `b` the loop never writes and reads
//!     only as an operand of the address of accesses at offsets `k >= c >
//!     0` is `b + c`, computed once before the loop, and each offset is
//!     `k - c`: an `AArch64` memory operand takes an index register or an
//!     offset, not both, so the offset costs an extended add on the path
//!     from the index to the access ([`bases`]);
//! 23. an innermost loop that only steps an index over bytes until one is
//!     in a constant set or equals an invariant byte skips ahead 16 bytes
//!     at a time in SIMD128 before its backedge ([`byte_search`]);
//! 24. `T; if A else B end; R; block*; local.get x; i32.eqz*; br_if`
//!     (or `br_table`), where each arm leaves `x` a constant (or, for an
//!     `if (result i32)` that `R` sets into `x`, its value), `x` changes
//!     nowhere else and `R` is a straight-line run of at most
//!     [`threads::SHARED`] instructions, is `block*; T; if A R [br] else
//!     B R [br] end`: each arm branches where its constant sent the
//!     test, which goes, as an optional's tag that a map probe sets and
//!     a `match` tests ([`threads`]);
//! 25. a retain and a later release of one value in one block, with no
//!     call, count, load, store, trap or branch between, are two drops:
//!     the release never frees (`count_pairs`);
//! 26. a frame on the local stack whose base every use reads in one
//!     region that some path skips is reserved at that region's start and
//!     given back at its end, out of every loop, when no frame address
//!     outlives it ([`shrink_wrap`]);
//! 27. an invariant load that dominates the only backedge of an
//!     innermost read-only loop runs on the first trip. Later trips
//!     reuse its value without speculating past exits ([`peel`]).
//!
//! Across functions, [`constants`] reads a top-level binding that only
//! its init writes, with a constant, as that constant.

mod bases;
pub(crate) mod bounds;
pub mod branch_shapes;
pub(crate) mod buried;
pub(crate) mod byte_search;
mod chains;
pub(crate) mod fill;
mod frame;
pub(crate) mod minmax;
mod narrow;
pub(crate) mod peel;
pub(crate) mod rotate;
pub(crate) mod shrink_wrap;
pub(crate) mod threads;

/// Rule 22: an innermost loop's invariant element base, the header's
/// offset folded in, in a local of its own ([`bases`]).
pub fn loop_bases(f: &mut Func, arity: &Arity) -> bool {
    let changed = bases::run(f, arity);
    bases::strides::run(f) || changed
}

/// Select a checked or range-proven copy of an innermost counted loop
/// whose checks read affine values of its counter ([`bounds`]).
/// Version before peeling, as in LLVM's loop pipeline. Keep the checked
/// fallback intact. Peeling it would duplicate the very checks we just
/// moved off the hot path. Both scans use the same instruction positions
/// until cleanup, so a sorted cursor suffices for all fallback headers.
pub fn version_loop_bounds(f: &mut Func, arity: &Arity, visit: &mut impl FnMut()) -> (bool, bool) {
    let mut fallbacks = Vec::new();
    let versioned = bounds::version(f, visit, &mut |at| fallbacks.push(at));
    let peeled = peel::remaining(f, arity, visit, &fallbacks);
    (versioned, peeled)
}
pub(crate) mod constant;
pub(crate) mod count_pairs;
pub(crate) mod empty_loops;
pub(crate) mod live_set;

/// Skip a byte-search loop ahead 16 bytes at a time in SIMD128 (#2921).
pub fn byte_searches(f: &mut Func) -> bool {
    byte_search::run(f)
}

/// Rule 26: reserve the frame only in the region that uses it
/// ([`shrink_wrap`]).
pub fn shrink_frame(f: &mut Func, arity: &Arity) -> bool {
    shrink_wrap::run(f, arity)
}

/// Delete finite induction loops whose counters are unobserved.
pub fn delete_empty_loops(f: &mut Func) -> bool {
    empty_loops::run(f)
}

/// Propagate literal local values after instruction scheduling exposes
/// them, and fold loads from immutable static data, `words`
/// ([`constant::StaticWords`]); with `double`, write a float times 2.0
/// as an add.
pub fn fold_local_constants(
    f: &mut crate::module::Func,
    words: &constant::StaticWords<'_>,
    double: bool,
) -> bool {
    constant::run(f, words, double)
}

use hd_base::SliceSort as _;
use live_set::{Set, Sets};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use crate::op::Op as I;
use hd_base::Hash128;

use crate::module::{Func, Global, Ins, Sym, SymId, Symbols, Word};
use crate::origins::Remap;
use crate::rt::Helper;

/// Reads each top-level binding that one instruction writes, a constant
/// stored by an init, as that constant, and drops the store. An init runs
/// before any code that reads its bindings (`module.init.binding`), so every
/// read sees the constant. A checked build's teardown ([`Helper::Teardown`])
/// zeroes each binding after the program ends; that store is not a write
/// the program reads, so it does not keep a binding from folding. Returns
/// the bindings it folded, whose teardown then has nothing to release.
/// A constant-initialized binding in `starts` (`module.init.constant`,
/// [`crate::module::Module::const_inits`]) that no function writes holds
/// the value its global starts with, so its reads read that.
pub fn constants(
    funcs: &mut [Option<Func>],
    symbols: &Symbols,
    (inits, starts): (&[Hash128], &crate::module::ConstInits),
    arity: &Arity,
) -> Vec<Global> {
    // The init keys, indexed once: every key the caller and the entry
    // helpers name goes in one set, and each function asks it once, so
    // the pass costs the keys named plus the functions, not their product.
    let mut keys: hd_base::HashSet<Hash128> = inits.iter().copied().collect();
    let mut named = inits.len();
    // cost: retain typed ids in the existing scan of the symbol arena;
    // zip before filtering so absent function slots keep their ordinals.
    for (id, _) in (0u32..)
        .map(SymId)
        .zip(funcs.iter())
        .filter(|(_, f)| f.is_some())
    {
        match &*symbols.get(id) {
            Sym::Helper(Helper::EntryInit { inits: ks }) => {
                named += ks.len();
                keys.extend(ks.iter().map(|k| k.0));
            }
            Sym::Helper(Helper::TestInit { inits: ks }) => {
                named += ks.iter().map(Vec::len).sum::<usize>();
                keys.extend(ks.iter().flatten().map(|k| k.0));
            }
            Sym::Helper(Helper::EntryPoll { then, .. }) => {
                named += then.len();
                keys.extend(then.iter().map(|k| k.0));
            }
            _ => {}
        }
    }
    crate::work::init_probes(named);
    let init_of = |id: SymId| {
        crate::work::init_probes(1);
        matches!(&*symbols.get(id), Sym::Inst(key) if keys.contains(key))
    };
    // A value held across the old storage's release reaches its global
    // through a temporary. Expose those constants before looking for the
    // single initializing write, rather than only cleaning locals afterward.
    // cost: the same per-function preparation; carry the arena id to lookup.
    for (id, f) in (0u32..)
        .map(SymId)
        .zip(funcs.iter_mut())
        .filter_map(|(id, f)| Some((id, f.as_mut()?)))
    {
        if init_of(id) {
            locals(f, arity);
        }
    }
    let mut sets: BTreeMap<Global, (u32, Option<Write>)> = BTreeMap::new();
    // cost: reuse the existing write scan with typed function ids.
    for (id, f) in (0u32..)
        .map(SymId)
        .zip(funcs.iter())
        .filter_map(|(id, f)| Some((id, f.as_ref()?)))
    {
        if matches!(&*symbols.get(id), Sym::Helper(Helper::Teardown)) {
            continue;
        }
        let init = init_of(id);
        for (k, i) in f.body.iter().enumerate() {
            if let Ins::GlobalSet(g) = i {
                let global = symbols.global(*g);
                if !matches!(global, Global::Storage(..)) {
                    continue;
                }
                let e = sets.entry(global).or_insert((0, None));
                e.0 += 1;
                e.1 = if init {
                    producer(&f.body, k, 0, arity, symbols).and_then(|(p, result)| {
                        match f.body[p] {
                            c @ (Ins::Op(
                                I::I32Const(_) | I::I64Const(_) | I::F32Const(_) | I::F64Const(_),
                            )
                            | Ins::Static(_)
                            | Ins::Static64(_))
                                if result == 0
                                    && !f.body[p + 1..k]
                                        .iter()
                                        .any(|ins| matches!(ins, Ins::Op(I::LocalTee(_)))) =>
                            {
                                Some((id, k, p, c))
                            }
                            _ => None,
                        }
                    })
                } else {
                    None
                };
            }
        }
    }
    // A constant-initialized binding has one value, and so one global.
    let start = |g: &Global| match g {
        Global::Storage(h, 0, v) if !sets.contains_key(g) => {
            starts.get(h).map(|&(_, bits, _)| match v {
                crate::module::Val::I64 => Ins::Op(I::I64Const(bits.cast_signed())),
                _ => Ins::Op(I::I32Const(crate::emit::low_u32(bits).cast_signed())),
            })
        }
        _ => None,
    };
    let unwritten: Vec<Global> = starts
        .iter()
        .map(|(h, &(v, ..))| Global::Storage(*h, 0, v))
        .filter(|g| !sets.contains_key(g))
        .collect();
    // A constant-initialized binding's one init write is no
    // initialization: code before it reads the start value.
    let known = hd_base::btree_map(
        sets.iter()
            .filter(|(g, _)| !matches!(g, Global::Storage(h, ..) if starts.contains_key(h)))
            .filter_map(|(g, &(n, at))| (n == 1).then_some(at).flatten().map(|at| (*g, at))),
    );
    if known.is_empty() && unwritten.is_empty() {
        return Vec::new();
    }
    // A top-level binding's literal, still unplaced (its symbol
    // `PENDING`), moves into each read: the link places it only if one
    // remains (`Module::place_literals`). A read in the init ahead of its
    // store, the release of the value before it, sees the global's start,
    // 0, so it keeps no literal.
    for (id, f) in funcs.iter_mut().enumerate() {
        let Some(f) = f else { continue };
        for (k, i) in f.body.iter_mut().enumerate() {
            if let Ins::GlobalGet(g) = i
                && let Some(c) = start(&symbols.global(*g))
            {
                *i = c;
            } else if let Ins::GlobalGet(g) = i
                && let Some(&(init, store, _, c)) = known.get(&symbols.global(*g))
            {
                let pending = crate::module::PENDING;
                *i = if matches!(c, Ins::Static(at) if at.data.0 & pending != 0)
                    && init.idx() == id
                    && k < store
                {
                    Ins::Op(I::I32Const(0))
                } else {
                    c
                };
            }
        }
    }
    let folded = known.keys().copied().chain(unwritten).collect();
    let mut drops = vec![Vec::new(); funcs.len()];
    for (id, store, producer, _) in known.into_values() {
        drops[id.idx()].extend([store, producer]);
    }
    for (id, ks) in drops.iter_mut().enumerate() {
        ks.sort_stable();
        if let Some(f) = &mut funcs[id] {
            for &k in ks.iter().rev() {
                f.remove(k);
            }
        }
    }
    folded
}

/// Whether `ins` only reads and writes locals, tests an `i32` or
/// branches forward: code made of these has no effect outside its frame.
fn local_only(ins: &Ins) -> bool {
    use wasm_encoder::BlockType;
    matches!(
        ins,
        Ins::Op(
            I::LocalGet(_)
                | I::LocalSet(_)
                | I::LocalTee(_)
                | I::Drop
                | I::If(BlockType::Empty)
                | I::Block(BlockType::Empty)
                | I::Else
                | I::End
                | I::Br(_)
                | I::BrIf(_)
                | I::Return
                | I::I32Const(_)
                | I::I32Eqz
                | I::I32Eq
                | I::I32Ne,
        ) | Ins::Static(_)
    )
}

/// Whether a call of `f` does nothing: it takes and gives no values, and
/// its body has no effect outside its frame ([`local_only`]). An init whose
/// constant stores [`constants`] took is one.
#[must_use]
pub fn does_nothing(f: &Func) -> bool {
    f.raw.is_none() && f.params.is_empty() && f.results.is_empty() && f.body.iter().all(local_only)
}

/// A binding's one write when an init stores a constant: the function,
/// the store and its scalar producer's indices, and the constant.
type Write = (SymId, usize, usize, Ins);

/// The parameter and result counts of each function a call can name.
pub type Arity = Vec<Option<(usize, usize)>>;

/// Closed-world parameters proved to receive only constants at every direct
/// call, and results proved constant under those parameter facts, over the
/// functions' bodies ([`values`], then [`solve_values`]).
#[cfg(feature = "testing")]
pub fn static_values(
    funcs: &[Option<Func>],
    open: impl IntoIterator<Item = SymId>,
    arity: &Arity,
) -> Vec<Vec<bool>> {
    // A function's facts read only its body and the arities, so they are
    // built on the task's threads (#2392).
    let mut facts: Vec<Option<Values>> =
        hd_sched::par_map(funcs, |f| f.as_ref().map(|f| values(f, arity)));
    solve_values(&mut facts, open)
}

/// What [`solve_values`] reads of one function, without its body, as
/// `ThinLTO`'s thin link reads a module's summary: its direct call sites,
/// the producers of its results and of its local writes, each as the fact
/// it holds on ([`Atom`]), and the functions it takes the table slot or
/// glue of. A function the link reuses (`crate::module::memo`) brings its
/// stored copy. Cost: one walk of the body, as the facts' build was.
#[derive(Clone, Default)]
pub(crate) struct Values {
    pub(crate) params: usize,
    pub(crate) locals: usize,
    pub(crate) results: usize,
    /// The body's length, which a look counts ([`crate::work::static_looks`]).
    pub(crate) len: usize,
    pub(crate) sites: Vec<Site>,
    /// The producer of each result at the body's end, when the body is
    /// one straight run: a branch, loop, `if` or early return may answer a
    /// different value, so those results stay unproved until this analysis
    /// carries facts over every control-flow edge.
    pub(crate) ends: Vec<Produced>,
    /// The callees whose results a local write may read: those that
    /// produce a write's value, or every callee when a write may read an
    /// `if`'s arms. A proved result of one looks at the function whole.
    pub(crate) writes_read: Vec<SymId>,
    /// The local writes' producers, which every look reads.
    pub(crate) writes: Writes,
    /// The functions whose table slot or glue it takes: an unknown caller.
    pub(crate) open: Vec<SymId>,
}

impl Values {
    /// These facts with each symbol renumbered by `sym`; `None` when it
    /// has no number for one.
    pub(crate) fn map_syms(&self, sym: &mut dyn FnMut(SymId) -> Option<SymId>) -> Option<Self> {
        let mut atom = |a: Atom| match a {
            Atom::Result(s, r) => Some(Atom::Result(sym(s)?, r)),
            a => Some(a),
        };
        let mut produced = |p: &Produced| {
            Some(Produced {
                atom: atom(p.atom)?,
                proved: false,
            })
        };
        let sites = (self.sites.iter())
            .map(|s| {
                let args = s.args.iter().map(&mut produced).collect::<Option<_>>()?;
                Some((s.callee, args))
            })
            .collect::<Option<Vec<_>>>()?;
        let ends = self.ends.iter().map(&mut produced).collect::<Option<_>>()?;
        let sources = (self.writes.sources.iter())
            .map(|a| match *a {
                Atom::Result(s, r) => Some(Atom::Result(sym(s)?, r)),
                a => Some(a),
            })
            .collect::<Option<_>>()?;
        let mut writes_read: Vec<SymId> = self
            .writes_read
            .iter()
            .map(|s| sym(*s))
            .collect::<Option<_>>()?;
        writes_read.sort_stable();
        Some(Self {
            sites: (sites.into_iter())
                .map(|(callee, args)| {
                    Some(Site {
                        callee: sym(callee)?,
                        args,
                    })
                })
                .collect::<Option<_>>()?,
            ends,
            writes_read,
            writes: Writes {
                writes: self.writes.writes.clone(),
                sources,
            },
            open: self.open.iter().map(|s| sym(*s)).collect::<Option<_>>()?,
            ..*self
        })
    }
}

/// [`static_values`]'s summary of `f` ([`Values`]).
pub(crate) fn values(f: &Func, arity: &Arity) -> Values {
    let joins = constant_joins(&f.body);
    let produced = |at: usize, depth: usize| Produced {
        atom: producer(&f.body, at, depth, arity, &f.symbols)
            .map_or(Atom::Never, |(p, result)| Atom::of(&f.body[p], result)),
        proved: false,
    };
    let mut facts = Values {
        params: f.params.len(),
        locals: f.locals.len(),
        results: f.results.len(),
        len: f.body.len(),
        writes: Writes::new(f, arity, &joins),
        ..Values::default()
    };
    let mut writes_read = BTreeSet::new();
    for (at, ins) in f.body.iter().enumerate() {
        if let Ins::Op(I::LocalSet(_) | I::LocalTee(_)) = ins {
            writes_read.extend(produced(at, 0).from());
            continue;
        }
        if let Ins::TableSlot(id) | Ins::Glue(id) = ins {
            facts.open.push(*id);
        }
        let Ins::Call(id, _) = ins else { continue };
        if !joins.is_empty() {
            writes_read.insert(*id);
        }
        let Some((n, _)) = arity.get(id.idx()).copied().flatten() else {
            continue;
        };
        let args: Vec<Produced> = (0..n).map(|k| produced(at, n - 1 - k)).collect();
        facts.sites.push(Site { callee: *id, args });
    }
    facts.writes_read = writes_read.into_iter().collect();
    let straight = !f.body.iter().any(|ins| {
        matches!(
            ins,
            Ins::Op(
                I::Loop(_)
                    | I::If(_)
                    | I::Else
                    | I::Br(_)
                    | I::BrIf(_)
                    | I::BrTable(..)
                    | I::Return
                    | I::Unreachable
            )
        )
    });
    if straight {
        let n = f.results.len();
        facts.ends = (0..n).map(|k| produced(f.body.len(), n - 1 - k)).collect();
    }
    facts
}

/// Closed-world parameters proved to receive only constants at every direct
/// call, and results proved constant under those parameter facts, by
/// function, from each function's [`Values`]. A function with an
/// open-world entry, or called nowhere, has no parameter facts: an unknown
/// caller may supply any value. The least fixed point deliberately leaves
/// recursive-only evidence unproved.
///
/// Driven by what was proved, not by rounds over the module: every fact
/// only turns from unproved to proved, and a function's facts read only
/// its own parameter facts and its callees' result facts. Each call
/// argument's and each result's producer is found once, as the summary
/// is built. A function is looked at whole (its fixed locals, then each
/// unproved argument and result) first, and again when a parameter of it
/// is proved or a callee whose result a local write reads proves one. A
/// parameter is proved when the last call site that had not proved its
/// argument does (a count per callee and parameter). A callee's proved
/// result otherwise re-reads only the arguments and results it produces.
/// So a chain of `n` calls that proves one level per step reads each
/// function a constant number of times, not `n` rounds of every function
/// (#1912). Cost: each summary once per look, plus one check per argument
/// or result a proved result produces.
pub(crate) fn solve_values(
    facts: &mut [Option<Values>],
    open: impl IntoIterator<Item = SymId>,
) -> Vec<Vec<bool>> {
    let n = facts.len();
    let mut unknown = vec![false; n];
    for id in open {
        unknown[id.idx()] = true;
    }
    for f in facts.iter().flatten() {
        for id in &f.open {
            unknown[id.idx()] = true;
        }
    }
    let mut params: Vec<Vec<bool>> = (facts.iter())
        .map(|f| f.as_ref().map_or_else(Vec::new, |f| vec![false; f.params]))
        .collect();
    let mut results: Vec<Vec<bool>> = (facts.iter())
        .map(|f| f.as_ref().map_or_else(Vec::new, |f| vec![false; f.results]))
        .collect();
    let mut fixed: Vec<Vec<bool>> = vec![Vec::new(); n];
    // Each argument a callee's result produces, as (site, argument).
    let mut produced_by: Vec<hd_base::HashMap<usize, Vec<(usize, usize)>>> =
        vec![hd_base::HashMap::default(); n];
    let mut waiting: Vec<Vec<usize>> = params.iter().map(|p| vec![0; p.len()]).collect();
    let mut callers: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut called = vec![false; n];
    for (c, cf) in facts.iter_mut().enumerate() {
        let Some(cf) = cf else { continue };
        for (s, site) in cf.sites.iter_mut().enumerate() {
            let g = site.callee.idx();
            for (k, arg) in site.args.iter().enumerate() {
                if let Some(from) = arg.from() {
                    produced_by[c].entry(from.idx()).or_default().push((s, k));
                }
            }
            called[g] = true;
            if callers[g].last() != Some(&c) {
                callers[g].push(c);
            }
            site.args.truncate(params[g].len());
            for w in &mut waiting[g][..site.args.len()] {
                *w += 1;
            }
        }
    }
    // A parameter no call site supplies is proved by every site at once.
    for g in 0..n {
        if unknown[g] || !called[g] {
            continue;
        }
        for (proved, &w) in params[g].iter_mut().zip(&waiting[g]) {
            *proved |= w == 0;
        }
    }
    let mut looks = Queue {
        order: std::collections::VecDeque::new(),
        queued: vec![false; n],
    };
    let mut grown: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
    for c in 0..n {
        looks.push(c);
    }
    loop {
        // What a look or a check proved: arguments, by callee and
        // parameter, and the functions a result of which grew.
        let mut proved: Vec<(usize, usize)> = Vec::new();
        if let Some(c) = looks.pop() {
            let Some(cf) = &mut facts[c] else { continue };
            crate::work::static_looks(cf.len);
            fixed[c] = fixed_locals(cf.params, cf.locals, &params[c], &results, &cf.writes);
            for site in &mut cf.sites {
                for (k, arg) in site.args.iter_mut().enumerate() {
                    if !arg.proved && arg.atom.holds(&fixed[c], &results) {
                        arg.proved = true;
                        proved.push((site.callee.idx(), k));
                    }
                }
            }
            if prove_ends(cf, &fixed[c], c, None, &mut results) {
                grown.push_back(c);
            }
        } else if let Some(g) = grown.pop_front() {
            for &c in &callers[g] {
                let Some(cf) = &mut facts[c] else { continue };
                if cf
                    .writes_read
                    .binary_search(&SymId(u32::try_from(g).unwrap_or(u32::MAX)))
                    .is_ok()
                {
                    looks.push(c);
                    continue;
                }
                crate::work::static_looks(1);
                for &(s, k) in produced_by[c].get(&g).map_or(&[][..], Vec::as_slice) {
                    let site = &mut cf.sites[s];
                    let Some(arg) = site.args.get_mut(k) else {
                        continue;
                    };
                    if !arg.proved && arg.atom.holds(&fixed[c], &results) {
                        arg.proved = true;
                        proved.push((site.callee.idx(), k));
                    }
                }
                if prove_ends(cf, &fixed[c], c, Some(g), &mut results) {
                    grown.push_back(c);
                }
            }
        } else {
            break;
        }
        for (g, k) in proved {
            waiting[g][k] -= 1;
            if waiting[g][k] == 0 && !unknown[g] && called[g] && !params[g][k] {
                params[g][k] = true;
                looks.push(g);
            }
        }
    }
    params
}

/// Proves each unproved result of function `c` whose producer holds, or
/// only those `from` produces when given; gives whether one was.
fn prove_ends(
    cf: &mut Values,
    fixed: &[bool],
    c: usize,
    from: Option<usize>,
    results: &mut [Vec<bool>],
) -> bool {
    let ends: Vec<usize> = cf
        .ends
        .iter()
        .enumerate()
        .filter(|&(k, end)| {
            !results[c][k]
                && from.is_none_or(|g| end.from().map(SymId::idx) == Some(g))
                && end.atom.holds(fixed, results)
        })
        .map(|(k, _)| k)
        .collect();
    for &k in &ends {
        results[c][k] = true;
    }
    !ends.is_empty()
}

/// A direct call site of [`static_values`]: the callee, and each
/// argument the callee has a parameter for.
#[derive(Clone)]
pub(crate) struct Site {
    pub(crate) callee: SymId,
    pub(crate) args: Vec<Produced>,
}

/// A value [`static_values`] proves: the fact its producer holds on, and
/// whether it is proved.
#[derive(Clone)]
pub(crate) struct Produced {
    pub(crate) atom: Atom,
    pub(crate) proved: bool,
}

impl Produced {
    /// The callee whose result produces it.
    fn from(&self) -> Option<SymId> {
        match self.atom {
            Atom::Result(g, _) => Some(g),
            _ => None,
        }
    }
}

/// What a value's producer is constant on: never, always (a constant, a
/// static address, a table slot), a local's being fixed, or a callee's
/// result's being proved. It is all [`static_values`] reads of the
/// producing instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Atom {
    Never,
    Always,
    Local(u32),
    Result(SymId, u32),
}

impl Atom {
    /// The fact result `result` of `ins` is constant on.
    fn of(ins: &Ins, result: usize) -> Self {
        match ins {
            Ins::Op(I::I32Const(_) | I::I64Const(_) | I::F32Const(_) | I::F64Const(_))
            | Ins::Static(_)
            | Ins::Static64(_)
            | Ins::TableSlot(_)
            | Ins::Glue(_)
            | Ins::VTable(_)
                if result == 0 =>
            {
                Self::Always
            }
            Ins::Op(I::LocalGet(l)) if result == 0 => Self::Local(*l),
            // ruled out: a call gives fewer than 2^32 results.
            Ins::Call(id, _) => Self::Result(*id, u32::try_from(result).unwrap_or(u32::MAX)),
            _ => Self::Never,
        }
    }
    fn holds(self, fixed: &[bool], results: &[Vec<bool>]) -> bool {
        match self {
            Self::Never => false,
            Self::Always => true,
            Self::Local(l) => fixed[l as usize],
            Self::Result(id, r) => results
                .get(id.idx())
                .and_then(|rs| rs.get(r as usize))
                .copied()
                .unwrap_or(false),
        }
    }
}

/// [`static_values`]'s functions to look at again, each queued at most
/// once at a time.
struct Queue {
    order: std::collections::VecDeque<usize>,
    queued: Vec<bool>,
}

impl Queue {
    fn push(&mut self, id: usize) {
        if !self.queued[id] {
            self.queued[id] = true;
            self.order.push_back(id);
        }
    }

    fn pop(&mut self) -> Option<usize> {
        let id = self.order.pop_front()?;
        self.queued[id] = false;
        Some(id)
    }
}

/// Cleans up `f`'s locals by the rules of the module documentation.
///
/// Two sweeps of the nine rule groups, independent of body width and
/// nesting depth. Zero and liveness cleanup run in each sweep, exposing
/// their results to the next one without waiting for a global fixpoint.
/// The rewrites are optional: any remaining pattern is valid input code.
/// [`Settled`] still skips a group that has already seen the current body.
/// This bounds group scheduling; each group's own walks are unchanged.
pub fn locals(f: &mut Func, arity: &Arity) {
    locals_with_work(f, arity, &mut |_| {});
}

pub fn locals_with_work(f: &mut Func, arity: &Arity, visit_round: &mut impl FnMut(usize)) {
    let np = u32::try_from(f.params.len()).expect("params");
    let mut settled = Settled::new();
    for _ in 0..2 {
        visit_round(f.body.len());
        let mut changed = settled.run(f, Rule::Frame, |f| frame::run(f, np));
        changed |= settled.run(f, Rule::Pairs, |f| pairs(f, np));
        changed |= settled.run(f, Rule::Forward, |f| forward(f, np));
        changed |= settled.run(f, Rule::Shapes, |f| shapes(f, np, arity));
        changed |= settled.run(f, Rule::Exits, exits);
        changed |= settled.run(f, Rule::Fold, |f| fold(f) | narrow::run(f));
        changed |= settled.run(f, Rule::Drops, drops);
        changed |= settled.run(f, Rule::Schedule, |f| schedule(f, np, arity));
        // Zero's blocks serve Live when Zero leaves the body as it is.
        let mut cfg = None;
        changed |= settled.run(f, Rule::Zero, |f| zero_releases(f, &mut cfg, &mut || {}));
        changed |= settled.run(f, Rule::Live, |f| live_rules(f, arity, cfg.take()));
        if !changed {
            break;
        }
    }
    renumber(f);
}

/// The rule groups of [`locals`], each one call of its pass.
#[derive(Clone, Copy)]
pub enum Rule {
    Frame,
    Pairs,
    Forward,
    Shapes,
    Exits,
    Fold,
    Drops,
    Schedule,
    Zero,
    Live,
}

/// Which of [`locals`]' rules have seen the function as it is now.
pub struct Settled {
    /// How many times a rule has edited the function.
    edits: usize,
    /// `clean[rule]`: the edit count at which that rule last found
    /// nothing to do, or `usize::MAX`.
    clean: [usize; 10],
}

impl Settled {
    #[must_use]
    #[cfg_attr(
        feature = "testing",
        expect(
            clippy::new_without_default,
            reason = "a fresh record is always built with `new`"
        )
    )]
    pub fn new() -> Self {
        Self {
            edits: 0,
            clean: [usize::MAX; 10],
        }
    }

    /// Runs `rule`'s pass unless it has found nothing in this very
    /// function before, and gives whether it edited the function. A pass
    /// that repeats itself until it finds nothing ([`shapes`],
    /// [`live_rules`]) has seen its own result, so it is settled after an
    /// edit too.
    pub fn run(&mut self, f: &mut Func, rule: Rule, pass: impl FnOnce(&mut Func) -> bool) -> bool {
        let k = rule as usize;
        if self.clean[k] == self.edits {
            return false;
        }
        let changed = pass(f);
        if changed {
            self.edits += 1;
        }
        if !changed || matches!(rule, Rule::Shapes | Rule::Live) {
            self.clean[k] = self.edits;
        }
        changed
    }
}

/// Rules 1 to 3: a `local.set` and a `local.get` of one local that follow
/// each other, and writes of a local no instruction reads.
fn pairs(f: &mut Func, np: u32) -> bool {
    let (reads, _) = counts(f);
    let mut out: Vec<Ins> = Vec::with_capacity(f.body.len());
    let mut origins = Remap::new(f.origins.as_deref());
    let mut changed = false;
    let mut k = 0;
    while k < f.body.len() {
        let next = f.body.get(k + 1);
        match (&f.body[k], next) {
            (Ins::Op(I::LocalSet(t)), Some(Ins::Op(I::LocalGet(u)))) if t == u => {
                let t = *t as usize;
                changed = true;
                k += 2;
                // The value stays on the stack when this get is `t`'s
                // only read, whatever else writes `t`. Removing a pair
                // can expose another (`set b; set a; get a; get b`), so
                // a nest of them unwinds here, not one pass per layer.
                if *u >= np && reads[t] == 1 {
                    while let (Some(Ins::Op(I::LocalSet(a))), Some(Ins::Op(I::LocalGet(b)))) =
                        (out.last(), f.body.get(k))
                    {
                        if a != b || *b < np || reads[*a as usize] != 1 {
                            break;
                        }
                        out.pop();
                        origins.pop();
                        k += 1;
                    }
                } else {
                    out.push(Ins::Op(I::LocalTee(*u)));
                    origins.merged(k - 2..k, 1);
                }
            }
            (Ins::Op(I::LocalSet(t)), _) if reads[*t as usize] == 0 => {
                changed = true;
                if let Some(
                    Ins::Op(
                        I::LocalGet(_)
                        | I::I32Const(_)
                        | I::I64Const(_)
                        | I::F32Const(_)
                        | I::F64Const(_),
                    )
                    | Ins::Static(_)
                    | Ins::Static64(_),
                ) = out.last()
                {
                    out.pop();
                    origins.pop();
                } else {
                    out.push(Ins::Op(I::Drop));
                    origins.copy(k..k + 1);
                }
                k += 1;
            }
            (Ins::Op(I::LocalTee(t)), _) if reads[*t as usize] == 0 => {
                changed = true;
                k += 1;
            }
            (other, _) => {
                out.push(*other);
                origins.copy(k..k + 1);
                k += 1;
            }
        }
    }
    f.body = out;
    origins.finish(f);
    changed
}

/// Local zero facts at structured control-flow edges. Branches meet by
/// intersection; loop backedges participate in the same fixed point.
pub enum ZeroEdges {
    Next,
    Exit,
    Jump(usize),
    Either(usize, usize),
    Table(Vec<usize>),
}

impl ZeroEdges {
    fn each(&self, next: usize, mut visit: impl FnMut(usize)) {
        match self {
            Self::Next => visit(next),
            Self::Exit => {}
            Self::Jump(to) => visit(*to),
            Self::Either(a, b) => {
                visit(*a);
                visit(*b);
            }
            Self::Table(targets) => targets.iter().copied().for_each(visit),
        }
    }
}

/// The CFG of the closed set of control instructions the backend emits.
/// Its compact IR has no exception, reference-branch or tail-call opcodes.
#[must_use]
pub fn zero_edges(body: &[Ins], label_lists: &[Vec<u32>]) -> Option<Vec<ZeroEdges>> {
    let mut ends = vec![body.len(); body.len()];
    let mut other = vec![None; body.len()];
    let mut labels = Vec::new();
    for (at, ins) in body.iter().enumerate() {
        match ins {
            Ins::Op(I::Block(_) | I::Loop(_) | I::If(_)) => labels.push(at),
            Ins::Op(I::Else) => other[*labels.last()?] = Some(at),
            Ins::Op(I::End) => {
                if let Some(open) = labels.pop() {
                    ends[open] = at;
                }
            }
            _ => {}
        }
    }
    if !labels.is_empty() {
        return None;
    }
    let mut edges = Vec::with_capacity(body.len());
    for (at, ins) in body.iter().enumerate() {
        let target = |depth: u32, labels: &[usize]| {
            let Some(pos) = labels.len().checked_sub(depth as usize + 1) else {
                return body.len(); // The implicit function label.
            };
            let open = labels[pos];
            if matches!(body[open], Ins::Op(I::Loop(_))) {
                open + 1
            } else {
                ends[open] + 1
            }
        };
        let edge = match ins {
            Ins::Op(I::Block(_) | I::Loop(_)) => {
                labels.push(at);
                ZeroEdges::Next
            }
            Ins::Op(I::If(_)) => {
                labels.push(at);
                ZeroEdges::Either(at + 1, other[at].map_or(ends[at] + 1, |e| e + 1))
            }
            Ins::Op(I::Else) => ZeroEdges::Jump(ends[*labels.last()?] + 1),
            Ins::Op(I::End) => {
                labels.pop();
                ZeroEdges::Next
            }
            Ins::Op(I::Br(depth)) => ZeroEdges::Jump(target(*depth, &labels)),
            Ins::Op(I::BrIf(depth)) => ZeroEdges::Either(at + 1, target(*depth, &labels)),
            Ins::Op(I::BrTable(table, default)) => ZeroEdges::Table(
                label_lists[table.0 as usize]
                    .iter()
                    .chain([default])
                    .map(|d| target(*d, &labels))
                    .collect(),
            ),
            Ins::Op(I::Return | I::Unreachable) => ZeroEdges::Exit,
            _ => ZeroEdges::Next,
        };
        edges.push(edge);
    }
    Some(edges)
}

/// Rule 11's facts: the locals known to hold zero, as persistent sets
/// ([`live_set`]) at block entries, so handing a block's facts to a
/// successor copies a handle and a meet costs the locals where two paths
/// differ. The sets are not hash-consed ([`Sets::unconsed`]): the only
/// use of one node per content was the fixed point's change test, and a
/// meet's size answers it. Inside a block the facts are its entry set and a dense row of
/// what its instructions wrote since, so a write costs one store, not a
/// path of `log2 n` hash-consed nodes; [`Zeros::leave`] makes the block's
/// exit set once, from the locals whose fact changed, and only for a block
/// with a successor.
struct Zeros {
    sets: Sets,
    /// The entry facts of the block being carried.
    base: Set,
    /// Per local, what the block's writes made it since `base`: 0 none,
    /// 1 known zero, 2 not known zero.
    wrote: Vec<u8>,
    /// The locals `wrote` marks, to reset and to apply.
    touched: Vec<u32>,
}

impl Zeros {
    fn new(locals: usize) -> Self {
        Zeros {
            sets: Sets::unconsed(),
            base: Set::EMPTY,
            wrote: vec![0; locals],
            touched: Vec::new(),
        }
    }

    /// Starts carrying a block whose entry facts are `known`.
    fn enter(&mut self, known: Set) {
        for &l in &self.touched {
            self.wrote[l as usize] = 0;
        }
        self.touched.clear();
        self.base = known;
    }

    /// The carried block's facts so far, as a set: its entry set with each
    /// changed local inserted or removed, a path each.
    fn leave(&mut self) -> Set {
        let mut known = self.base;
        for &l in &self.touched {
            known = if self.wrote[l as usize] == 1 {
                self.sets.insert(known, l)
            } else {
                self.sets.remove(known, l)
            };
        }
        known
    }
}

/// What [`decide_block`] reads and writes of rule 11's facts as it walks
/// a block: [`Zeros`]' persistent sets, or a [`ZeroRow`].
trait ZeroFacts {
    fn has(&self, local: u32) -> bool;

    /// Records a write of `local`, of zero bits when `zero`.
    fn write(&mut self, local: u32, zero: bool);

    /// A pure push of zero bits; every other expression remains unknown.
    fn pushes(&self, ins: &Ins) -> bool {
        match ins {
            Ins::Op(I::LocalGet(l)) => self.has(*l),
            other => pushes_zero_constant(other),
        }
    }

    /// Carries the facts over one original instruction. A store's source
    /// is its physical predecessor, including at a control-flow target.
    fn after(&mut self, body: &[Ins], at: usize) {
        let Ins::Op(I::LocalSet(l) | I::LocalTee(l)) = &body[at] else {
            return;
        };
        let zero = at.checked_sub(1).is_some_and(|p| {
            self.pushes(&body[p]) || matches!(body[p], Ins::Op(I::LocalTee(t)) if self.has(t))
        });
        self.write(*l, zero);
    }
}

impl ZeroFacts for Zeros {
    fn has(&self, local: u32) -> bool {
        match self.wrote.get(local as usize) {
            Some(1) => true,
            Some(2) => false,
            _ => self.sets.contains(self.base, local),
        }
    }

    fn write(&mut self, local: u32, zero: bool) {
        let Some(slot) = self.wrote.get_mut(local as usize) else {
            return;
        };
        if *slot == 0 {
            self.touched.push(local);
        }
        *slot = if zero { 1 } else { 2 };
    }
}

/// The locals known zero at one point, a bit each ([`zero_rows`]).
struct ZeroRow(Vec<u64>);

impl ZeroFacts for ZeroRow {
    fn has(&self, local: u32) -> bool {
        let l = local as usize;
        self.0.get(l / 64).is_some_and(|w| w >> (l % 64) & 1 != 0)
    }

    fn write(&mut self, local: u32, zero: bool) {
        let l = local as usize;
        let Some(w) = self.0.get_mut(l / 64) else {
            return;
        };
        let bit = 1u64 << (l % 64);
        *w = if zero { *w | bit } else { *w & !bit };
    }
}

impl Drop for Zeros {
    fn drop(&mut self) {
        crate::work::zero_facts(self.sets.work());
    }
}

/// A constant push of zero bits.
fn pushes_zero_constant(ins: &Ins) -> bool {
    match ins {
        Ins::Op(I::I32Const(0) | I::I64Const(0)) => true,
        Ins::Op(I::F32Const(v)) => v.bits() == 0,
        Ins::Op(I::F64Const(v)) => v.bits() == 0,
        _ => false,
    }
}

/// Deletes only release arguments/calls and stores proved redundant on
/// every incoming path. Facts are dense rows ([`zero_rows`]) or, above
/// [`row_words`], persistent sets ([`Zeros`]) kept only at basic-block
/// entries; one working set carries facts through each block.
/// It calls `visit` at each block its fixed point visits, reads the body's
/// blocks from `cfg`, or makes them there, and empties `cfg` when it edits
/// the body.
pub fn zero_releases(f: &mut Func, cfg: &mut Option<Cfg>, visit: &mut dyn FnMut()) -> bool {
    let symbols = f.symbols.clone();
    let release_width = |ins: &Ins| {
        let Ins::Call(id, _) = ins else {
            return None;
        };
        match &*symbols.get(*id) {
            Sym::Helper(Helper::ReleaseRef | Helper::ReleaseKnown) => Some(1),
            Sym::Shim(_, false, width, false) => usize::try_from(*width).ok(),
            _ => None,
        }
    };
    // A store of zero is redundant in a local known zero, with or without a
    // release in the body.
    let stores_zero = |w: &[Ins]| {
        matches!(w[1], Ins::Op(I::LocalSet(_) | I::LocalTee(_))) && pushes_zero_constant(&w[0])
    };
    if !f.body.iter().any(|i| release_width(i).is_some()) && !f.body.windows(2).any(stores_zero) {
        return false;
    }
    if f.body.is_empty() {
        return false;
    }
    let Some(g) = Cfg::of(f, cfg) else {
        return false;
    };
    let n = f.params.len() + f.locals.len();
    let gone = if let Some(words) = row_words(g.starts.len(), n, f.body.len()) {
        zero_rows(f, g, words, &release_width, visit)
    } else {
        zero_fixpoint(f, g, &release_width, visit)
    };
    if !gone.iter().any(|g| *g) {
        return false;
    }
    *cfg = None;
    f.rewrite(Vec::new(), |_, at, ins, out| {
        out.extend((!gone[at]).then_some(ins));
    });
    true
}

/// [`zero_releases`]' decisions on dense rows of known-zero locals,
/// `words` u64 per block ([`row_words`]): [`zero_fixpoint`]'s worklist,
/// lowest block first, where a write sets or clears one bit and a meet
/// is `words` of `and` that changed the facts when it cleared a bit, not
/// a path of `log2 n` nodes. A body that only branches forward visits
/// each block once.
fn zero_rows(
    f: &Func,
    Cfg {
        edges,
        point_at,
        starts,
        ..
    }: &Cfg,
    words: usize,
    release_width: &dyn Fn(&Ins) -> Option<usize>,
    visit: &mut dyn FnMut(),
) -> Vec<bool> {
    let (len, blocks) = (f.body.len(), starts.len());
    let mut facts = vec![0u64; blocks * words];
    // Every local but a parameter starts zero.
    for l in f.params.len()..f.params.len() + f.locals.len() {
        facts[l / 64] |= 1 << (l % 64);
    }
    let mut reached = vec![false; blocks];
    reached[0] = true;
    let mut queued = reached.clone();
    let mut pending = BinaryHeap::from([Reverse(0)]);
    let mut row = ZeroRow(vec![0; words]);
    let mut work = 0;
    while let Some(Reverse(p)) = pending.pop() {
        visit();
        queued[p] = false;
        let end = starts.get(p + 1).copied().unwrap_or(len);
        row.0.copy_from_slice(&facts[p * words..][..words]);
        for at in starts[p]..end {
            row.after(&f.body, at);
        }
        edges[end - 1].each(end, |to| {
            let Some(&q) = point_at.get(to) else {
                return;
            };
            work += words;
            let into = &mut facts[q * words..][..words];
            let changed = if std::mem::replace(&mut reached[q], true) {
                let mut cut = false;
                for (x, &y) in into.iter_mut().zip(&row.0) {
                    cut |= *x & !y != 0;
                    *x &= y;
                }
                cut
            } else {
                into.copy_from_slice(&row.0);
                true
            };
            if changed && !queued[q] {
                queued[q] = true;
                pending.push(Reverse(q));
            }
        });
    }
    crate::work::zero_facts(work);
    let mut gone = vec![false; len];
    for p in (0..blocks).filter(|&p| reached[p]) {
        row.0.copy_from_slice(&facts[p * words..][..words]);
        let end = starts.get(p + 1).copied().unwrap_or(len);
        decide_block(f, starts[p]..end, &mut row, &mut gone, release_width);
    }
    gone
}

/// The words of a dense row of `locals` bits, when `rows` of them (a
/// pass's rows per block and per loop) take at most four words per
/// instruction of a body of `len`: storage and a pass's work linear in
/// the body, where persistent sets pay `log2 n` nodes per access. Above
/// it the persistent sets keep a huge body from holding `n²` facts.
fn row_words(rows: usize, locals: usize, len: usize) -> Option<usize> {
    let words = locals.div_ceil(64);
    (rows.checked_mul(words)? <= 4 * len).then_some(words)
}

/// A body's basic blocks and their edges ([`zero_edges`],
/// [`basic_blocks`]), made once per sweep of [`locals`] for Zero and
/// Live while neither rule has edited the body.
pub struct Cfg {
    edges: Vec<ZeroEdges>,
    point_at: Vec<usize>,
    starts: Vec<usize>,
    /// Every edge leads to a later block ([`forward_only`]).
    forward: bool,
}

impl Cfg {
    /// `f`'s blocks, from `cfg` or made there; `None` when its labels
    /// do not nest.
    fn of<'a>(f: &Func, cfg: &'a mut Option<Self>) -> Option<&'a Self> {
        if cfg.is_none() {
            let edges = zero_edges(&f.body, &f.labels)?;
            let (point_at, starts) = basic_blocks(&edges, f.body.len());
            let forward = forward_only(&edges, &point_at, &starts, f.body.len());
            *cfg = Some(Self {
                edges,
                point_at,
                starts,
                forward,
            });
        }
        cfg.as_ref()
    }
}

/// Whether every edge of a body's basic blocks leads to a later block, so
/// that blocks in order see each predecessor first.
fn forward_only(edges: &[ZeroEdges], point_at: &[usize], starts: &[usize], len: usize) -> bool {
    let mut forward = true;
    for p in 0..starts.len() {
        let end = starts.get(p + 1).copied().unwrap_or(len);
        edges[end - 1].each(end, |to| {
            if point_at.get(to).is_some_and(|&next| next <= p) {
                forward = false;
            }
        });
    }
    forward
}

/// [`zero_releases`]' decisions on persistent sets ([`Zeros`]), for a
/// body whose dense rows would not fit: the facts at each block's entry
/// to a fixed point, then the decisions.
///
/// The worklist hands out the lowest queued block first, as clang's
/// `ForwardDataflowWorklist` hands out blocks in reverse post-order.
/// Blocks are numbered in body order, where every edge but a loop's
/// backedge leads forward, so a loop settles before the blocks after it
/// are visited, and each of those is visited once, not once more per
/// round of the loops before it: `O(V log B)` heap steps for `V` visits.
fn zero_fixpoint(
    f: &Func,
    Cfg {
        edges,
        point_at,
        starts,
        ..
    }: &Cfg,
    release_width: &dyn Fn(&Ins) -> Option<usize>,
    visit: &mut dyn FnMut(),
) -> Vec<bool> {
    let n = f.params.len() + f.locals.len();
    let zeros = &mut Zeros::new(n);
    // Every local but a parameter starts zero: one set made in one pass.
    // cost: the same nonparameter scan; integer-range skipping is constant-time.
    let all: Vec<u32> = (0u32..=u32::MAX).take(n).skip(f.params.len()).collect();
    // `None`: not reached yet. A function without locals has only empty
    // sets but can still have removable releases.
    let mut facts: Vec<Option<Set>> = vec![None; starts.len()];
    facts[0] = Some(zeros.sets.of_sorted(&all));
    let mut pending = std::collections::BinaryHeap::from([std::cmp::Reverse(0)]);
    let mut queued = vec![false; starts.len()];
    queued[0] = true;
    while let Some(std::cmp::Reverse(point)) = pending.pop() {
        visit();
        queued[point] = false;
        let Some(known) = facts[point] else {
            continue;
        };
        let end = starts.get(point + 1).copied().unwrap_or(f.body.len());
        zeros.enter(known);
        for at in starts[point]..end {
            zeros.after(&f.body, at);
        }
        let mut out = None;
        edges[end - 1].each(end, |to| {
            let Some(&next) = point_at.get(to) else {
                return;
            };
            debug_assert_ne!(next, usize::MAX, "a block successor begins a block");
            let known = *out.get_or_insert_with(|| zeros.leave());
            // A meet keeps a subset of what it meets, so it changed the
            // facts exactly when it dropped a local: one size comparison,
            // with no hash-consing to make equal sets one node.
            let (meet, changed) = match facts[next] {
                None => (known, true),
                Some(before) => {
                    let meet = zeros.sets.intersection(before, known);
                    (meet, zeros.sets.len(meet) != zeros.sets.len(before))
                }
            };
            if changed {
                facts[next] = Some(meet);
                if !queued[next] {
                    pending.push(std::cmp::Reverse(next));
                    queued[next] = true;
                }
            }
        });
    }
    let mut gone = vec![false; f.body.len()];
    for (point, &start) in starts.iter().enumerate() {
        let Some(known) = facts[point] else {
            continue;
        };
        let end = starts.get(point + 1).copied().unwrap_or(f.body.len());
        zeros.enter(known);
        decide_block(f, start..end, zeros, &mut gone, release_width);
    }
    gone
}

/// Marks in `gone` the releases and stores of `block` that its entry
/// facts, entered in `zeros`, prove redundant, carrying the facts
/// through it ([`Zeros::leave`] makes its exit set).
fn decide_block(
    f: &Func,
    block: std::ops::Range<usize>,
    zeros: &mut impl ZeroFacts,
    gone: &mut [bool],
    release_width: &dyn Fn(&Ins) -> Option<usize>,
) {
    for at in block {
        let ins = &f.body[at];
        if let Some(n) = release_width(ins) {
            let mut args = Vec::new();
            for p in (0..at).rev() {
                if args.len() == n || !zeros.pushes(&f.body[p]) {
                    break;
                }
                args.push(p);
            }
            if args.len() == n {
                gone[at] = true;
                for p in args {
                    gone[p] = true;
                }
            }
        } else if let Ins::Op(I::If(wasm_encoder::BlockType::Empty)) = ins
            && let Some(p) = at.checked_sub(1)
            && matches!(f.body[p], Ins::Op(I::LocalGet(_)))
            && zeros.pushes(&f.body[p])
            && let Some(end) = block_end(&f.body, at)
        {
            // A guard on a local proved zero never runs its arm: a frame
            // slot's release where the slot holds nothing.
            gone[p] = true;
            gone[at..=end].fill(true);
        } else if let Ins::Op(I::LocalSet(l) | I::LocalTee(l)) = ins
            && zeros.has(*l)
            && at.checked_sub(1).is_some_and(|p| zeros.pushes(&f.body[p]))
        {
            gone[at] = true;
            if matches!(ins, Ins::Op(I::LocalSet(_))) {
                gone[at - 1] = true;
            }
        }
        // Replay original transfers after deciding from the incoming
        // facts; pending removals must not affect later decisions.
        zeros.after(&f.body, at);
    }
}

/// The basic blocks of a body whose control edges are `edges`: each
/// instruction's block, and each block's first instruction. A
/// terminator ends its block and every branch target starts one.
#[must_use]
pub fn basic_blocks(edges: &[ZeroEdges], len: usize) -> (Vec<usize>, Vec<usize>) {
    let mut point_at = vec![usize::MAX; len];
    if let Some(first) = point_at.first_mut() {
        *first = 0;
    }
    for (at, edge) in edges.iter().enumerate() {
        if !matches!(edge, ZeroEdges::Next) {
            if let Some(next) = point_at.get_mut(at + 1) {
                *next = 0;
            }
            edge.each(at + 1, |to| {
                if let Some(target) = point_at.get_mut(to) {
                    *target = 0;
                }
            });
        }
    }
    let mut starts = Vec::new();
    for (at, point) in point_at.iter_mut().enumerate() {
        if *point == 0 {
            *point = starts.len();
            starts.push(at);
        } else {
            *point = starts.len() - 1;
        }
    }
    (point_at, starts)
}

/// The locals live into and out of each basic block of a body, exactly,
/// in one pass with no round per level of loops ([`Live::solve`]). Each
/// block's set is a persistent set ([`live_set`]) that shares every
/// subtree its block leaves alone with the sets it was built from: `n`
/// locals live across `n` blocks take about `n log n` nodes, not `n²`
/// entries.
///
/// A block is summarised once, as the textbook `UEVar` and `VarKill` sets
/// are (Cooper and Torczon, "Engineering a Compiler", 8.6.1): the
/// first access of each local it touches, a read putting the local in
/// and a write taking it out. A visit then costs one path per local the
/// block touches, not one per access, and the pass never walks the
/// instructions again. Dead accesses come from each block's live-out
/// set and the next access in the block, as LLVM's `LiveVariables`
/// marks kills within a block. [`Live::dead_accesses`] and [`coalesce`] run the same
/// pass on dense bit rows ([`Rows`]) when they fit.
pub struct Live {
    edges: Vec<ZeroEdges>,
    point_at: Vec<usize>,
    pub starts: Vec<usize>,
    /// Every edge leads to a later block: the body has no loop.
    pub forward: bool,
    pub sets: Sets,
    #[cfg(feature = "testing")]
    pub into: Vec<Set>,
    /// What is live out of each block: the union of its successors'
    /// `into`.
    #[cfg(feature = "testing")]
    pub outs: Vec<Set>,
    /// The first access of each local block `p` touches, in
    /// `firsts[first[p]..first[p + 1]]`: the local, and whether it reads.
    first: Vec<usize>,
    firsts: Vec<(u32, bool)>,
}

impl Drop for Live {
    fn drop(&mut self) {
        crate::work::liveness(self.starts.len() + self.firsts.len() + self.sets.work());
    }
}

/// Where [`Live::solve`] keeps its sets, by slot: block `p`'s live-in
/// set in slot `p` and its live-out set in slot `B + p`, for `B` blocks,
/// then one per loop and one per loop exit ([`Forest::slots`]).
/// Persistent sets ([`Persistent`]) and dense bit rows ([`Rows`]) both
/// keep them, so one pass serves both.
trait Slots {
    /// The first `limit` locals in a but not b, in ascending order.
    fn difference(&mut self, a: usize, b: usize, out: &mut Vec<u32>, limit: usize);
    /// Adds slot `from`'s locals to slot `to`'s.
    fn union(&mut self, to: usize, from: usize);
    fn insert(&mut self, slot: usize, l: u32);
    fn remove(&mut self, slot: usize, l: u32);
    fn clear(&mut self, slot: usize);
    fn has(&self, slot: usize, l: u32) -> bool;
    /// Keeps in slot `to` only the locals slot `from` holds too.
    fn intersect(&mut self, to: usize, from: usize);
    /// Keeps in slot `to` only the locals slot `a` or slot `b` holds.
    fn intersect_union(&mut self, to: usize, a: usize, b: usize);
    /// Adds to slot `to` the locals of slot `a` that slot `b` lacks.
    fn union_minus(&mut self, to: usize, a: usize, b: usize);
}

/// Persistent sets in slots: their arena, and each slot's set.
struct Persistent {
    sets: Sets,
    slots: Vec<Set>,
}

impl Slots for Persistent {
    fn difference(&mut self, a: usize, b: usize, out: &mut Vec<u32>, limit: usize) {
        if limit == usize::MAX {
            self.sets.difference(self.slots[a], self.slots[b], out);
        } else {
            self.sets
                .difference_upto(self.slots[a], self.slots[b], out, limit);
        }
    }

    fn union(&mut self, to: usize, from: usize) {
        self.slots[to] = self.sets.union(self.slots[to], self.slots[from]);
    }

    fn insert(&mut self, slot: usize, l: u32) {
        self.slots[slot] = self.sets.insert(self.slots[slot], l);
    }

    fn remove(&mut self, slot: usize, l: u32) {
        self.slots[slot] = self.sets.remove(self.slots[slot], l);
    }

    fn clear(&mut self, slot: usize) {
        self.slots[slot] = Set::EMPTY;
    }

    fn has(&self, slot: usize, l: u32) -> bool {
        self.sets.contains(self.slots[slot], l)
    }

    fn intersect(&mut self, to: usize, from: usize) {
        self.slots[to] = self.sets.intersection(self.slots[to], self.slots[from]);
    }

    fn intersect_union(&mut self, to: usize, a: usize, b: usize) {
        let either = self.sets.union(self.slots[a], self.slots[b]);
        self.slots[to] = self.sets.intersection(self.slots[to], either);
    }

    fn union_minus(&mut self, to: usize, a: usize, b: usize) {
        let rest = self.sets.subtract(self.slots[a], self.slots[b]);
        self.slots[to] = self.sets.union(self.slots[to], rest);
    }
}

/// Dense bit rows in slots, `words` u64 each, as the live sets of
/// production allocators are bit rows: an operation costs `words` or one
/// word, with no allocation, where a persistent set pays a path of
/// `log2 n` nodes per access. [`row_words`] admits them when they take at
/// most four words per instruction of the body.
struct Rows {
    words: usize,
    bits: Vec<u64>,
    /// The words the operations touched.
    work: usize,
}

impl Rows {
    fn row(&mut self, slot: usize) -> &mut [u64] {
        self.work += self.words;
        &mut self.bits[slot * self.words..][..self.words]
    }

    fn word(&mut self, slot: usize, l: u32) -> (&mut u64, u64) {
        self.work += 1;
        (
            &mut self.bits[slot * self.words + l as usize / 64],
            1 << (l % 64),
        )
    }
}

impl Slots for Rows {
    fn difference(&mut self, a: usize, b: usize, out: &mut Vec<u32>, limit: usize) {
        // cost: one row scan plus one step per reported local.
        for (i, base) in (0..self.words).zip((0..=u32::MAX).step_by(64)) {
            if out.len() == limit {
                break;
            }
            self.work += 1;
            let mut bits = self.bits[a * self.words + i] & !self.bits[b * self.words + i];
            while bits != 0 && out.len() < limit {
                // The row has one bit per Wasm local, numbered by u32.
                out.push(base + bits.trailing_zeros());
                bits &= bits - 1;
            }
        }
    }

    fn union(&mut self, to: usize, from: usize) {
        let words = self.words;
        self.work += words;
        for i in 0..words {
            self.bits[to * words + i] |= self.bits[from * words + i];
        }
    }

    fn insert(&mut self, slot: usize, l: u32) {
        let (word, bit) = self.word(slot, l);
        *word |= bit;
    }

    fn remove(&mut self, slot: usize, l: u32) {
        let (word, bit) = self.word(slot, l);
        *word &= !bit;
    }

    fn clear(&mut self, slot: usize) {
        self.row(slot).fill(0);
    }

    fn has(&self, slot: usize, l: u32) -> bool {
        let l = l as usize;
        self.bits[slot * self.words + l / 64] >> (l % 64) & 1 != 0
    }

    fn intersect(&mut self, to: usize, from: usize) {
        let words = self.words;
        self.work += words;
        for i in 0..words {
            self.bits[to * words + i] &= self.bits[from * words + i];
        }
    }

    fn intersect_union(&mut self, to: usize, a: usize, b: usize) {
        let words = self.words;
        self.work += words;
        for i in 0..words {
            self.bits[to * words + i] &= self.bits[a * words + i] | self.bits[b * words + i];
        }
    }

    fn union_minus(&mut self, to: usize, a: usize, b: usize) {
        let words = self.words;
        self.work += words;
        for i in 0..words {
            self.bits[to * words + i] |= self.bits[a * words + i] & !self.bits[b * words + i];
        }
    }
}

/// No loop, in [`Forest`]'s tables.
const NO_LOOP: usize = usize::MAX;

/// The loops of a body's blocks ([`Live::forest`]): each a header and
/// its natural loop, the blocks that reach one of its backedges without
/// passing the header, nested as a forest; and their exits.
struct Forest {
    /// Each loop's header block, ascending. A loop's header comes after
    /// the headers of the loops around it, so a loop comes after them.
    headers: Vec<usize>,
    /// The innermost loop holding each block, or [`NO_LOOP`].
    loop_of: Vec<usize>,
    /// The loop around each loop, or [`NO_LOOP`].
    parent: Vec<usize>,
    /// The target block of each exit, an edge and a loop it leaves: by
    /// source block, then edge, then loop, innermost first
    /// ([`Forest::left`]).
    exits: Vec<usize>,
    /// Each loop's exits.
    of_loop: Vec<Vec<usize>>,
}

impl Forest {
    /// The slots [`Live::solve`] uses for a body of `blocks` blocks: a
    /// live-in and a live-out set per block, one set per loop and per
    /// exit, and what any header holds.
    fn slots(&self, blocks: usize) -> usize {
        2 * blocks + self.headers.len() + self.exits.len() + 1
    }

    /// The loop whose header step 2 measures block `b`'s paths from: its
    /// innermost loop, or for a header, the loop around the loop it heads.
    fn frame(&self, b: usize) -> usize {
        match self.loop_of[b] {
            k if k != NO_LOOP && self.headers[k] == b => self.parent[k],
            k => k,
        }
    }

    /// Calls `each` with each loop that holds block `q` and not block
    /// `b`, innermost first: the loops an edge from `q` to `b` leaves.
    /// A forward edge to a block measured from no loop, such as a
    /// suspension's `return` inside many loops, leaves none that matter:
    /// step 1 settled that block along forward edges, and so found what
    /// it holds at every header with a forward path to it. The walk climbs
    /// from both blocks' innermost loops to the loop holding both, the
    /// later loop first, as Cooper, Harvey and Kennedy's dominator
    /// `intersect` climbs: a loop comes after the loops around it, so the
    /// later of two is not around the other. The target's side climbs at
    /// most once, out of the loop it heads.
    fn left(&self, q: usize, b: usize, mut each: impl FnMut(usize)) {
        if b > q && self.frame(b) == NO_LOOP {
            return;
        }
        // [`NO_LOOP`] holds every loop, so it comes first.
        let (mut x, mut y) = (self.loop_of[q], self.loop_of[b]);
        while x != y {
            if x.wrapping_add(1) > y.wrapping_add(1) {
                each(x);
                x = self.parent[x];
            } else {
                y = self.parent[y];
            }
        }
    }
}

/// The root of `x`'s tree in a union-find of loops: the outermost loop
/// found so far that holds `x`, halving the path on the way.
fn loop_root(rep: &mut [usize], mut x: usize) -> usize {
    while rep[x] != x {
        rep[x] = rep[rep[x]];
        x = rep[x];
    }
    x
}

impl Live {
    #[cfg(feature = "testing")]
    pub fn new(f: &Func, sets: Sets) -> Option<Self> {
        let mut me = Self::blocks(f, None, sets)?;
        me.settle_with(f, || {});
        Some(me)
    }

    /// Expose every persistent set for the liveness reference tests.
    #[cfg(feature = "testing")]
    pub fn settle_with(&mut self, f: &Func, mut visit: impl FnMut()) {
        let forest = self.forest(f.body.len());
        let Persistent { sets, mut slots } = self.persistent(f.body.len(), &forest, &mut visit);
        self.sets = sets;
        self.outs = slots.split_off(self.starts.len());
        self.outs.truncate(self.starts.len());
        self.into = slots;
    }

    fn persistent(&mut self, len: usize, forest: &Forest, visit: &mut impl FnMut()) -> Persistent {
        let mut slots = Persistent {
            sets: std::mem::take(&mut self.sets),
            slots: vec![Set::EMPTY; forest.slots(self.starts.len())],
        };
        self.solve(len, forest, &mut slots, visit);
        slots
    }

    /// Both consumers use the same solved live-out slots. Dense storage
    /// and row scans are bounded by [`row_words`], otherwise share subtrees.
    fn with_slots<T>(&mut self, f: &Func, use_slots: impl FnOnce(&Self, &mut dyn Slots) -> T) -> T {
        let len = f.body.len();
        let forest = self.forest(len);
        let slots = forest.slots(self.starts.len());
        if let Some(words) = row_words(slots, f.params.len() + f.locals.len(), len) {
            let mut rows = Rows {
                words,
                bits: vec![0; slots * words],
                work: 0,
            };
            self.solve(len, &forest, &mut rows, &mut || {});
            let result = use_slots(self, &mut rows);
            crate::work::liveness(rows.work);
            result
        } else {
            let mut sets = self.persistent(len, &forest, &mut || {});
            let result = use_slots(self, &mut sets);
            self.sets = sets.sets;
            result
        }
    }

    /// The body's loops, found as Tarjan's reducibility test finds them
    /// ("Testing Flow Graph Reducibility", 1974; Havlak, "Nesting of
    /// Reducible and Irreducible Loops", 1997): headers innermost first,
    /// a backward search from each one's backedges that stops at its
    /// header and steps over each loop found already through a union-find
    /// of loops. Each block joins its innermost loop once, and each loop
    /// its parent once: `O(E α(B))` for `E` edges and `B` blocks.
    ///
    /// A backedge leads to a block no later than its source. Structured
    /// Wasm is reducible, and its only backedges are branches to a
    /// `loop`'s label, whose header holds the loop's first instruction.
    fn forest(&self, len: usize) -> Forest {
        let blocks = self.starts.len();
        if self.forward {
            return Forest {
                headers: Vec::new(),
                loop_of: vec![NO_LOOP; blocks],
                parent: Vec::new(),
                exits: Vec::new(),
                of_loop: Vec::new(),
            };
        }
        let (first, list) = self.predecessors(len);
        crate::work::liveness(list.len());
        let preds = |p: usize| &list[first[p]..first[p + 1]];
        let headers: Vec<usize> = (0..blocks)
            .filter(|&p| preds(p).iter().any(|&q| q >= p))
            .collect();
        let mut loop_of = vec![NO_LOOP; blocks];
        let mut parent = vec![NO_LOOP; headers.len()];
        let mut rep: Vec<usize> = (0..blocks).collect();
        let mut stack = Vec::new();
        for (k, &h) in headers.iter().enumerate().rev() {
            loop_of[h] = k;
            stack.extend(preds(h).iter().copied().filter(|&q| q >= h));
            while let Some(x) = stack.pop() {
                let x = loop_root(&mut rep, x);
                if x == h {
                    continue;
                }
                rep[x] = h;
                match loop_of[x] {
                    NO_LOOP => loop_of[x] = k,
                    inner => parent[inner] = k,
                }
                // A block's predecessors, or a loop's entries: its
                // header's predecessors but its backedges.
                stack.extend(preds(x).iter().copied().filter(|&q| q < x));
            }
        }
        let mut forest = Forest {
            of_loop: vec![Vec::new(); headers.len()],
            headers,
            loop_of,
            parent,
            exits: Vec::new(),
        };
        let (mut exits, mut of_loop) = (Vec::new(), std::mem::take(&mut forest.of_loop));
        for q in (0..blocks).filter(|&q| forest.loop_of[q] != NO_LOOP) {
            self.succs(q, len, |b| {
                forest.left(q, b, |k| {
                    of_loop[k].push(exits.len());
                    exits.push(b);
                });
            });
        }
        forest.exits = exits;
        forest.of_loop = of_loop;
        forest
    }

    /// The locals live into and out of each block, exactly, into
    /// `slots`, with each block visited at most three times, not once
    /// more per loop around it.
    ///
    /// A worklist fixed point (regalloc2's `compute_liveness`, a FIFO
    /// seeded in postorder) finds a local read at an outer loop's header
    /// live in an inner loop's blocks one level per round, so each level
    /// walks the inner body again (#2453). The pass here settles the
    /// headers first, outer loops first, as the loop-forest liveness of
    /// Brandner et al. does ("Computing Liveness Sets for SSA-Form
    /// Programs", INRIA RR-7503, 2011), and takes each header from its
    /// loop's exits, as elimination methods summarise a loop by its exits
    /// (Sharir, "Structural Analysis", 1980), so no walk of a loop's body
    /// repeats per loop around it (#2454):
    ///
    /// 1. One backward pass over the forward edges, blocks last to first,
    ///    so each block's successors are final when it is visited: what
    ///    is live along paths that take no backedge.
    /// 2. One forward pass over the blocks inside loops, first to last:
    ///    what every forward path from the header of a block's loop to the
    ///    block's end writes first, a must-write set met by intersection
    ///    as [`live_after`] carries it, of the locals step 1 found live
    ///    into some header, the only ones live into any. An edge out of
    ///    loops keeps that set for each loop it leaves, an outer loop's
    ///    being the inner one's and what every path from the outer header
    ///    to the inner header writes.
    /// 3. Each loop, outer first, visits its own blocks last to first,
    ///    every edge, and takes each inner loop's header as it passes it:
    ///    its step 1 set and, for each exit of the inner loop, what the
    ///    exit's target holds less the exit's must-write set. Each
    ///    block's successors are then final when it is visited.
    ///
    /// Exact: take a shortest path from the header `h` of a loop `L` to a
    /// read of a local that writes it nowhere first. Inside `L` it takes
    /// no backedge: one of `L` or of a loop inside `L` returns to a header
    /// the path passed. So either it stays inside `L`, and step 1 finds
    /// it, or it leaves `L` along an exit whose target holds the local,
    /// after a forward path that writes it nowhere, so the exit's set
    /// lacks it. Conversely an exit's set lacks only locals that some
    /// forward path from `h` leaves unwritten. An exit's target is
    /// settled before `h` is: it lies in a loop around `L`, whose visit
    /// took its blocks after `h` first and whose own header came earlier,
    /// or it is the header of a loop beside `L`, taken there too, or it
    /// lies outside every loop, which step 1 settled.
    ///
    /// Cost: three visits per block in a loop and one per other block, a
    /// step per edge, and a set per loop an edge leaves toward a block
    /// some loop's paths reach first ([`Forest::left`]): a branch out of
    /// `k` loops keeps `k` sets, and no block is visited once per loop
    /// around it.
    fn solve(&self, len: usize, forest: &Forest, slots: &mut impl Slots, visit: &mut impl FnMut()) {
        let blocks = self.starts.len();
        let firsts = |p: usize| &self.firsts[self.first[p]..self.first[p + 1]];
        // Block `p`'s live-out set, from its successors' live-in sets
        // (`back`: and its backedges'), and its live-in set from that.
        let settle = |slots: &mut _, p: usize, back: bool| {
            let slots: &mut _ = slots;
            Slots::clear(slots, blocks + p);
            self.succs(p, len, |q| {
                if back || q > p {
                    Slots::union(slots, blocks + p, q);
                }
            });
            Slots::clear(slots, p);
            Slots::union(slots, p, blocks + p);
            for &(l, reads) in firsts(p) {
                if reads {
                    Slots::insert(slots, p, l);
                } else {
                    Slots::remove(slots, p, l);
                }
            }
        };
        for p in (0..blocks).rev() {
            visit();
            settle(&mut *slots, p, false);
        }
        let Forest {
            headers,
            loop_of,
            parent,
            exits,
            of_loop,
            ..
        } = forest;
        if headers.is_empty() {
            return;
        }
        // Step 2's sets: a block's in its live-out slot, until step 3
        // settles it; what every path from the loop around a header to the
        // header writes, in the header's loop slot; and each exit's, in its
        // slot. They keep only the locals step 1 found live into some
        // header (`headed`), as only those are live into any header: a
        // shortest path from one to a read either takes no backedge or
        // first takes one to an outer header that holds the local.
        let entry = |k: usize| 2 * blocks + k;
        let exit = |e: usize| 2 * blocks + headers.len() + e;
        let headed = exit(exits.len());
        for &h in headers {
            slots.union(headed, h);
        }
        // Whether some forward path reaches a block from the header of its
        // loop, or a header from the header of the loop around it; and
        // whether one reaches each exit from its loop's header.
        let mut reached = vec![false; blocks];
        let mut open = vec![false; exits.len()];
        let mut e = 0;
        for q in (0..blocks).filter(|&q| loop_of[q] != NO_LOOP) {
            visit();
            let out = blocks + q;
            let from = headers[loop_of[q]] == q || reached[q];
            if headers[loop_of[q]] == q {
                slots.clear(out);
            }
            if from {
                for &(l, reads) in firsts(q) {
                    if !reads && slots.has(headed, l) {
                        slots.insert(out, l);
                    }
                }
            }
            self.succs(q, len, |b| {
                let (mut held, mut outer) = (from, NO_LOOP);
                forest.left(q, b, |k| {
                    if outer != NO_LOOP {
                        held &= reached[headers[outer]];
                    }
                    if held {
                        slots.clear(exit(e));
                        if outer == NO_LOOP {
                            slots.union(exit(e), out);
                        } else {
                            slots.union(exit(e), exit(e - 1));
                            slots.union(exit(e), entry(outer));
                        }
                    }
                    open[e] = held;
                    e += 1;
                    outer = k;
                });
                if b <= q || forest.frame(b) == NO_LOOP || !held {
                    return;
                }
                let to = match loop_of[b] {
                    k if headers[k] == b => entry(k),
                    _ => blocks + b,
                };
                // What every path from the frame's header writes: the last
                // exit's set and what reaching the loop it leaves writes.
                let (last, reach) = match outer {
                    NO_LOOP => (out, out),
                    k if reached[headers[k]] => (exit(e - 1), entry(k)),
                    _ => return,
                };
                if std::mem::replace(&mut reached[b], true) {
                    slots.intersect_union(to, last, reach);
                } else {
                    slots.clear(to);
                    slots.union(to, last);
                    slots.union(to, reach);
                }
            });
        }
        // Step 3's visits: each loop's own blocks and its inner loops'
        // headers, last to first.
        let mut visits = vec![Vec::new(); headers.len()];
        for p in (0..blocks).rev().filter(|&p| loop_of[p] != NO_LOOP) {
            let k = loop_of[p];
            visits[k].push(p);
            if headers[k] == p && parent[k] != NO_LOOP {
                visits[parent[k]].push(p);
            }
        }
        for (k, own) in visits.iter().enumerate() {
            for &p in own {
                let inner = loop_of[p];
                if inner == k {
                    visit();
                    settle(&mut *slots, p, true);
                    continue;
                }
                let mut grew = false;
                for &x in &of_loop[inner] {
                    if open[x] {
                        slots.union_minus(p, exits[x], exit(x));
                        grew = true;
                    }
                }
                // An exit's set lacks the locals no header holds, which
                // its target may hold.
                if grew {
                    slots.intersect(p, headed);
                }
            }
        }
        crate::work::liveness(exits.len() + blocks);
    }

    /// Calls `to` with each successor block of block `p`.
    fn succs(&self, p: usize, len: usize, mut to: impl FnMut(usize)) {
        let end = self.end(p, len);
        self.edges[end - 1].each(end, |at| {
            if let Some(&q) = self.point_at.get(at) {
                to(q);
            }
        });
    }

    /// Each block's predecessors: those of block `p` are
    /// `list[first[p]..first[p + 1]]`.
    fn predecessors(&self, len: usize) -> (Vec<usize>, Vec<usize>) {
        let blocks = self.starts.len();
        let mut first = vec![0usize; blocks + 1];
        for p in 0..blocks {
            self.succs(p, len, |q| first[q + 1] += 1);
        }
        for p in 0..blocks {
            first[p + 1] += first[p];
        }
        let mut list = vec![0usize; first[blocks]];
        let mut next = first.clone();
        for p in 0..blocks {
            self.succs(p, len, |q| {
                list[next[q]] = p;
                next[q] += 1;
            });
        }
        (first, list)
    }

    /// A body's basic blocks, with nothing live into any of them yet,
    /// their sets made in `sets`: hash-consed only for [`coalesce`],
    /// whose differences need one node per content, and an unconsed
    /// arena for passes that only ask membership and union. Each block's
    /// first accesses are found in one forward pass, a local's stamp
    /// telling whether this block met it already: `O(B + n)`.
    pub fn blocks(f: &Func, mut cfg: Option<Cfg>, sets: Sets) -> Option<Self> {
        let n = f.params.len() + f.locals.len();
        if n == 0 || f.body.is_empty() {
            return None;
        }
        Cfg::of(f, &mut cfg)?;
        let Cfg {
            edges,
            point_at,
            starts,
            forward,
        } = cfg?;
        let blocks = starts.len();
        let mut first = Vec::with_capacity(blocks + 1);
        let mut firsts = Vec::new();
        let mut met = vec![usize::MAX; n];
        for (at, ins) in f.body.iter().enumerate() {
            let p = point_at[at];
            if starts[p] == at {
                first.push(firsts.len());
            }
            let Ins::Op(I::LocalGet(l) | I::LocalSet(l) | I::LocalTee(l)) = ins else {
                continue;
            };
            if std::mem::replace(&mut met[*l as usize], p) != p {
                firsts.push((*l, matches!(ins, Ins::Op(I::LocalGet(_)))));
            }
        }
        first.push(firsts.len());
        Some(Self {
            edges,
            point_at,
            starts,
            forward,
            sets,
            #[cfg(feature = "testing")]
            into: Vec::new(),
            #[cfg(feature = "testing")]
            outs: Vec::new(),
            first,
            firsts,
        })
    }

    /// For each instruction of a body: a write that no read follows, or a
    /// read after which its local is dead. Walking each block back, a
    /// local's next access in the block answers, a stamp per local saying
    /// whether there is one; the block's live-out set answers only for
    /// its last access of each local: `O(B + a log n)` after the pass,
    /// for `a` first accesses, with no set made.
    ///
    /// The pass keeps dense rows ([`Rows`]) when they fit, and
    /// persistent sets above that.
    #[must_use]
    pub fn dead_accesses(f: &Func, cfg: Option<Cfg>) -> Option<Vec<bool>> {
        let mut me = Self::blocks(f, cfg, Sets::unconsed())?;
        Some(me.with_slots(f, |live, slots| live.dead(f, slots)))
    }

    fn dead(&self, f: &Func, slots: &dyn Slots) -> Vec<bool> {
        let body = &f.body;
        let blocks = self.starts.len();
        let mut dead = vec![false; body.len()];
        let n = f.params.len() + f.locals.len();
        // `later[l]`: the block whose walk met `l` already;
        // `next_writes[l]`: whether that next access writes it.
        let mut later = vec![usize::MAX; n];
        let mut next_writes = vec![false; n];
        for p in 0..self.starts.len() {
            for at in (self.starts[p]..self.end(p, body.len())).rev() {
                let (l, write) = match body[at] {
                    Ins::Op(I::LocalGet(l)) => (l, false),
                    Ins::Op(I::LocalSet(l) | I::LocalTee(l)) => (l, true),
                    _ => continue,
                };
                let i = l as usize;
                dead[at] = if later[i] == p {
                    next_writes[i]
                } else {
                    !slots.has(blocks + p, l)
                };
                later[i] = p;
                next_writes[i] = write;
            }
        }
        dead
    }

    fn end(&self, p: usize, len: usize) -> usize {
        self.starts.get(p + 1).copied().unwrap_or(len)
    }
}

/// The locals of suspending body `f` live just after its instruction at
/// `at`, ascending, where a `Save`, which returns at once, reads none:
/// what a run from there may read before it writes. `None` when the
/// body's branches are not analysed.
///
/// One query needs no live set per block. A local is live after `at`
/// exactly when some block reachable from there reads it first while
/// some path to that block leaves it unwritten. So one forward pass from
/// `at`, blocks in body order, carries what every path to a block wrote
/// (a must-write set, met by intersection), and a block's first reads
/// outside that set are live. Structured Wasm is reducible and every
/// edge but a loop's backedge leads forward, so a block's forward
/// predecessors are final when it is visited. A backedge to a loop
/// entered at its header after `at` brings nothing: the run through the
/// loop wrote at least what the header's entry facts hold, and a meet
/// with a superset changes nothing (a "fast" framework, Graham and
/// Wegman 1976: a loop's closure of a write-only transfer is the
/// identity). Only a loop holding `at` re-enters at its header with new
/// facts, what every path to its backedges wrote; it is walked once
/// more from its header, innermost first, each header once.
///
/// So the query costs one pass over the blocks after `at` and one per
/// loop holding `at`, with no depth factor for the loops after it, and
/// no set per block, which every block's sets ([`Live`]) build.
#[must_use]
pub fn live_after(f: &Func, at: usize) -> Option<Vec<u32>> {
    let edges = zero_edges(&f.body, &f.labels)?;
    let len = f.body.len();
    let (point_at, starts) = basic_blocks(&edges, len);
    let blocks = starts.len();
    let end = |p: usize| starts.get(p + 1).copied().unwrap_or(len);
    let mut sets = Sets::unconsed();
    let meet = |sets: &mut Sets, slot: &mut Option<Set>, w: Set| {
        *slot = Some(slot.map_or(w, |known| sets.intersection(known, w)));
    };
    let mut live = vec![false; f.params.len() + f.locals.len()];
    // What every path from the source to a block's entry wrote; `None`:
    // not reached from the source.
    let mut written: Vec<Option<Set>> = vec![None; blocks];
    // A loop holding the source: what every path to its backedges
    // wrote, by header block, and the headers still to walk from.
    let mut seeds: Vec<Option<Set>> = vec![None; blocks];
    let mut headers = std::collections::BinaryHeap::new();
    let mut work = 0;
    let mut source = Some((*point_at.get(at)?, at + 1, Set::EMPTY));
    while let Some((first, from, entry)) = source {
        written[first..].fill(None);
        written[first] = Some(entry);
        for p in first..blocks {
            let Some(mut w) = written[p] else {
                continue;
            };
            let start = if p == first { from } else { starts[p] };
            work += 1 + end(p) - start;
            for ins in &f.body[start..end(p)] {
                if let Ins::Op(I::LocalGet(l)) = *ins
                    && !live[l as usize]
                {
                    live[l as usize] = !sets.contains(w, l);
                } else if let Ins::Op(I::LocalSet(l) | I::LocalTee(l)) = *ins {
                    w = sets.insert(w, l);
                }
            }
            edges[end(p) - 1].each(end(p), |to| {
                let Some(&t) = point_at.get(to) else {
                    return; // The function's exit.
                };
                if t > p {
                    meet(&mut sets, &mut written[t], w);
                } else if t < first || (t == first && from != starts[first]) {
                    // A backedge of a loop holding the source.
                    if seeds[t].is_none() {
                        headers.push(t);
                    }
                    meet(&mut sets, &mut seeds[t], w);
                }
            });
        }
        // A pass from header `t` seeds only the loops around it, whose
        // headers come before it: the latest header first sees each of
        // its seeds final.
        source = headers
            .pop()
            .and_then(|t| seeds[t].map(|seed| (t, starts[t], seed)));
    }
    crate::work::liveness(work + sets.work());
    Some(
        (0u32..)
            .zip(live)
            .filter_map(|(l, x)| x.then_some(l))
            .collect(),
    )
}

/// How a local is defined at a position, for [`coalesce`]'s bundles: a
/// write, a copy of a local read at a position, or at the entry, a
/// parameter or the zero every other local starts with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Def {
    Write,
    Copy(u32, u32),
    Param,
    Zero,
}

/// A class of locals that share one: its first local, their type, the
/// pieces of its members' ranges from the scan's position on, in order,
/// its key in its type's pool while no piece holds the scan's position
/// (the next piece's start, or `u32::MAX` when none is left), and a stamp
/// that changes with each change of state, so a heap entry of an older
/// state is skipped when it comes up.
struct Class {
    local: u32,
    ty: crate::module::Val,
    pieces: BTreeMap<u32, u32>,
    pooled: Option<u32>,
    stamp: u32,
}

/// The classes, each type's pool of classes no piece holds at the scan's
/// position, by the start of their next piece, and the positions where a
/// class's state changes next.
struct Scan {
    classes: Vec<Class>,
    pools: BTreeMap<crate::module::Val, BTreeSet<(u32, usize)>>,
    events: BinaryHeap<Reverse<(u32, usize, u32)>>,
    steps: usize,
}

impl Scan {
    /// Brings class `c` to position `at`: drops its pieces that end
    /// before, pools it when no piece holds `at`, and queues its next
    /// change.
    fn refresh(&mut self, c: usize, at: u32) {
        self.steps += 1;
        let class = &mut self.classes[c];
        while class.pieces.first_key_value().is_some_and(|p| *p.1 < at) {
            class.pieces.pop_first();
        }
        let front = class.pieces.first_key_value().map(|(&s, &e)| (s, e));
        let key = match front {
            Some(p) if p.0 <= at => None,
            Some(p) => Some(p.0),
            None => Some(u32::MAX),
        };
        if class.pooled != key {
            let pool = self.pools.entry(class.ty).or_default();
            if let Some(old) = class.pooled {
                pool.remove(&(old, c));
            }
            if let Some(new) = key {
                pool.insert((new, c));
            }
            class.pooled = key;
        }
        class.stamp += 1;
        let next = match front {
            Some(p) if p.0 <= at => Some(p.1 + 1),
            Some(p) => Some(p.0),
            None => None,
        };
        if let Some(next) = next {
            self.events.push(Reverse((next, c, class.stamp)));
        }
    }

    /// Brings every class whose state changes at or before `at` to `at`.
    fn advance(&mut self, at: u32) {
        while let Some(&Reverse((when, c, stamp))) = self.events.peek()
            && when <= at
        {
            self.events.pop();
            if self.classes[c].stamp == stamp {
                self.refresh(c, at);
            }
        }
    }
}

/// Rule 14: locals of one type whose values are never live at once share
/// one local. Binaryen's `CoalesceLocals` decides this from a pairwise
/// interference matrix, which costs the square of the locals live at once;
/// this is the linear scan with lifetime holes of regalloc2 and of Traub,
/// Holloway and Smith ("Quality and Speed in Linear-scan Register
/// Allocation", 1998), which keeps the same gaps without the pairs.
///
/// Positions: 0 is the entry, where the parameters are written and every
/// other local holds zero, and instruction `at` is at `at + 1`. A local's
/// ranges cover each position where it is written or live just after.
/// One backward walk over the basic blocks ([`Live`]) builds them: a read
/// opens a range, a write closes it, and at a block's end the locals open
/// and not live after it may close (a hole), and those live after it and
/// not open open. A block's end closes at most as many holes as the block
/// has local accesses, since a range fits a hole only if it begins or ends
/// at an access inside it; what it leaves open stays open until a block
/// that pays for its hole or a write. So `m` values read past the `n` arms
/// of an else-if chain make holes only where an arm has accesses, not
/// `m n`, and a panic guard's arm with no access makes none.
/// Dense rows fit the linear budget of [`row_words`]. Above it the sets
/// are hash-consed persistent sets, so each difference costs the locals it finds.
///
/// Each range carries a value number ([`value_numbers`]): a copy's range
/// holds its source's value. Then, as regalloc2 does before it allocates,
/// copies join their two locals' bundles, the most repeated copy first,
/// when wherever the bundles' ranges overlap they hold one value, which
/// is Binaryen's rule that a copy does not interfere with its source:
/// the smaller bundle's ranges are probed in the larger's ordered map and
/// moved into it. Two parameters hold different values at the entry, so
/// they never join.
///
/// Last, bundles go in order of their first position, parameters first,
/// each into a class of its type whose pieces leave a hole holding all of
/// it, the one whose next piece starts soonest after it, else a class of
/// its own. A copy between two locals of one class then goes, a pair of a
/// multi-value copy too ([`same_local_copies`]). Existing self-copies go
/// even when every local keeps its original index.
///
/// The one probe is a priced limit (#2025): a bundle that fits only a
/// free class other than the one it probes opens a class, so 13 stage
/// baselines declare one or two locals more than the quadratic first fit
/// did, with no code bytes. An exact fit needs a probe per class. Putting
/// the bundles of several ranges in a sweep before those of one range, as
/// regalloc2 allocates by priority, left the stage baselines' locals equal
/// in total and made the 38 bench builds 8 bytes larger, so the order
/// stays by first position.
///
/// Cost, for a body of `B` instructions, `n` locals, `c` copies and `R`
/// ranges (at most the writes, the reads, `n`, and two per access a hole
/// is paid by): the liveness pass and the walk, `O((B + R) log n)`; a
/// probe of the smaller bundle per copy and each range moved `log R`
/// times, `O((c + R log R) log R)`; and a pool and heap step per piece,
/// `O(R log n)`.
pub fn coalesce(f: &mut Func) {
    if f.raw.is_some() {
        return;
    }
    let Some(mut live) = Live::blocks(f, None, Sets::default()) else {
        return;
    };
    let np = f.params.len();
    let n = np + f.locals.len();
    let body = &f.body;
    let len = body.len();
    // ruled out: a body past `u32::MAX` instructions or locals; Wasm
    // counts both in u32, so no function reaches here larger.
    let n32 = u32::try_from(n).expect("locals");
    let pos = |at: usize| u32::try_from(at + 1).expect("body");
    let sources = copy_sources(body, n);
    // Each copy's two locals, the copied one second.
    let mut copies: Vec<(u32, u32)> = Vec::new();
    for (at, ins) in body.iter().enumerate() {
        if let (Ins::Op(I::LocalSet(x) | I::LocalTee(x)), Some((y, _))) = (*ins, sources[at])
            && y != x
        {
            copies.push((x, y));
        }
    }
    // The ranges: each local's, and the end of the one open in the walk,
    // or `NONE`.
    let mut ranges: Vec<(u32, u32, u32)> = Vec::new();
    let mut open = vec![NONE; n];
    let mut found = Vec::new();
    live.with_slots(f, |live, slots| {
        // The open ranges' locals, in a spare live-in slot: those live, and those
        // not live whose hole no access paid for yet.
        let now = 0;
        slots.clear(now);
        for p in (0..live.starts.len()).rev() {
            let (start, end) = (live.starts[p], live.end(p, len));
            // What is open and not live after this block has a hole from here
            // back to where it is live again, as many of them as the block
            // has local accesses: a range that fits a hole begins or ends at
            // an access in it, so more holes than accesses hold no range. So
            // `m` values read past `n` arms of an else-if chain make no `m n`
            // holes, and a panic guard `if ... unreachable end` with no
            // access makes none. The others stay open, and an earlier block's
            // accesses may pay for theirs. What is live after it and not open
            // opens.
            let out = live.starts.len() + p;
            let accesses = body[start..end]
                .iter()
                .filter(|i| matches!(i, Ins::Op(I::LocalGet(_) | I::LocalSet(_) | I::LocalTee(_))))
                .count();
            found.clear();
            slots.difference(now, out, &mut found, accesses);
            for &x in &found {
                let e = std::mem::replace(&mut open[x as usize], NONE);
                ranges.push((x, pos(end), e));
                slots.remove(now, x);
            }
            found.clear();
            slots.difference(out, now, &mut found, usize::MAX);
            for &x in &found {
                open[x as usize] = pos(end - 1);
                slots.insert(now, x);
            }
            for at in (start..end).rev() {
                match body[at] {
                    Ins::Op(I::LocalGet(x)) => {
                        if open[x as usize] == NONE {
                            open[x as usize] = pos(at);
                        }
                        slots.insert(now, x);
                    }
                    Ins::Op(I::LocalSet(x) | I::LocalTee(x)) => {
                        slots.remove(now, x);
                        let e = std::mem::replace(&mut open[x as usize], NONE);
                        ranges.push((x, pos(at), if e == NONE { pos(at) } else { e }));
                    }
                    _ => {}
                }
            }
        }
    });
    // What is open at the entry holds a parameter or a zero there, and
    // a parameter is written there whether it is read or not.
    for (x, e) in (0..n32).zip(&open) {
        if *e != NONE || (x as usize) < np {
            ranges.push((x, 0, if *e == NONE { 0 } else { *e }));
        }
    }
    // Each local's ranges, by start, and its definitions: its writes, by
    // position and local, each with the local and get it copies when it
    // copies one, and its value at the entry, a parameter's or a zero.
    let mut occ: Vec<BTreeMap<u32, u32>> = vec![BTreeMap::new(); n];
    let mut defs: Vec<BTreeMap<(u32, u32), Def>> = vec![BTreeMap::new(); n];
    for &(x, s, e) in &ranges {
        occ[x as usize].insert(s, e);
        if s == 0 && x as usize >= np {
            defs[x as usize].insert((0, x), Def::Zero);
        }
    }
    // cost: the same parameter scan within the validated total-local range.
    for p in (0..n32).take(np) {
        defs[p as usize].insert((0, p), Def::Param);
    }
    for (at, ins) in body.iter().enumerate() {
        if let Ins::Op(I::LocalSet(x) | I::LocalTee(x)) = *ins {
            let def = match sources[at] {
                Some((y, get)) if y != x => Def::Copy(y, pos(get)),
                _ => Def::Write,
            };
            defs[x as usize].insert((pos(at), x), def);
        }
    }
    let mut steps = ranges.len() + defs.iter().map(BTreeMap::len).sum::<usize>();
    // Bundles, as regalloc2 makes them before it allocates: locals joined
    // by copies that never hold two values at once. Each local's bundle is
    // found through `root`; a bundle's ranges, merged where they overlap,
    // and its definitions are kept at its root.
    let mut root: Vec<u32> = (0..n32).collect();
    let mut members: Vec<Vec<u32>> = root.iter().map(|&x| vec![x]).collect();
    let ty = |l: usize| {
        if l < np {
            f.params[l]
        } else {
            f.locals[l - np]
        }
    };
    // Each copy once, the most repeated first, as Binaryen ranks them.
    copies.sort_stable();
    let mut ranked: Vec<(u32, u32, usize)> = Vec::new();
    for &(x, y) in &copies {
        match ranked.last_mut() {
            Some((a, b, k)) if (*a, *b) == (x, y) => *k += 1,
            _ => ranked.push((x, y, 1)),
        }
    }
    ranked.sort_stable_by_key(|&(.., k)| Reverse(k));
    let find = |root: &mut [u32], mut x: u32| {
        while root[x as usize] != x {
            let up = root[root[x as usize] as usize];
            root[x as usize] = up;
            x = up;
        }
        x
    };
    for &(x, y, _) in &ranked {
        let (a, b) = (find(&mut root, x), find(&mut root, y));
        if a == b || ty(x as usize) != ty(y as usize) {
            continue;
        }
        let size = |c: u32| occ[c as usize].len() + defs[c as usize].len();
        let (small, big) = if size(a) <= size(b) { (a, b) } else { (b, a) };
        // Two values live at once means one's definition lies where the
        // other is live (Chaitin; Budimlić et al., "Fast Copy Coalescing
        // and Live-Range Identification", 2002), so each side's
        // definitions are probed where the other is live: the small
        // side's by a lookup each, the big side's by a range query per
        // small range.
        let clash = |def: (u32, Def), other: u32, root: &mut [u32]| {
            let (at, kind) = def;
            match kind {
                Def::Param => true,
                Def::Zero => defs[other as usize]
                    .values()
                    .next()
                    .is_some_and(|d| *d == Def::Param),
                Def::Write => true,
                Def::Copy(src, get) => {
                    find(root, src) != other
                        || defs[other as usize]
                            .range((get + 1, 0)..(at, 0))
                            .next()
                            .is_some()
                }
            }
        };
        let mut apart = true;
        'probe: {
            for (&(at, _), &kind) in &defs[small as usize] {
                steps += 1;
                let live = occ[big as usize]
                    .range(..=at)
                    .next_back()
                    .is_some_and(|(_, &e)| e >= at);
                if live && clash((at, kind), big, &mut root) {
                    apart = false;
                    break 'probe;
                }
            }
            for (&s, &e) in &occ[small as usize] {
                for (&(at, _), &kind) in defs[big as usize].range((s, 0)..=(e, u32::MAX)) {
                    steps += 1;
                    if clash((at, kind), small, &mut root) {
                        apart = false;
                        break 'probe;
                    }
                }
            }
        }
        if !apart {
            continue;
        }
        let (si, bi) = (small as usize, big as usize);
        // Ranges that overlap become one.
        for (s, e) in std::mem::take(&mut occ[si]) {
            let theirs = &mut occ[bi];
            let (mut lo, mut hi) = (s, e);
            while let Some((&bs, &be)) = theirs.range(..=e).next_back()
                && be >= s
            {
                steps += 1;
                theirs.remove(&bs);
                (lo, hi) = (lo.min(bs), hi.max(be));
            }
            theirs.insert(lo, hi);
        }
        let moved = std::mem::take(&mut defs[si]);
        defs[bi].extend(moved);
        let moved = std::mem::take(&mut members[si]);
        members[bi].extend(moved);
        root[si] = big;
    }
    // The bundles, by their first position, parameters first.
    let mut order: Vec<u32> = (0..n32)
        .filter(|&x| root[x as usize] == x && !occ[x as usize].is_empty())
        .collect();
    order.sort_stable_by_key(|&x| occ[x as usize].first_key_value().map(|(&s, _)| s));
    let mut scan = Scan {
        classes: Vec::new(),
        pools: BTreeMap::new(),
        events: BinaryHeap::new(),
        steps,
    };
    let mut to: Vec<u32> = (0..n32).collect();
    for &b in &order {
        let bi = b as usize;
        let mine = &occ[bi];
        let (Some((&s, _)), Some((_, &e))) = (mine.first_key_value(), mine.last_key_value()) else {
            continue;
        };
        // A root's members hold the root itself.
        let local = members[bi].iter().copied().min().unwrap_or(b);
        let t = ty(local as usize);
        scan.advance(s);
        // A parameter keeps its own local; another bundle takes the class
        // whose next piece starts soonest after its last position, else,
        // as Traub et al.'s binpacking fills a lifetime hole, the free
        // class whose next piece starts latest when the bundle's ranges
        // fit between its pieces: one probe per range of the bundle.
        let found = if (local as usize) < np {
            None
        } else {
            scan.pools.get(&t).and_then(|pool| {
                if let Some(&(_, c)) = pool.range((e + 1, 0)..).next() {
                    return Some(c);
                }
                let &(_, c) = pool.last()?;
                let theirs = &scan.classes[c].pieces;
                scan.steps += mine.len();
                mine.iter()
                    .all(|(&s, &e)| theirs.range(..=e).next_back().is_none_or(|(_, &te)| te < s))
                    .then_some(c)
            })
        };
        let pieces = mine.iter().map(|(&start, &end)| (start, end));
        let c = if let Some(c) = found {
            scan.classes[c].pieces.extend(pieces);
            c
        } else {
            scan.classes.push(Class {
                local,
                ty: t,
                pieces: pieces.collect(),
                pooled: None,
                stamp: 0,
            });
            scan.classes.len() - 1
        };
        scan.steps += mine.len();
        scan.refresh(c, s);
        for &m in &members[bi] {
            to[m as usize] = scan.classes[c].local;
        }
    }
    crate::work::liveness(scan.steps);
    let renamed_any = to.iter().enumerate().any(|(x, t)| *t as usize != x);
    let self_copy = sources.iter().enumerate().any(|(at, source)| {
        matches!(body[at], Ins::Op(I::LocalSet(x) | I::LocalTee(x))
            if source.is_some_and(|(y, _)| x == y))
    });
    if !renamed_any && !self_copy {
        return;
    }
    let renamed: Vec<Ins> = body
        .iter()
        .map(|ins| match *ins {
            Ins::Op(I::LocalGet(l)) => Ins::Op(I::LocalGet(to[l as usize])),
            Ins::Op(I::LocalSet(l)) => Ins::Op(I::LocalSet(to[l as usize])),
            Ins::Op(I::LocalTee(l)) => Ins::Op(I::LocalTee(to[l as usize])),
            other => other,
        })
        .collect();
    let gone = if renamed_any {
        drop(sources);
        same_local_copies(&renamed, &copy_sources(&renamed, n))
    } else {
        same_local_copies(&renamed, &sources)
    };
    let mut origins = Remap::new(f.origins.as_deref());
    let mut out: Vec<Ins> = Vec::with_capacity(body.len());
    for (at, ins) in renamed.into_iter().enumerate() {
        if gone[at] {
            continue;
        }
        if let (Some(Ins::Op(I::LocalGet(a))), Ins::Op(I::LocalSet(b) | I::LocalTee(b))) =
            (out.last(), ins)
            && *a == b
        {
            if matches!(ins, Ins::Op(I::LocalSet(_))) {
                out.pop();
                origins.pop();
            }
            continue;
        }
        out.push(ins);
        origins.copy(at..at + 1);
    }
    f.body = out;
    origins.finish(f);
    if let Some(names) = &mut f.local_names {
        let mut merged = BTreeMap::new();
        for (l, name) in std::mem::take(names) {
            merged.entry(to[l as usize]).or_insert(name);
        }
        *names = merged;
    }
    renumber(f);
}

/// For each `local.set` or `local.tee`, the local whose value it writes
/// when a `local.get` pushed it, and that get's index: the get just
/// before it, or, for the `j`th set of a run of sets, the `j`th get back
/// from the end of the run of gets before them, a multi-value copy, so
/// long as no set of the run before it writes that local. One pass: each
/// run's sets stamp the locals they write with the run's start, so the
/// check is one probe, not a rescan of the run per set.
#[must_use]
pub fn copy_sources(body: &[Ins], locals: usize) -> Vec<Option<(u32, usize)>> {
    let mut out = vec![None; body.len()];
    // Where the run of gets, and of sets, ending at each index began.
    let mut gets_from = 0;
    let mut sets_from = 0;
    let mut stamp = vec![usize::MAX; locals];
    for (at, ins) in body.iter().enumerate() {
        let get = matches!(ins, Ins::Op(I::LocalGet(_)));
        let after_get = at > 0 && matches!(body[at - 1], Ins::Op(I::LocalGet(_)));
        let after_set = at > 0 && matches!(body[at - 1], Ins::Op(I::LocalSet(_)));
        if get && !after_get {
            gets_from = at;
        }
        let Ins::Op(I::LocalSet(x) | I::LocalTee(x)) = *ins else {
            continue;
        };
        let start = if after_set { sets_from } else { at };
        let gets_end = start;
        if let Some(first) = start.checked_sub(1 + at - start)
            && gets_end > 0
            && matches!(body[gets_end - 1], Ins::Op(I::LocalGet(_)))
            && gets_from <= first
            && let Ins::Op(I::LocalGet(y)) = body[first]
            && stamp[y as usize] != start
        {
            out[at] = Some((y, first));
        }
        if matches!(ins, Ins::Op(I::LocalSet(_))) {
            if !after_set {
                sets_from = at;
            }
            stamp[x as usize] = start;
        }
    }
    out
}

/// The pairs of multi-value copies `local.get a ...; ... local.set a`
/// whose two ends name one local and that no set of the run before writes
/// over: each such pair is a no-op, and taking both ends out leaves every
/// other pair matched. A self-copying tee loses only its write, keeping
/// the pushed value. One scan of [`copy_sources`]'s stamped metadata.
fn same_local_copies(body: &[Ins], sources: &[Option<(u32, usize)>]) -> Vec<bool> {
    let mut gone = vec![false; body.len()];
    // Reuse the linear stamped-copy walk, including its clobber check.
    // A tee loses only its write: the source value stays on the stack.
    for (at, source) in sources.iter().copied().enumerate() {
        if let Some((y, get)) = source
            && matches!(body[at], Ins::Op(I::LocalSet(x) | I::LocalTee(x)) if x == y)
        {
            gone[at] = true;
            if matches!(body[at], Ins::Op(I::LocalSet(_))) {
                gone[get] = true;
            }
        }
    }
    gone
}

/// Rules 12 and 13, from one backward liveness pass over the basic blocks
/// ([`Live::dead_accesses`], loop backedges included).
///
/// Rule 12 deletes a `local.set` or `local.tee` of a local that no path
/// reads before its next write, dropping a set's value, or the pure push
/// that made it. A zero left in a moved-from local stays exactly when
/// some path still releases it (the one exit, a loop's next drop, a
/// suspension's saved frame).
///
/// Rule 13 keeps a value on the stack. In `local.set t; R; local.get t`,
/// where that get is the first access of `t` after the set and `R` is a
/// straight-line run (panic guards `if ... unreachable end` included):
///
/// - when `t` is dead after the get, the pure push the set takes (the
///   one just before it, or its partner in a multi-value copy) moves to
///   the get, if `R` writes nothing it reads: rule 4 by liveness rather
///   than by counts; a `local.tee t` after a pure push goes the same
///   way, the get pushing that push again;
/// - otherwise, when `R` leaves the stack as it found it without
///   reaching below, the get goes and the value stays under `R`; the
///   set goes too when `t` is dead after the get, and becomes a tee
///   when it is not.
///
/// A rewrite's span is entered only at its write, its get is the write's
/// only reader, and nothing in it writes a moved push's local, so no
/// rewrite changes a liveness fact another one reads. A rewrite that
/// leaves its value under its run nests in or follows another such
/// rewrite, and holds both or neither end of a moved multi-value copy,
/// so each run keeps the stack level its rewrite needs.
///
/// The liveness pass runs once per call, not once per round: a round's
/// rewrites change liveness only inside their straight-line spans, so
/// [`live_once`] hands the next round its dead accesses for the new
/// body, as LLVM's `LiveIntervals::handleMove` and `LiveVariables`'
/// kill updates keep liveness across a local rewrite instead of solving
/// the function again.
pub fn live_rules(f: &mut Func, arity: &Arity, cfg: Option<Cfg>) -> bool {
    let Some(mut dead) = Live::dead_accesses(f, cfg) else {
        return false;
    };
    let mut any = false;
    let mut changed: Option<Vec<usize>> = None;
    loop {
        // A whole round, uncounted, to check the round over changed spans.
        #[cfg(debug_assertions)]
        let whole = changed.as_ref().map(|_| {
            crate::work::count_liveness(|| {
                let mut g = f.clone();
                let d = live_once(&mut g, arity, &dead, None).map(|r| r.0);
                (d, format!("{:?}", g.body))
            })
            .0
        });
        let round = live_once(f, arity, &dead, changed.as_deref());
        #[cfg(debug_assertions)]
        if round.is_none() {
            debug_assert!(
                whole.as_ref().is_none_or(|(d, _)| d.is_none()),
                "rule 13's round over the changed spans missed a rewrite"
            );
        }
        let Some((next, edits)) = round else {
            break;
        };
        #[cfg(debug_assertions)]
        debug_assert!(
            whole.is_none_or(|(d, b)| d.as_ref() == Some(&next) && b == format!("{:?}", f.body)),
            "rule 13's round over the changed spans differs from a whole round"
        );
        debug_assert!(
            Live::dead_accesses(f, None).is_none_or(|solved| solved == next),
            "rule 13's carried dead accesses differ from a new liveness pass"
        );
        dead = next;
        changed = Some(edits);
        any = true;
    }
    any
}

/// No row, in a `u32` table of [`live_once`].
const NONE: u32 = u32::MAX;

/// One round of rules 12 and 13 on the body whose dead accesses are
/// `dead`, as [`Live::dead_accesses`] gives them. When it rewrites the
/// body, gives the new body's dead accesses, with no liveness pass.
///
/// A rewrite moves liveness only inside its span: a removed pair's local
/// is dead between its set and its get, and nothing else changes, as a
/// set kills its local and the get was its first read. A moved push's
/// local `m` is read later, at the get, with no write of `m` between,
/// so in each maximal union of one local's move spans, every read of `m`
/// but the last is live after, and the last, a moved get, is dead
/// exactly when `m`'s last old access in the union was: what follows the
/// union is unchanged. Each access is walked in at most one union, and
/// the moves are sorted once: `O(B + M log M)` for `M` moves, no set.
///
/// `changed`, from the round before, lists in order the positions that
/// round touched: a new or rewritten instruction, the first one after a
/// removed run (the body's length for its end), and one whose dead flag
/// moved. A candidate reads only its window, from its push or the start
/// of its row of sets to one past its get, and the round's state changes
/// only where it accepts. So a candidate whose window holds no touched
/// position reads what it read last round, where it was refused, and a
/// refusal that came from the state names an accepted position in the
/// window: it is refused again without its walks. A dead write sits at a
/// touched position too, and the new body is copied in runs between the
/// edits. A nest of `N` pairs, peeled one per round, then costs `N`
/// rounds of a few array passes, not `N` rounds of every candidate's
/// walks and a per-instruction rebuild.
pub fn live_once(
    f: &mut Func,
    arity: &Arity,
    dead: &[bool],
    changed: Option<&[usize]>,
) -> Option<(Vec<bool>, Vec<usize>)> {
    crate::work::liveness(f.body.len());
    let body = &f.body;
    let mut origins = Remap::new(f.origins.as_deref());
    let mut out = Vec::with_capacity(body.len());
    let dead_write =
        |at: usize| matches!(body[at], Ins::Op(I::LocalSet(_) | I::LocalTee(_))) && dead[at];
    let mut gone = vec![false; body.len()];
    // `moved[j]`: the push a get takes the place of, or `NONE`. Words of
    // four bytes, as `next` is: a long body has a million rows.
    let mut moved = vec![NONE; body.len()];
    // The spans of the pairs that leave their value under their run, and
    // the pushes and sets between a moved push and its set in a
    // multi-value copy: a pair that keeps the stack level must not hold
    // only one end of such a copy.
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut in_copy = vec![false; body.len()];
    let mut teed = vec![false; body.len()];
    // `next[at]`: the next access of the local that `at` writes.
    let mut next = vec![NONE; body.len()];
    // `(m, p, j)`: the read of local `m` at `p` moves to `j`.
    let mut reads_moved: Vec<(u32, u32, usize)> = Vec::new();
    // The positions the rewrite edits, and the gets that take a push.
    let mut edits: Vec<usize> = Vec::new();
    let mut takers: Vec<usize> = Vec::new();
    let mut seen = vec![NONE; f.params.len() + f.locals.len()];
    for (at, ins) in body.iter().enumerate().rev() {
        if let Ins::Op(I::LocalSet(l) | I::LocalTee(l) | I::LocalGet(l)) = ins {
            next[at] = seen[*l as usize];
            seen[*l as usize] = u32::try_from(at).expect("body");
        }
    }
    // The start of the row of sets that ends at `k`, as `matching_push`
    // walks it.
    let mut row = 0;
    for k in 0..body.len() {
        let tee = match body[k] {
            Ins::Op(I::LocalSet(_)) => false,
            Ins::Op(I::LocalTee(_)) => true,
            _ => continue,
        };
        if tee || k == 0 || !matches!(body[k - 1], Ins::Op(I::LocalSet(_))) {
            row = k;
        }
        if dead[k] {
            continue;
        }
        while open.last().is_some_and(|&(_, e)| e < k) {
            open.pop();
        }
        let j = next[k];
        if j == NONE {
            continue;
        }
        let j = j as usize;
        if !matches!(body[j], Ins::Op(I::LocalGet(_))) {
            continue;
        }
        if let Some(changed) = changed {
            // The window's first position: the push a tee keeps, or the
            // first instruction `matching_push` reads.
            let lo = if tee {
                k.saturating_sub(1)
            } else {
                row.checked_sub(1 + (k - row))
                    .unwrap_or_else(|| row.saturating_sub(1))
            };
            let t = changed.partition_point(|&x| x < lo);
            if changed.get(t).is_none_or(|&x| x > j + 1) {
                continue;
            }
        }
        let last = dead[j];
        let Some(level) = single_use(body, k, j, arity, &f.symbols) else {
            continue;
        };
        if let Some(p) = if tee {
            k.checked_sub(1)
        } else {
            matching_push(body, k)
        } && last
            && pure_push(&body[p])
            && !gone[p]
            && moved[p] == NONE
            && open.last().is_none_or(|&(s, _)| s <= p)
            && !body[p + 1..j].iter().any(|i| clobbers(&body[p], i))
        {
            // A tee's push stays where it is, and the get reads it again.
            gone[p] = !tee;
            if !tee {
                edits.push(p);
            }
            moved[j] = u32::try_from(p).expect("body");
            edits.push(j);
            takers.push(j);
            if let Ins::Op(I::LocalGet(m)) = body[p] {
                reads_moved.push((m, moved[j], j));
            }
            in_copy[p + 1..k].fill(true);
        } else if level && !tee && !in_copy[k] && open.last().is_none_or(|&(_, e)| j <= e) {
            // The value stays under the run; a set read again later
            // becomes a tee, unless the get feeds a copy, which rule 13
            // moves instead.
            if !last && matches!(body.get(j + 1), Some(Ins::Op(I::LocalSet(_)))) {
                continue;
            }
            gone[j] = true;
            edits.push(j);
            open.push((k, j));
            if !last {
                teed[k] = true;
                edits.push(k);
                continue;
            }
        } else {
            continue;
        }
        gone[k] = true;
        edits.push(k);
    }
    // A dead write of the round before's body sits where it touched, as
    // the doc comment says; a whole round looks at every position.
    match changed {
        Some(changed) => edits.extend(
            changed
                .iter()
                .copied()
                .filter(|&at| at < body.len() && dead_write(at)),
        ),
        None => edits.extend((0..body.len()).filter(|&at| dead_write(at))),
    }
    if edits.is_empty() {
        return None;
    }
    edits.sort_stable();
    edits.dedup();
    // The dead accesses after the rewrites, by old position: a moved get
    // that reads no local is no access, and each union of one local's
    // move spans is settled as the doc comment says.
    let mut after = dead.to_vec();
    // The positions `after` may differ from `dead` at.
    let mut flipped: Vec<usize> = Vec::new();
    for &(_, _, j) in &reads_moved {
        after[j] = false;
        flipped.push(j);
    }
    for &at in &takers {
        if !matches!(body[moved[at] as usize], Ins::Op(I::LocalGet(_))) {
            after[at] = false;
            flipped.push(at);
        }
    }
    reads_moved.sort_stable();
    let mut i = 0;
    while i < reads_moved.len() {
        let (m, lo, mut hi) = reads_moved[i];
        i += 1;
        while let Some(&(n, p, j)) = reads_moved.get(i)
            && n == m
            && (p as usize) < hi
        {
            hi = hi.max(j);
            i += 1;
        }
        // `m`'s old accesses in the union are reads, as no move's span
        // writes its local.
        let mut last = dead[lo as usize];
        let mut r = lo;
        while r != NONE && (r as usize) < hi {
            last = dead[r as usize];
            after[r as usize] = false;
            flipped.push(r as usize);
            r = next[r as usize];
        }
        after[hi] = last;
        flipped.push(hi);
    }
    flipped.sort_stable();
    flipped.dedup();
    flipped.retain(|&at| after[at] != dead[at]);
    let mut dead_after = Vec::with_capacity(body.len());
    // The new positions the next round reads again, as the doc comment
    // says: `out.len()` stands for the body's end.
    let mut touched: Vec<usize> = Vec::new();
    let mut flips = flipped.iter().copied().peekable();
    let mut gap = false;
    let mut start = 0;
    for at in edits.iter().copied().chain(std::iter::once(body.len())) {
        // A run the round left alone is copied whole: its dead accesses
        // are `after`'s, as none of it is a dead write.
        let base = out.len();
        out.extend_from_slice(&body[start..at]);
        origins.copy(start..at);
        dead_after.extend_from_slice(&after[start..at]);
        if gap && at > start {
            touched.push(base);
            gap = false;
        }
        while let Some(x) = flips.next_if(|&x| x < at) {
            if x >= start {
                touched.push(base + x - start);
            }
        }
        start = at + 1;
        let Some(ins) = body.get(at) else {
            break;
        };
        if gone[at] {
            gap = true;
            continue;
        }
        dead_after.push(after[at] && !dead_write(at));
        if let (true, Ins::Op(I::LocalSet(t))) = (teed[at], ins) {
            out.push(Ins::Op(I::LocalTee(*t)));
            origins.copy(at..at + 1);
        } else if moved[at] != NONE {
            let p = moved[at] as usize;
            out.push(body[p]);
            let origin = origins
                .first(p..p + 1)
                .or_else(|| origins.first(at..at + 1));
            origins.repeat(origin, 1);
        } else if matches!(ins, Ins::Op(I::LocalTee(_))) {
            // A dead tee leaves its value; a dead set drops it, and rule
            // 15 takes back a pure push just before it.
            dead_after.pop();
            gap = true;
            continue;
        } else {
            out.push(Ins::Op(I::Drop));
            origins.copy(at..at + 1);
        }
        touched.push(out.len() - 1);
        gap = false;
    }
    if gap {
        touched.push(out.len());
    }
    touched.dedup();
    f.body = out;
    origins.finish(f);
    Some((dead_after, touched))
}

/// The pure push that the `local.set` at `k` takes its value from, when
/// a row of pure pushes and then a row of sets ends at `k`: the sets
/// take the pushes back in reverse, as a multi-value copy does.
fn matching_push(b: &[Ins], k: usize) -> Option<usize> {
    let mut i = k;
    while i > 0 && matches!(b[i - 1], Ins::Op(I::LocalSet(_))) {
        i -= 1;
    }
    let p = i.checked_sub(1 + (k - i))?;
    b[p..i].iter().all(pure_push).then_some(p)
}

/// Whether the read at `j` is in the same straight-line run as the write
/// at `k` (a panic guard counts as straight line), and if so, whether
/// the run between leaves the stack as it found it without reaching
/// below.
fn single_use(b: &[Ins], k: usize, j: usize, arity: &Arity, symbols: &Symbols) -> Option<bool> {
    // Bounds the scan, so the rule stays linear in the body.
    const REACH: usize = 128;
    if j - k > REACH {
        return None;
    }
    let (mut depth, mut low) = (0usize, false);
    let mut at = k + 1;
    while at < j {
        let i = &b[at];
        let (pops, pushes) = match i {
            Ins::Op(I::If(wasm_encoder::BlockType::Empty)) => {
                at = guard_end(b, at)?;
                (1, 0)
            }
            _ if ends_run(i) => return None,
            _ => effect(i, arity, symbols)?,
        };
        low |= pops > depth;
        depth = depth.saturating_sub(pops) + pushes;
        at += 1;
    }
    (at == j).then_some(depth == 0 && !low)
}

/// The `end` of the `if` at `at` when its one arm calls with constant
/// arguments and ends in `unreachable`, as a bounds or overflow check's
/// panic does: no local, branch or stack value of the code around it.
fn guard_end(b: &[Ins], at: usize) -> Option<usize> {
    for (j, i) in b.iter().enumerate().skip(at + 1) {
        match i {
            Ins::Op(I::End) => return matches!(b[j - 1], Ins::Op(I::Unreachable)).then_some(j),
            Ins::Op(I::Unreachable | I::I32Const(_) | I::I64Const(_))
            | Ins::Static(_)
            | Ins::Static64(_)
            | Ins::Call(_, _) => {}
            _ => return None,
        }
    }
    None
}

/// An instruction that pushes one value and has no other effect.
fn pure_push(i: &Ins) -> bool {
    matches!(
        i,
        Ins::Op(I::LocalGet(_) | I::I32Const(_) | I::I64Const(_) | I::F32Const(_) | I::F64Const(_))
            | Ins::GlobalGet(_)
            | Ins::Static(_)
            | Ins::Static64(_)
    )
}

/// Rule 4: moves each copy into a local read once to its read.
pub fn forward(f: &mut Func, np: u32) -> bool {
    forward_with(f, np, || {})
}

/// O(instructions + locals + globals): index uses once, carry the next
/// clobber/control edge while walking backwards, then compact once.
pub fn forward_with(f: &mut Func, np: u32, mut visit: impl FnMut()) -> bool {
    let end = f.body.len();
    if end < 2 {
        return false;
    }
    let (reads, writes) = counts_with(f, &mut visit);
    let mut read_at = vec![end; reads.len()];
    for (i, ins) in f.body.iter().enumerate() {
        visit();
        if let Ins::Op(I::LocalGet(local)) = ins {
            read_at[*local as usize] = i;
        }
    }
    // The prefix is still intact at each reverse step. Removing its last
    // push/set pair links the preceding position directly to the suffix.
    // The same links answer adjacency at a moved read across earlier holes.
    let mut next: Vec<_> = (1..=end).collect();
    let mut next_write = vec![end; reads.len()];
    let mut global_writes = hd_base::HashMap::default();
    let (mut call, mut boundary, mut hard_boundary, mut empty_block) = (end, end, end, end);
    let mut changed = false;
    for k in (0..end).rev() {
        visit();
        let p = f.body[k];
        if let Ins::Op(I::LocalSet(local) | I::LocalTee(local)) = p {
            next_write[local as usize] = k;
        }
        if let Ins::GlobalSet(global) = p {
            global_writes.insert(global, k);
        }
        if matches!(p, Ins::Call(_, _) | Ins::CallIndirect(_, _)) {
            call = k;
        }
        if ends_run(&p) {
            boundary = k;
            if matches!(p, Ins::Op(I::Block(wasm_encoder::BlockType::Empty))) {
                empty_block = k;
            } else {
                hard_boundary = k;
            }
        }
        let set = next[k];
        if set >= end {
            continue;
        }
        let Ins::Op(I::LocalSet(t)) = f.body[set] else {
            continue;
        };
        let pure = matches!(
            p,
            Ins::Op(
                I::LocalGet(_) | I::I32Const(_) | I::I64Const(_) | I::F32Const(_) | I::F64Const(_)
            ) | Ins::GlobalGet(_)
                | Ins::TableSlot(_)
                | Ins::Glue(_)
                | Ins::VTable(_)
                | Ins::Static(_)
                | Ins::Static64(_)
        );
        #[cfg(feature = "checked-report")]
        let pure = pure || matches!(p, Ins::Descriptor(..));
        if !pure || t < np || reads[t as usize] != 1 || writes[t as usize] != 1 {
            continue;
        }
        visit();
        let j = read_at[t as usize];
        if j <= set || j >= end {
            continue;
        }
        // Only an i32 literal may cross an empty block, and only to expose
        // a bulk-memory width. All other control edges remain barriers.
        let literal = matches!(p, Ins::Op(I::I32Const(_)) | Ins::Static(_));
        let stop = if literal { hard_boundary } else { boundary };
        if stop < j {
            continue;
        }
        let clobber = match p {
            Ins::Op(I::LocalGet(local)) => next_write[local as usize],
            Ins::GlobalGet(global) => global_writes.get(&global).copied().unwrap_or(end).min(call),
            _ => end,
        };
        if set < clobber && clobber < j {
            continue;
        }
        if literal && empty_block < j {
            let after = next[j];
            if after >= end
                || !matches!(
                    f.body[after],
                    Ins::Op(I::MemoryCopy { .. } | I::MemoryFill(_))
                )
            {
                continue;
            }
        }
        f.body[j] = p;
        if let Some(origins) = &mut f.origins {
            origins[j] = origins[k].or(origins[set]).or(origins[j]);
        }
        read_at[t as usize] = end;
        if let Ins::Op(I::LocalGet(local)) = p
            && reads[local as usize] == 1
        {
            read_at[local as usize] = j;
        }
        // This destination had exactly one write, which is now gone.
        next_write[t as usize] = end;
        let after = next[set];
        next[k] = usize::MAX;
        next[set] = usize::MAX;
        if k > 0 {
            next[k - 1] = after;
        }
        changed = true;
    }
    if !changed {
        return false;
    }
    f.rewrite(Vec::new(), |_, i, ins, out| {
        visit();
        out.extend((next[i] != usize::MAX).then_some(ins));
    });
    true
}

/// Rule 7: folds the constants of each window of instructions.
pub fn fold(f: &mut Func) -> bool {
    use wasm_encoder::BlockType;

    let mut origins = Remap::new(f.origins.as_deref());
    let b = std::mem::take(&mut f.body);
    let mut out: Vec<Ins> = Vec::with_capacity(b.len());
    let mut changed = false;
    let mut k = 0;
    // A nonzero `i32` constant, a number or an address inside its symbol.
    let nonzero = |i: Option<&Ins>| match i {
        Some(Ins::Op(I::I32Const(c))) => *c != 0,
        Some(Ins::Static(at)) => at.nonzero(),
        _ => false,
    };
    while k < b.len() {
        let from = k;
        let output_start = out.len();
        let at = |j: usize| b.get(k + j);
        // `c; local.tee t; i32.eqz; if ... end` of a nonzero `c`, with no
        // `else`: the test never holds.
        if let (
            Some(&c),
            Some(Ins::Op(I::LocalTee(t))),
            Some(Ins::Op(I::I32Eqz)),
            Some(Ins::Op(I::If(_))),
        ) = (at(0), at(1), at(2), at(3))
            && nonzero(Some(&c))
            && let Some(end) = block_end(&b, k + 3)
        {
            out.push(c);
            out.push(Ins::Op(I::LocalSet(*t)));
            k = end + 1;
            changed = true;
            origins.merged(from..k, out.len() - output_start);
            continue;
        }
        // `if (result i32) i32.const 1 else i32.const 0 end` is its test as
        // a `bool`: nothing after a comparison, which pushes 0 or 1, else
        // `x != 0`; with the constants the other way round, `i32.eqz`.
        // A tag test the emitter writes as a branch to two constant arms
        // (`a < b` on a generic `T`, `matches`-style) then computes its
        // value with no branch to mispredict: LLVM's `SimplifyCFG` folds
        // the two-entry phi to `select c, 1, 0` and `InstCombine` that to
        // `zext c`.
        if let (
            Some(Ins::Op(I::If(BlockType::Result(wasm_encoder::ValType::I32)))),
            Some(Ins::Op(I::I32Const(yes @ (0 | 1)))),
            Some(Ins::Op(I::Else)),
            Some(Ins::Op(I::I32Const(no @ (0 | 1)))),
            Some(Ins::Op(I::End)),
        ) = (at(0), at(1), at(2), at(3), at(4))
            && yes != no
        {
            if *yes == 0 {
                // An integer comparison's negation is its inverse
                // comparison (`InstCombine`'s `xor (icmp P), true` to
                // `icmp !P`); a float's is not, for NaN.
                match out.last_mut() {
                    Some(Ins::Op(op)) if let Some(inv) = inverse_compare(op) => *op = inv,
                    _ => out.push(Ins::Op(I::I32Eqz)),
                }
            } else if !matches!(out.last(), Some(Ins::Op(op)) if pushes_bool(op)) {
                out.extend([Ins::Op(I::I32Const(0)), Ins::Op(I::I32Ne)]);
            }
            k += 5;
            changed = true;
            origins.merged(from..k, out.len() - output_start);
            continue;
        }
        // `b != 0` of a `bool` `b` is `b` (`InstCombine`'s `icmp ne (zext
        // i1 b), 0` to `b`): left by the fold above once a local that held
        // the comparison is forwarded.
        if let (Some(Ins::Op(I::I32Const(0))), Some(Ins::Op(I::I32Ne))) = (at(0), at(1))
            && matches!(out.last(), Some(Ins::Op(op)) if pushes_bool(op))
        {
            k += 2;
            changed = true;
            origins.merged(from..k, out.len() - output_start);
            continue;
        }
        match (at(0), at(1), at(2), at(3)) {
            // Multiplication by one leaves the existing i32 on the stack.
            (Some(Ins::Op(I::I32Const(1))), Some(Ins::Op(I::I32Mul)), ..) => {
                k += 2;
                changed = true;
            }
            // A void block with no body, or only a branch to its own end,
            // leaves the stack alone. Reduce inside out in the same walk.
            (Some(Ins::Op(I::End)), ..)
                if matches!(out.last(), Some(Ins::Op(I::Block(BlockType::Empty))))
                    || matches!(
                        out.as_slice(),
                        [.., Ins::Op(I::Block(BlockType::Empty)), Ins::Op(I::Br(0))]
                    ) =>
            {
                if matches!(out.last(), Some(Ins::Op(I::Br(0)))) {
                    out.pop();
                    origins.pop();
                }
                out.pop();
                origins.pop();
                k += 1;
                changed = true;
                continue;
            }
            // Two constants joined by `+`, `-` or `*` are one constant
            // (`i32` wraps either way); an address and a number joined by
            // `+` or `-`, one address (`constant::Word::add`).
            (
                Some(Ins::Op(I::I32Const(a))),
                Some(Ins::Op(I::I32Const(b))),
                Some(Ins::Op(I::I32Mul)),
                _,
            ) => {
                out.push(Ins::Op(I::I32Const(a.wrapping_mul(*b))));
                k += 3;
                changed = true;
            }
            (Some(a), Some(b), Some(Ins::Op(op @ (I::I32Add | I::I32Sub))), _)
                if let (Some(a), Some(b)) = (Word::of(Some(a)), Word::of(Some(b)))
                    && let Some(c) = a.add(b, matches!(op, I::I32Sub)) =>
            {
                out.push(c.ins());
                k += 3;
                changed = true;
            }
            // Adding 0 goes, on either side.
            (Some(Ins::Op(I::I32Const(0))), Some(Ins::Op(I::I32Add)), ..) => {
                k += 2;
                changed = true;
            }
            (Some(Ins::Op(I::I32Const(0))), Some(v), Some(Ins::Op(I::I32Add)), _)
                if matches!(
                    v,
                    Ins::Op(
                        I::LocalGet(_)
                            | I::I32Const(_)
                            | I::I64Const(_)
                            | I::F32Const(_)
                            | I::F64Const(_)
                    ) | Ins::GlobalGet(_)
                ) =>
            {
                out.push(*v);
                k += 3;
                changed = true;
            }
            // `+ a ± b` is one addition, of `a ± b` (`i32` wraps either way).
            (
                Some(a),
                Some(Ins::Op(I::I32Add)),
                Some(b),
                Some(Ins::Op(op @ (I::I32Add | I::I32Sub))),
            ) if let (Some(a), Some(b)) = (Word::of(Some(a)), Word::of(Some(b)))
                && let Some(c) = a.add(b, matches!(op, I::I32Sub)) =>
            {
                out.extend([c.ins(), Ins::Op(I::I32Add)]);
                k += 4;
                changed = true;
            }
            (Some(Ins::Op(I::I32Const(0))), Some(Ins::Op(I::I32Eq)), ..) => {
                out.push(Ins::Op(I::I32Eqz));
                k += 2;
                changed = true;
            }
            // A test of `x != 0`, `x >u 0` or `!!x` is a test of `x`, and
            // so is its zero check.
            (
                Some(Ins::Op(I::I32Const(0))),
                Some(Ins::Op(I::I32Ne | I::I32GtU)),
                Some(Ins::Op(I::If(_) | I::BrIf(_) | I::I32Eqz)),
                _,
            )
            | (
                Some(Ins::Op(I::I32Eqz)),
                Some(Ins::Op(I::I32Eqz)),
                Some(Ins::Op(I::If(_) | I::BrIf(_) | I::I32Eqz)),
                _,
            ) => {
                k += 2;
                changed = true;
            }
            (
                Some(Ins::Op(I::I32Const(c))),
                Some(Ins::Op(op @ (I::I32DivU | I::I32RemU | I::I32Mul))),
                ..,
            ) if *c > 0
                && c.cast_unsigned().is_power_of_two()
                && (*c >= 64 || !matches!(op, I::I32Mul)) =>
            {
                let n = c.cast_unsigned().trailing_zeros().cast_signed();
                match op {
                    I::I32DivU => out.extend([Ins::Op(I::I32Const(n)), Ins::Op(I::I32ShrU)]),
                    I::I32RemU => out.extend([Ins::Op(I::I32Const(c - 1)), Ins::Op(I::I32And)]),
                    _ => out.extend([Ins::Op(I::I32Const(n)), Ins::Op(I::I32Shl)]),
                }
                k += 2;
                changed = true;
            }
            (Some(Ins::Op(I::I32Const(c))), Some(Ins::Op(I::I32Add)), Some(Ins::Op(load)), _)
                if *c >= 0 && is_load(load) =>
            {
                // cost: one checked offset calculation per candidate in the
                // existing window walk; a failed rewrite advances unchanged.
                if let Some(shifted) = with_offset(load, c.cast_unsigned()) {
                    out.push(Ins::Op(shifted));
                    k += 3;
                    changed = true;
                } else {
                    out.push(b[k]);
                    k += 1;
                }
            }
            _ => {
                out.push(b[k]);
                k += 1;
            }
        }
        origins.merged(from..k, out.len() - output_start);
    }
    f.body = out;
    origins.finish(f);
    changed
}

/// Rule 15 across sets: each `drop` takes back the inert instruction that
/// pushed its value earlier in its straight-line run ([`buried`]).
pub fn buried_drops(f: &mut Func, arity: &Arity) -> bool {
    buried::run(f, arity, || {})
}

/// Rule 15: each `drop` takes back what pushed its value while that has
/// no other effect, so a discarded read leaves no code.
pub fn drops(f: &mut Func) -> bool {
    let mut origins = Remap::new(f.origins.as_deref());
    let b = std::mem::take(&mut f.body);
    let mut out: Vec<Ins> = Vec::with_capacity(b.len());
    let mut changed = false;
    // The `end` of an `if` taken for a `drop`, which goes with it.
    let mut empty_end = None;
    for (k, ins) in b.iter().enumerate() {
        if empty_end == Some(k) {
            continue;
        }
        let end = matches!(ins, Ins::Op(I::If(wasm_encoder::BlockType::Empty)))
            .then_some(k + 1)
            .filter(|&e| matches!(b.get(e), Some(Ins::Op(I::End))));
        if end.is_some() {
            empty_end = end;
            changed = true;
        } else if !matches!(ins, Ins::Op(I::Drop)) {
            out.push(*ins);
            origins.copy(k..k + 1);
            continue;
        }
        // The values still to drop, the last one on top.
        let mut n = 1usize;
        while n > 0 {
            let Some(last) = out.last() else { break };
            let operands = match last {
                Ins::Op(I::I64MulWideU) => {
                    // As LLVM's overflow-result extraction, a discarded upper
                    // result leaves ordinary wrapping multiplication. cost:
                    // one replacement in this existing linear drop walk.
                    out.pop();
                    origins.pop();
                    out.push(Ins::Op(I::I64Mul));
                    origins.copy(k..k + 1);
                    n -= 1;
                    changed = true;
                    continue;
                }
                Ins::Op(I::LocalTee(t)) => {
                    let t = *t;
                    out.pop();
                    origins.pop();
                    out.push(Ins::Op(I::LocalSet(t)));
                    origins.copy(k..k + 1);
                    n -= 1;
                    changed = true;
                    break;
                }
                Ins::Op(i) => match pure_operands(i) {
                    Some(m) => m,
                    None => break,
                },
                Ins::Static(_)
                | Ins::Static64(_)
                | Ins::GlobalGet(_)
                | Ins::TableSlot(_)
                | Ins::Glue(_)
                | Ins::VTable(_) => 0,
                _ => break,
            };
            out.pop();
            origins.pop();
            n = n - 1 + operands;
            changed = true;
        }
        for _ in 0..n {
            out.push(Ins::Op(I::Drop));
            origins.copy(k..k + 1);
        }
    }
    f.body = out;
    origins.finish(f);
    changed
}

/// How many operands `i` takes when it pushes one value and does nothing
/// else (it cannot trap, a load aside, which rule 15 covers); `None` for
/// any other instruction.
fn pure_operands(i: &I) -> Option<usize> {
    let traps_or_writes = matches!(
        i,
        I::I32DivS
            | I::I32DivU
            | I::I32RemS
            | I::I32RemU
            | I::I64DivS
            | I::I64DivU
            | I::I64RemS
            | I::I64RemU
            | I::LocalTee(_)
            | I::MemoryGrow(_)
    );
    match op_effect(i)? {
        (pops, 1) if !traps_or_writes => Some(pops),
        _ => None,
    }
}

/// Rules 8 and 9 operate on straight-line stack effects. Schedule the
/// single-use locals first so the store walk sees the resulting stack order.
pub fn schedule(f: &mut Func, np: u32, arity: &Arity) -> bool {
    schedule_with(f, np, arity, || {})
}

pub fn schedule_with(f: &mut Func, np: u32, arity: &Arity, mut visit: impl FnMut()) -> bool {
    let locals = schedule_locals(f, np, arity, &mut visit);
    let stores = schedule_stores(f, arity, &mut visit);
    locals || stores
}

/// The last boundary at each still reachable depth of a straight-line run.
/// A multi-result instruction can skip depths, so store only the boundaries
/// that actually occurred. Each instruction adds at most one boundary.
#[derive(Default)]
struct StackStarts {
    depth: usize,
    starts: Vec<(usize, StackBoundary)>,
}

#[derive(Clone, Copy)]
struct StackBoundary {
    instruction: usize,
    /// Original position of the first instruction of the run. Only pure
    /// pushes move, so this remains the cut for earlier writes.
    before: usize,
}

impl StackStarts {
    fn advance(&mut self, i: usize, effect: Option<(usize, usize)>, visit: &mut impl FnMut()) {
        let Some((pops, pushes)) = effect else {
            self.depth = 0;
            self.starts.clear();
            return;
        };
        let below = self.depth.saturating_sub(pops);
        if pops > self.depth {
            self.starts.clear();
        }
        self.depth = below + pushes;
        while self
            .starts
            .last()
            .is_some_and(|&(d, _)| d > below || d == self.depth)
        {
            visit();
            self.starts.pop();
        }
        if pops == 0 && pushes != 0 {
            self.starts.push((
                below,
                StackBoundary {
                    instruction: i,
                    before: i,
                },
            ));
        }
    }

    fn single_result(&self) -> Option<StackBoundary> {
        let &(depth, start) = self.starts.last()?;
        (depth + 1 == self.depth).then_some(start)
    }

    fn moved_push(&mut self, at: usize, start: StackBoundary) {
        if let Some((_, boundary)) = self.starts.last_mut() {
            boundary.instruction = at;
        }
        self.starts.push((self.depth, start));
        self.depth += 1;
    }
}

/// Instruction indices stay stable until all edits are committed. The
/// sentinel is both the predecessor of the first and successor of the last.
struct ScheduleOrder {
    prev: Vec<usize>,
    next: Vec<usize>,
}

impl ScheduleOrder {
    fn new(n: usize, visit: &mut impl FnMut()) -> Self {
        let (prev, next) = (0..=n)
            .map(|i| {
                visit();
                (
                    i.checked_sub(1).unwrap_or(n),
                    if i == n { 0 } else { i + 1 },
                )
            })
            .unzip();
        Self { prev, next }
    }

    fn remove(&mut self, i: usize) {
        let (prev, next) = (self.prev[i], self.next[i]);
        self.next[prev] = next;
        self.prev[next] = prev;
    }

    fn move_before(&mut self, i: usize, before: usize) {
        self.remove(i);
        let prev = self.prev[before];
        self.prev[i] = prev;
        self.next[i] = before;
        self.next[prev] = i;
        self.prev[before] = i;
    }

    fn finish(self, f: &mut Func, visit: &mut impl FnMut()) {
        let n = f.body.len();
        let mut out = Vec::with_capacity(n);
        let mut origins = Remap::new(f.origins.as_deref());
        let mut i = self.next[n];
        while i != n {
            visit();
            out.push(f.body[i]);
            origins.copy(i..i + 1);
            i = self.next[i];
        }
        f.body = out;
        origins.finish(f);
    }
}

fn schedule_locals(f: &mut Func, np: u32, arity: &Arity, visit: &mut impl FnMut()) -> bool {
    let (reads, writes) = counts_with(f, visit);
    let n = f.body.len();
    let mut stack = StackStarts::default();
    let mut local_write = vec![None; reads.len()];
    let mut global_write = BTreeMap::new();
    let mut call = None;
    let mut order = None;
    let mut i = 0;
    while i < n {
        visit();
        if let [Ins::Op(I::LocalSet(a)), push, Ins::Op(I::LocalGet(g)), ..] = &f.body[i..]
            && a == g
            && *a >= np
            && reads[*a as usize] == 1
            && writes[*a as usize] == 1
            && let Some(start) = stack.single_result()
        {
            let last_write = match push {
                Ins::Op(I::LocalGet(l)) => Some(local_write[*l as usize]),
                Ins::GlobalGet(g) => Some(global_write.get(g).copied().max(call)),
                Ins::Op(I::I32Const(_) | I::I64Const(_)) | Ins::Static(_) | Ins::Static64(_) => {
                    Some(None)
                }
                _ => None,
            };
            if last_write.is_some_and(|last| last.is_none_or(|at| at < start.before)) {
                let order = order.get_or_insert_with(|| ScheduleOrder::new(n, visit));
                order.move_before(i + 1, start.instruction);
                order.remove(i);
                order.remove(i + 2);
                stack.moved_push(i + 1, start);
                i += 3;
                continue;
            }
        }
        if let Ins::Op(I::LocalSet(l) | I::LocalTee(l)) = f.body[i] {
            local_write[l as usize] = Some(i);
        } else if let Ins::GlobalSet(g) = f.body[i] {
            global_write.insert(g, i);
        } else if matches!(f.body[i], Ins::Call(_, _) | Ins::CallIndirect(_, _)) {
            call = Some(i);
        }
        stack.advance(i, effect(&f.body[i], arity, &f.symbols), visit);
        i += 1;
    }
    let Some(order) = order else {
        return false;
    };
    order.finish(f, visit);
    true
}

#[derive(Clone, Copy)]
struct StoreOffset {
    at: usize,
    addend: u32,
    parent: Option<usize>,
}

fn schedule_stores(f: &mut Func, arity: &Arity, visit: &mut impl FnMut()) -> bool {
    let mut depth = 0usize;
    let mut active = Vec::<(usize, usize)>::new();
    let mut offsets = Vec::<StoreOffset>::new();
    let mut order = None;
    for i in 0..f.body.len() {
        visit();
        let Some((pops, pushes)) = effect(&f.body[i], arity, &f.symbols) else {
            depth = 0;
            active.clear();
            continue;
        };
        // An offset candidate lives at the address's depth until the
        // first consumer reaches it. One intervening value above the
        // address makes that consumer eligible when it is a store.
        // Markers have distinct increasing stack depths. Only the top
        // value's marker can stand above the address marker, so a two-pop
        // instruction needs at most the last two markers.
        let address = if pops == 2 {
            active
                .iter()
                .rev()
                .take(2)
                .find_map(|&(d, id)| (d + 1 == depth).then_some(id))
        } else {
            None
        };
        // The top value's candidate: a load's address, or an addition's
        // right operand.
        let top = (pops > 0)
            .then(|| {
                active
                    .last()
                    .filter(|&&(d, _)| d == depth)
                    .map(|&(_, id)| id)
            })
            .flatten();
        let below = depth.saturating_sub(pops);
        while active.last().is_some_and(|&(d, _)| d > below) {
            visit();
            active.pop();
        }
        depth = below + pushes;
        if let (Some(Ins::Op(I::I32Const(c))), Ins::Op(I::I32Add)) =
            (i.checked_sub(1).and_then(|p| f.body.get(p)), f.body[i])
            && *c >= 0
        {
            active.push((depth, offsets.len()));
            offsets.push(StoreOffset {
                at: i - 1,
                addend: c.cast_unsigned(),
                parent: address,
            });
        } else if let Ins::Op(mut op) = f.body[i]
            && with_offset(&op, 0).is_some()
        {
            let mut address = if is_load(&op) { top } else { address };
            while let Some(id) = address {
                visit();
                let StoreOffset { at, addend, parent } = offsets[id];
                let Some(store) = with_offset(&op, addend) else {
                    break;
                };
                op = store;
                let order = order.get_or_insert_with(|| ScheduleOrder::new(f.body.len(), visit));
                order.remove(at);
                order.remove(at + 1);
                if let Some(origins) = &mut f.origins {
                    origins[i] = origins[at].or(origins[at + 1]).or(origins[i]);
                }
                address = parent;
            }
            f.body[i] = Ins::Op(op);
        } else if matches!(f.body[i], Ins::Op(I::I32Add))
            && let Some(id) = address.or(top)
        {
            // `x + c + y` is `x + y + c`: the constant goes on to the load
            // or store of the sum.
            active.push((depth, id));
        }
    }
    let Some(order) = order else {
        return false;
    };
    order.finish(f, visit);
    true
}

/// What straight-line instruction `i` pops and pushes; `None` for control
/// and for anything this table does not know.
fn effect(i: &Ins, arity: &Arity, symbols: &Symbols) -> Option<(usize, usize)> {
    Some(match i {
        Ins::GlobalGet(_) | Ins::TableSlot(_) | Ins::Glue(_) | Ins::VTable(_) => (0, 1),
        Ins::Descriptor(..) | Ins::Static(_) | Ins::Static64(_) => (0, 1),
        Ins::GlobalSet(_) => (1, 0),
        Ins::Call(id, _) => match &*symbols.get(*id) {
            Sym::Import(im) => (im.params.len(), im.results.len()),
            _ => (*arity.get(id.idx())?)?,
        },
        Ins::CallIndirect(id, _) => {
            let signature = symbols.signature(*id);
            (signature.0.len() + 1, signature.1.len())
        }
        Ins::Op(op) => op_effect(op)?,
        _ => return None,
    })
}

/// What plain instruction `op` pops and pushes; `None` for control and
/// for anything this table does not know.
pub(crate) fn op_effect(op: &I) -> Option<(usize, usize)> {
    Some(match op {
        I::LocalGet(_) | I::I32Const(_) | I::I64Const(_) | I::F32Const(_) | I::F64Const(_) => {
            (0, 1)
        }
        I::LocalTee(_) => (1, 1),
        I::LocalSet(_) | I::Drop => (1, 0),
        I::Select => (3, 1),
        I::I32Eqz
        | I::I64Eqz
        | I::I32WrapI64
        | I::I64ExtendI32S
        | I::I64ExtendI32U
        | I::I32Clz
        | I::I64Clz
        | I::I32Ctz
        | I::I64Ctz
        | I::I32Popcnt
        | I::I64Popcnt
        | I::I32Extend8S
        | I::I32Extend16S
        | I::I32ReinterpretF32
        | I::I64ReinterpretF64
        | I::F32ReinterpretI32
        | I::F64ReinterpretI64
        | I::I32TruncSatF32S
        | I::I32TruncSatF32U
        | I::I32TruncSatF64S
        | I::I32TruncSatF64U
        | I::I64TruncSatF32S
        | I::I64TruncSatF32U
        | I::I64TruncSatF64S
        | I::I64TruncSatF64U
        | I::F32ConvertI32S
        | I::F32ConvertI32U
        | I::F32ConvertI64S
        | I::F32ConvertI64U
        | I::F64ConvertI32S
        | I::F64ConvertI32U
        | I::F64ConvertI64S
        | I::F64ConvertI64U
        | I::F32DemoteF64
        | I::F64PromoteF32
        | I::F32Neg
        | I::F64Neg
        | I::F32Abs
        | I::F64Abs
        | I::F32Trunc
        | I::F64Trunc
        | I::F32Floor
        | I::F64Floor
        | I::F32Ceil
        | I::F64Ceil
        | I::F32Nearest
        | I::F64Nearest
        | I::F32Sqrt
        | I::F64Sqrt
        | I::MemoryGrow(_) => (1, 1),
        I::I64MulWideU => (2, 2),
        I::MemorySize(_) => (0, 1),
        I::MemoryCopy { .. } | I::MemoryFill(_) => (3, 0),
        I::I32Add
        | I::I32Sub
        | I::I32Mul
        | I::I32And
        | I::I32Or
        | I::I32Xor
        | I::I32Shl
        | I::I32ShrU
        | I::I32ShrS
        | I::I32Rotl
        | I::I32Rotr
        | I::I32Eq
        | I::I32Ne
        | I::I32LtU
        | I::I32LtS
        | I::I32GtU
        | I::I32GtS
        | I::I32LeU
        | I::I32LeS
        | I::I32GeU
        | I::I32GeS
        | I::I64Add
        | I::I64Sub
        | I::I64Mul
        | I::I64And
        | I::I64Or
        | I::I64Xor
        | I::I64Shl
        | I::I64ShrU
        | I::I64ShrS
        | I::I64Rotl
        | I::I64Rotr
        | I::I64Eq
        | I::I64Ne
        | I::I64LtU
        | I::I64LtS
        | I::I64GtU
        | I::I64GtS
        | I::I64LeU
        | I::I64LeS
        | I::I64GeU
        | I::I64GeS
        | I::I32DivS
        | I::I32DivU
        | I::I32RemS
        | I::I32RemU
        | I::I64DivS
        | I::I64DivU
        | I::I64RemS
        | I::I64RemU
        | I::F32Add
        | I::F32Sub
        | I::F32Mul
        | I::F32Div
        | I::F32Copysign
        | I::F32Eq
        | I::F32Ne
        | I::F32Lt
        | I::F32Gt
        | I::F32Le
        | I::F32Ge
        | I::F64Add
        | I::F64Sub
        | I::F64Mul
        | I::F64Div
        | I::F64Copysign
        | I::F64Eq
        | I::F64Ne
        | I::F64Lt
        | I::F64Gt
        | I::F64Le
        | I::F64Ge => (2, 1),
        other if is_load(other) => (1, 1),
        other if with_offset(other, 0).is_some() => (2, 0),
        _ => return None,
    })
}

/// Whether `op` pushes an `i32` that is 0 or 1: a comparison or a zero
/// check.
fn pushes_bool(op: &I) -> bool {
    matches!(
        op,
        I::I32Eqz
            | I::I32Eq
            | I::I32Ne
            | I::I32LtS
            | I::I32LtU
            | I::I32GtS
            | I::I32GtU
            | I::I32LeS
            | I::I32LeU
            | I::I32GeS
            | I::I32GeU
            | I::I64Eqz
            | I::I64Eq
            | I::I64Ne
            | I::I64LtS
            | I::I64LtU
            | I::I64GtS
            | I::I64GtU
            | I::I64LeS
            | I::I64LeU
            | I::I64GeS
            | I::I64GeU
            | I::F32Eq
            | I::F32Ne
            | I::F32Lt
            | I::F32Gt
            | I::F32Le
            | I::F32Ge
            | I::F64Eq
            | I::F64Ne
            | I::F64Lt
            | I::F64Gt
            | I::F64Le
            | I::F64Ge
    )
}

/// The `end` of the block that instruction `at` of `b` opens, when it has
/// no `else`.
fn block_end(b: &[Ins], at: usize) -> Option<usize> {
    let mut d = 0u32;
    for (k, i) in b.iter().enumerate().skip(at) {
        match i {
            Ins::Op(I::Block(_) | I::Loop(_) | I::If(_)) => d += 1,
            Ins::Op(I::Else) if d == 1 => return None,
            Ins::Op(I::End) => {
                d -= 1;
                if d == 0 {
                    return Some(k);
                }
            }
            _ => {}
        }
    }
    None
}

/// Rule 17: each `br` to the function's exit block, after the sets of the
/// locals the exit pushes, returns those values from the stack.
pub fn exits(f: &mut Func) -> bool {
    let b = &f.body;
    let Some(end) = b
        .iter()
        .rposition(|i| !matches!(i, Ins::Op(I::LocalGet(_))))
    else {
        return false;
    };
    if !matches!(b[end], Ins::Op(I::End)) {
        return false;
    }
    let rets: Vec<u32> = b[end + 1..]
        .iter()
        .filter_map(|i| match i {
            Ins::Op(I::LocalGet(l)) => Some(*l),
            _ => None,
        })
        .collect();
    let mut distinct = rets.clone();
    distinct.sort_stable();
    distinct.dedup();
    if distinct.len() != rets.len() {
        return false;
    }
    let mut depth = 0u32;
    let mut open = None;
    for at in (0..end).rev() {
        match b[at] {
            Ins::Op(I::End) => depth += 1,
            Ins::Op(I::Block(_) | I::Loop(_) | I::If(_)) if depth > 0 => depth -= 1,
            Ins::Op(I::Block(wasm_encoder::BlockType::Empty)) => {
                open = Some(at);
                break;
            }
            Ins::Op(I::Block(_) | I::Loop(_) | I::If(_)) => return false,
            _ => {}
        }
    }
    let Some(open) = open else {
        return false;
    };
    let n = rets.len();
    let mut gone = vec![false; b.len()];
    let mut returns = Vec::new();
    let mut depth = 0u32;
    for at in open + 1..end {
        match b[at] {
            Ins::Op(I::Block(_) | I::Loop(_) | I::If(_)) => depth += 1,
            Ins::Op(I::End) => depth -= 1,
            Ins::Op(I::Br(d))
                if d == depth
                    && at >= n
                    && (0..n).all(|j| {
                        !gone[at - 1 - j]
                            && matches!(b[at - 1 - j], Ins::Op(I::LocalSet(l)) if l == rets[j])
                    }) =>
            {
                gone[at - n..at].fill(true);
                returns.push(at);
            }
            _ => {}
        }
    }
    if returns.is_empty() {
        return false;
    }
    f.rewrite(Vec::new(), |_, at, ins, out| {
        if !gone[at] {
            let ret = returns.binary_search(&at).is_ok();
            out.push(if ret { Ins::Op(I::Return) } else { ins });
        }
    });
    true
}

/// Whether memory instruction `i` loads.
fn is_load(i: &I) -> bool {
    matches!(
        i,
        I::I32Load(_)
            | I::I64Load(_)
            | I::F32Load(_)
            | I::F64Load(_)
            | I::I32Load8S(_)
            | I::I32Load8U(_)
            | I::I32Load16S(_)
            | I::I32Load16U(_)
    )
}

/// Load or store `i` with `by` more on its offset; `None` for any other
/// instruction, or an offset past 32 bits.
fn with_offset(i: &I, by: u32) -> Option<I> {
    let bump = |m: &wasm_encoder::MemArg| {
        let offset = m
            .offset
            .checked_add(u64::from(by))
            .filter(|o| u32::try_from(*o).is_ok())?;
        Some(wasm_encoder::MemArg { offset, ..*m })
    };
    Some(match i {
        I::I32Load(m) => I::I32Load(bump(m)?),
        I::I64Load(m) => I::I64Load(bump(m)?),
        I::F32Load(m) => I::F32Load(bump(m)?),
        I::F64Load(m) => I::F64Load(bump(m)?),
        I::I32Load8S(m) => I::I32Load8S(bump(m)?),
        I::I32Load8U(m) => I::I32Load8U(bump(m)?),
        I::I32Load16S(m) => I::I32Load16S(bump(m)?),
        I::I32Load16U(m) => I::I32Load16U(bump(m)?),
        I::I32Store(m) => I::I32Store(bump(m)?),
        I::I64Store(m) => I::I64Store(bump(m)?),
        I::F32Store(m) => I::F32Store(bump(m)?),
        I::F64Store(m) => I::F64Store(bump(m)?),
        I::I32Store8(m) => I::I32Store8(bump(m)?),
        I::I32Store16(m) => I::I32Store16(bump(m)?),
        _ => return None,
    })
}

/// Remove control instructions that only fall through (rule 18), then unused void
/// labels, after the passes that can empty their bodies. A direct
/// stack-polymorphic instruction keeps its validation boundary. The walks
/// cost O(N + T) for N instructions and T branch-table targets.
pub fn blocks(f: &mut Func, arity: &Arity) -> bool {
    blocks_with(f, arity, || {})
}

/// One open label of [`no_op_controls`]: the operand height under it, the
/// values its end leaves, what opened it, and whether the code after the
/// last stack-polymorphic instruction in it is unreachable.
struct HeightFrame {
    base: usize,
    results: usize,
    opener: LabelKind,
    incoming: bool,
    unreachable: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LabelKind {
    Block,
    Loop,
    If,
}

/// Rule 18: control instructions that only fall through.
///
/// A `br 0` straight before the `end` or `else` of a block or an `if`
/// jumps where falling through goes. It goes when the stack holds no more
/// than the label's values there: exactly them in reachable code, and in
/// unreachable code the polymorphic stack supplies the rest. A `br 0` that
/// discards values under them, and a loop's back edge, stay. An `else`
/// straight before the `end` of a void `if` goes too.
///
/// A jump past consecutive void Ends also falls through if no other
/// edge enters those blocks' continuations. Keep joins in place so the
/// fallthrough arm of a diamond stays first. The End runs are disjoint.
///
/// One forward walk, O(N); a body with an instruction whose stack effect
/// this table does not know keeps every instruction.
fn no_op_controls(
    f: &Func,
    arity: &Arity,
    final_pass: bool,
    visit: &mut impl FnMut(),
) -> Vec<usize> {
    let block_results = |t: &wasm_encoder::BlockType| match t {
        wasm_encoder::BlockType::Empty => Some(0),
        wasm_encoder::BlockType::Result(_) => Some(1),
        wasm_encoder::BlockType::FunctionType(_) => None,
    };
    // Pops `n` operands; an unreachable label's stack is polymorphic.
    let pop = |height: &mut usize, frame: &HeightFrame, n: usize| {
        let remaining = height.checked_sub(n).filter(|h| *h >= frame.base);
        *height = if frame.unreachable {
            remaining.unwrap_or(frame.base)
        } else {
            // ruled out: Func contains typed, balanced Wasm operations;
            // unknown effects and block signatures leave the walk before
            // this pop. A reachable known-effect operation cannot underflow.
            crate::emit::required(remaining, "known stack effects fit their control frame")
        };
    };
    let incoming = |frames: &mut [HeightFrame], depth: u32| {
        if let Some(target) = frames.len().checked_sub(depth as usize + 1) {
            frames[target].incoming = true;
        }
    };
    let mut walk = || -> Option<Vec<usize>> {
        // The function's own label: a `br 0` to it returns.
        let mut frames = vec![HeightFrame {
            base: 0,
            results: f.results.len(),
            opener: LabelKind::Loop,
            incoming: false,
            unreachable: false,
        }];
        let mut height = 0usize;
        let mut found = Vec::new();
        for (at, ins) in f.body.iter().enumerate() {
            visit();
            let top = frames.last_mut()?;
            let next_ends = matches!(f.body.get(at + 1), Some(Ins::Op(I::End)));
            match ins {
                Ins::Op(op @ (I::Block(t) | I::Loop(t) | I::If(t))) => {
                    let opener = match op {
                        I::Block(_) => LabelKind::Block,
                        I::Loop(_) => LabelKind::Loop,
                        _ => {
                            pop(&mut height, top, 1);
                            LabelKind::If
                        }
                    };
                    frames.push(HeightFrame {
                        base: height,
                        results: block_results(t)?,
                        opener,
                        incoming: false,
                        unreachable: false,
                    });
                }
                Ins::Op(I::Else) => {
                    if next_ends && top.opener == LabelKind::If && top.results == 0 {
                        found.push(at);
                    }
                    height = top.base;
                    top.unreachable = false;
                }
                Ins::Op(I::End) => {
                    // ruled out: Func.body stores only nested End operators;
                    // module serialization appends the function's final End.
                    let done = crate::emit::required(
                        frames.pop().filter(|_| !frames.is_empty()),
                        "End closes a nested control frame",
                    );
                    height = done.base + done.results;
                }
                Ins::Op(I::Br(depth)) => {
                    let falls = *depth == 0
                        && top.opener != LabelKind::Loop
                        && matches!(f.body.get(at + 1), Some(Ins::Op(I::End | I::Else)))
                        && height <= top.base + top.results;
                    // Only shorten a straight-line basic block with work
                    // before its jump. Rejoining control at a delimiter
                    // can change live ranges across both incoming paths
                    // without saving any work on either path.
                    let through = final_pass
                        && *depth != 0
                        && !matches!(
                            at.checked_sub(1).and_then(|i| f.body.get(i)),
                            Some(Ins::Op(I::End | I::Block(_) | I::Else | I::BrIf(_)))
                        )
                        && (0..=*depth as usize).all(|offset| {
                            visit();
                            matches!(f.body.get(at + 1 + offset), Some(Ins::Op(I::End)))
                                && frames.len().checked_sub(1 + offset).is_some_and(|idx| {
                                    let frame = &frames[idx];
                                    frame.opener == LabelKind::Block
                                        && frame.results == 0
                                        && frame.base == height
                                        && !frame.unreachable
                                        && !frame.incoming
                                })
                        });
                    if falls || through {
                        found.push(at);
                    } else {
                        let top = frames.last_mut()?;
                        height = top.base;
                        top.unreachable = true;
                        incoming(&mut frames, *depth);
                    }
                }
                Ins::Op(I::BrIf(depth)) => {
                    pop(&mut height, top, 1);
                    incoming(&mut frames, *depth);
                }
                Ins::Op(I::BrTable(..) | I::Return | I::Unreachable) => {
                    height = top.base;
                    top.unreachable = true;
                    if final_pass && let Ins::Op(I::BrTable(table, default)) = ins {
                        for &depth in f.label_list(*table).iter().chain(std::iter::once(default)) {
                            visit();
                            incoming(&mut frames, depth);
                        }
                    }
                }
                Ins::Static(_) => {
                    height += 1;
                }
                Ins::DrainGlue(_) => {}
                other => {
                    let (pops, pushes) = effect(other, arity, &f.symbols)?;
                    pop(&mut height, top, pops);
                    height += pushes;
                }
            }
        }
        (frames.len() == 1).then_some(found)
    };
    walk().unwrap_or_default()
}

struct BlockFrame {
    keep: bool,
    kept_depth: u32,
}

/// `ins` with each branch depth `d` it names replaced by `depth(d)`; a
/// branch table keeps its list when no depth in it moves.
fn relabel(f: &mut Func, ins: Ins, mut depth: impl FnMut(u32) -> u32) -> Ins {
    match ins {
        Ins::Op(I::Br(d)) => Ins::Op(I::Br(depth(d))),
        Ins::Op(I::BrIf(d)) => Ins::Op(I::BrIf(depth(d))),
        Ins::Op(I::BrTable(table, default)) => {
            let list: Vec<u32> = f.label_list(table).iter().map(|&d| depth(d)).collect();
            let default = depth(default);
            let table = if list == f.label_list(table) {
                table
            } else {
                f.intern_labels(list)
            };
            Ins::Op(I::BrTable(table, default))
        }
        other => other,
    }
}

fn branch_frame(stack: &[usize], depth: u32) -> Option<usize> {
    let offset = (depth as usize).checked_add(1)?;
    stack.get(stack.len().checked_sub(offset)?).copied()
}

/// Collect labels before editing, including the implicit function label.
/// Invalid control depths leave the body for ordinary Wasm validation.
fn block_frames(f: &Func, visit: &mut impl FnMut()) -> Option<(Vec<BlockFrame>, Vec<usize>)> {
    let mut frames = vec![BlockFrame {
        keep: true,
        kept_depth: 1,
    }];
    let mut ids = vec![0; f.body.len()];
    let mut stack = vec![0];
    for (i, ins) in f.body.iter().enumerate() {
        visit();
        let barrier = match ins {
            Ins::Op(I::Block(_) | I::Loop(_) | I::If(_)) => {
                let id = frames.len();
                ids[i] = id;
                frames.push(BlockFrame {
                    keep: !matches!(ins, Ins::Op(I::Block(wasm_encoder::BlockType::Empty))),
                    kept_depth: 0,
                });
                stack.push(id);
                false
            }
            Ins::Op(I::End) if stack.len() > 1 => {
                ids[i] = stack.pop()?;
                false
            }
            Ins::Op(I::Br(depth) | I::BrIf(depth)) => {
                frames[branch_frame(&stack, *depth)?].keep = true;
                matches!(ins, Ins::Op(I::Br(_)))
            }
            Ins::Op(I::BrTable(table, default)) => {
                for &depth in f.label_list(*table).iter().chain(std::iter::once(default)) {
                    visit();
                    frames[branch_frame(&stack, depth)?].keep = true;
                }
                true
            }
            Ins::Op(I::Return | I::Unreachable) => true,
            _ => false,
        };
        if barrier {
            frames[*stack.last()?].keep = true;
        }
    }
    (stack.len() == 1).then_some((frames, ids))
}

/// As in Binaryen `RemoveUnusedBrs`, redirect edges through a void
/// continuation whose only action is a branch. Normal fallthrough keeps
/// the tail. A tail reachable only through the old label can be erased
/// when doing so exposes no operands at its parent's End.
///
/// Consecutive opener runs after distinct Ends are disjoint. Each route
/// goes to an ancestor, so one pass in opener order resolves the chains.
/// Cost is linear in instructions and table entries.
fn thread_jumps(f: &mut Func, visit: &mut impl FnMut()) -> bool {
    use wasm_encoder::BlockType::Empty;
    if !f
        .body
        .windows(2)
        .any(|w| matches!(w, [Ins::Op(I::End), Ins::Op(I::Block(Empty) | I::Br(_))]))
    {
        return false;
    }
    let mut names = chains::names(f);
    let mut route = vec![chains::NONE; f.body.len()];
    let mut stack = Vec::new();
    let mut remove = Vec::new();
    for (i, ins) in f.body.iter().enumerate() {
        visit();
        // An explicit transfer on both arms has no fallthrough to
        // shorten. Keep both targets ordered: Cranelift can otherwise
        // initialize a join's payload on the common path.
        if ((matches!(ins, Ins::Op(I::BrIf(_)))
            && matches!(
                f.body.get(i + 1),
                Some(Ins::Op(
                    I::Br(_) | I::BrTable(..) | I::Return | I::Unreachable
                ))
            ))
            || (matches!(ins, Ins::Op(I::Br(_)))
                && i > 0
                && matches!(f.body[i - 1], Ins::Op(I::BrIf(_)))))
            && let Some(slot) = route.get_mut(names.of[i] as usize)
        {
            *slot = chains::FUNC;
        }
        if matches!(ins, Ins::Op(I::Block(_) | I::Loop(_) | I::If(_))) {
            stack.push(i);
            continue;
        }
        if !matches!(ins, Ins::Op(I::End)) {
            continue;
        }
        let Some(open) = stack.pop() else {
            return false;
        };
        if route[open] == chains::FUNC {
            route[open] = chains::NONE;
            continue;
        }
        if !matches!(f.body[open], Ins::Op(I::Block(Empty) | I::If(Empty))) {
            continue;
        }
        let mut j = i + 1;
        while matches!(f.body.get(j), Some(Ins::Op(I::Block(Empty)))) {
            visit();
            j += 1;
        }
        let Some(Ins::Op(I::Br(_))) = f.body.get(j) else {
            continue;
        };
        let target = names.of[j];
        if (target != chains::FUNC && target >= names.of[open])
            || chains::takes_values(f, &names, target)
        {
            continue;
        }
        let Some(&parent) = stack.last() else {
            continue;
        };
        if !matches!(f.body[open], Ins::Op(I::Block(Empty)))
            || !matches!(f.body[parent], Ins::Op(I::Block(Empty)))
            || !matches!(f.body[i - 1], Ins::Op(I::Br(1)))
            || (j == i + 1 && open != parent + 1)
        {
            continue;
        }
        // Skip one End per wrapper, preserving the parent’s End.
        let last = j + (j - i);
        if !f
            .body
            .get(j + 1..=last)
            .is_some_and(|tail| tail.iter().all(|x| matches!(x, Ins::Op(I::End))))
        {
            continue;
        }
        route[open] = target;
        remove.push((i + 1, last));
    }

    if remove.is_empty() {
        return false;
    }
    for i in 0..route.len() {
        visit();
        let next = route[i] as usize;
        if next < i && route[next] != chains::NONE {
            route[i] = route[next];
        }
    }
    let map = |x: &mut u32| {
        if let Some(&target) = route.get(*x as usize)
            && target != chains::NONE
        {
            *x = target;
        }
    };
    for (i, ins) in f.body.iter().enumerate() {
        visit();
        if matches!(ins, Ins::Op(I::Br(_) | I::BrIf(_))) {
            map(&mut names.of[i]);
        }
    }
    for (targets, default) in &mut names.tables {
        map(default);
        for x in targets {
            visit();
            map(x);
        }
    }

    let body = std::mem::take(&mut f.body);
    let mut out = chains::Out::new(&body, &names, f, 0);
    let mut pos = 0;
    for (first, last) in remove {
        out.copy(pos, first);
        pos = last;
    }
    out.copy(pos, body.len());
    out.settle(f);
    true
}

/// Thread after branch shaping: two explicit transfers become visible
/// only after the condition and its arms have been lowered.
pub fn final_blocks_with(f: &mut Func, arity: &Arity, mut visit: impl FnMut()) -> bool {
    let forwarded = thread_jumps(f, &mut visit);
    clean_blocks(f, arity, true, visit) || forwarded
}

pub fn blocks_with(f: &mut Func, arity: &Arity, visit: impl FnMut()) -> bool {
    clean_blocks(f, arity, false, visit)
}

fn clean_blocks(f: &mut Func, arity: &Arity, final_pass: bool, mut visit: impl FnMut()) -> bool {
    let falls = no_op_controls(f, arity, final_pass, &mut visit);
    if !falls.is_empty() {
        let mut next = falls.iter().copied().peekable();
        f.rewrite(Vec::new(), |_, at, ins, out| {
            out.extend(next.next_if_eq(&at).is_none().then_some(ins));
        });
    }
    let Some((mut frames, ids)) = block_frames(f, &mut visit) else {
        return !falls.is_empty();
    };
    if frames.iter().all(|frame| frame.keep) {
        return !falls.is_empty();
    }
    let mut stack = vec![0];
    let mut kept = 1;
    f.rewrite(Vec::new(), |f, i, ins, out| {
        visit();
        out.extend(match ins {
            Ins::Op(I::Block(_) | I::Loop(_) | I::If(_)) => {
                let id = ids[i];
                stack.push(id);
                kept += u32::from(frames[id].keep);
                frames[id].kept_depth = kept;
                frames[id].keep.then_some(ins)
            }
            Ins::Op(I::End) if stack.len() > 1 => {
                let id = ids[i];
                stack.pop();
                kept -= u32::from(frames[id].keep);
                frames[id].keep.then_some(ins)
            }
            // The first walk validated every depth and kept every target.
            _ => Some(relabel(f, ins, |d| {
                visit();
                kept - frames[stack[stack.len() - 1 - d as usize]].kept_depth
            })),
        });
    });
    true
}

/// Rules 5, 6, 19 and 24: rewrites each `if` of those shapes. Each round
/// reads the body's `if`s once and rewrites every site of one rule in one
/// rebuild: rule 5's branch-only arms, then rule 24 ([`threads::run`]),
/// before rule 6 joins a tag's two writes into a value, then rule 6, then
/// rule 19 ([`chains::run`]). A rewrite can make a new site (the inner `&&` of `a
/// && b && c` feeds the branch once the outer one does), so rounds repeat
/// until none rewrites.
///
/// Rule 5 needs no other form: [`branch_shapes::run`] takes every site no
/// branch targets, and in one that a branch targets, the branch is in the
/// kept arm (the other is a lone `br` out of the `if`), which no rewrite
/// that drops the `if` keeps.
pub fn shapes(f: &mut Func, np: u32, arity: &Arity) -> bool {
    let mut changed = false;
    loop {
        let sites = ifs(f);
        if branch_shapes::run(f, &sites)
            || threads::run(f, &sites, arity)
            || branch_shapes::value_arms(f, np, &sites)
            || chains::run(f, &sites, arity)
        {
            changed = true;
            continue;
        }
        break;
    }
    changed
}

/// K of a short-circuit value's `else` arm `i32.const K`, K 0 or 1.
fn short_circuit(arm: &[Ins]) -> Option<u32> {
    match arm {
        [Ins::Op(I::I32Const(k @ (0 | 1)))] => Some(k.cast_unsigned()),
        _ => None,
    }
}

/// How far [`operand_start`] walks back.
pub const OPERAND_REACH: usize = 128;

/// The start of the run of instructions before `at`, in `at`'s block,
/// that pushes the one operand `at` pops and reaches no stack value
/// below: the place a block can open around both. Nested blocks count as
/// one instruction each; a branch at the run's own level ends the walk.
fn operand_start(b: &[Ins], at: usize, arity: &Arity, symbols: &Symbols) -> Option<usize> {
    use wasm_encoder::BlockType;
    let results = |bt: &BlockType| match bt {
        BlockType::Empty => Some(0),
        BlockType::Result(_) => Some(1),
        BlockType::FunctionType(_) => None,
    };
    let mut need = 1usize;
    let mut k = at;
    let mut steps = 0;
    while need > 0 {
        steps += 1;
        if steps > OPERAND_REACH {
            return None;
        }
        k = k.checked_sub(1)?;
        let (pops, pushes) = match &b[k] {
            Ins::Op(I::End) => {
                // Back to the block's start, an instruction of `results`;
                // an `if` pops its test too.
                let mut nested = 0u32;
                loop {
                    steps += 1;
                    if steps > OPERAND_REACH {
                        return None;
                    }
                    k = k.checked_sub(1)?;
                    if let Ins::Op(I::End) = b[k] {
                        nested += 1;
                    } else if let Ins::Op(I::Block(bt) | I::Loop(bt) | I::If(bt)) = b[k] {
                        if nested == 0 {
                            let test = usize::from(matches!(b[k], Ins::Op(I::If(_))));
                            break (test, results(&bt)?);
                        }
                        nested -= 1;
                    }
                }
            }
            i => effect(i, arity, symbols)?,
        };
        if pushes > need {
            return None;
        }
        need = need - pushes + pops;
    }
    Some(k)
}

/// Each `if` of `f`: its own index, its `else`'s and its `end`'s, and
/// whether a branch targets its label. Every such branch is inside it, so
/// one pass with a stack of open labels finds both.
#[must_use]
pub fn ifs(f: &Func) -> Vec<(usize, Option<usize>, usize, bool)> {
    // Each open label: its opener, whether an `if`, its `else`, and
    // whether a branch targets it.
    let mut open: Vec<(usize, bool, Option<usize>, bool)> = Vec::new();
    let mut out = Vec::new();
    for (k, i) in f.body.iter().enumerate() {
        crate::work::control(1);
        let mut mark = |d: &u32| {
            crate::work::control(1);
            if let Some(n) = open.len().checked_sub(*d as usize + 1) {
                open[n].3 = true;
            }
        };
        match i {
            Ins::Op(I::If(_)) => open.push((k, true, None, false)),
            Ins::Op(I::Block(_) | I::Loop(_)) => open.push((k, false, None, false)),
            Ins::Op(I::Else) => {
                if let Some(top) = open.last_mut() {
                    top.2 = Some(k);
                }
            }
            Ins::Op(I::End) => {
                if let Some((at, is_if, els, targeted)) = open.pop()
                    && is_if
                {
                    out.push((at, els, k, targeted));
                }
            }
            Ins::Op(I::Br(d) | I::BrIf(d)) => mark(d),
            Ins::Op(I::BrTable(table, default)) => {
                f.label_list(*table).iter().chain([default]).for_each(mark);
            }
            _ => {}
        }
    }
    out
}

/// Whether `i` may change what pure push `p` pushes.
fn clobbers(p: &Ins, i: &Ins) -> bool {
    match (p, i) {
        (Ins::Op(I::LocalGet(a)), Ins::Op(I::LocalSet(b) | I::LocalTee(b))) => a == b,
        (Ins::GlobalGet(g), Ins::GlobalSet(h)) => g == h,
        (Ins::GlobalGet(_), Ins::Call(_, _) | Ins::CallIndirect(..)) => true,
        _ => false,
    }
}

/// Whether `i` ends a straight-line run: a branch, or a block's edge.
fn ends_run(i: &Ins) -> bool {
    matches!(
        i,
        Ins::Op(
            I::Block(_)
                | I::Loop(_)
                | I::If(_)
                | I::Else
                | I::End
                | I::Br(_)
                | I::BrIf(_)
                | I::BrTable(..)
                | I::Return
                | I::Unreachable
        )
    )
}

/// Each local's reads and writes; a `local.tee` is a write.
fn counts(f: &Func) -> (Vec<u32>, Vec<u32>) {
    counts_with(f, &mut || {})
}

fn counts_with(f: &Func, visit: &mut impl FnMut()) -> (Vec<u32>, Vec<u32>) {
    let n = f.params.len() + f.locals.len();
    let (mut reads, mut writes) = (vec![0u32; n], vec![0u32; n]);
    for i in &f.body {
        visit();
        match i {
            Ins::Op(I::LocalGet(l)) => reads[*l as usize] += 1,
            Ins::Op(I::LocalSet(l) | I::LocalTee(l)) => writes[*l as usize] += 1,
            _ => {}
        }
    }
    (reads, writes)
}

/// Drops the locals past the parameters that no instruction names, and
/// numbers the others again in order.
pub(crate) fn renumber(f: &mut Func) {
    let np = f.params.len();
    let mut used = vec![false; f.locals.len()];
    for i in &f.body {
        if let Ins::Op(I::LocalGet(l) | I::LocalSet(l) | I::LocalTee(l)) = i
            && let Some(at) = (*l as usize).checked_sub(np)
        {
            used[at] = true;
        }
    }
    let mut map = Vec::with_capacity(f.locals.len());
    let mut kept = Vec::new();
    for (j, v) in f.locals.iter().enumerate() {
        map.push(u32::try_from(np + kept.len()).expect("locals"));
        if used[j] {
            kept.push(*v);
        }
    }
    let to = |l: u32| -> u32 {
        match (l as usize).checked_sub(np) {
            Some(at) => map[at],
            None => l,
        }
    };
    for i in &mut f.body {
        match i {
            Ins::Op(I::LocalGet(l)) => *l = to(*l),
            Ins::Op(I::LocalSet(l)) => *l = to(*l),
            Ins::Op(I::LocalTee(l)) => *l = to(*l),
            _ => {}
        }
    }
    if let Some(names) = &mut f.local_names {
        *names = hd_base::btree_map(
            std::mem::take(names)
                .into_iter()
                .filter(|(l, _)| (*l as usize).checked_sub(np).is_none_or(|at| used[at]))
                .map(|(l, n)| (to(l), n)),
        );
    }
    f.locals = kept;
}

/// Rule 16: removes a count whose every operand is a constant (#910). A
/// constant address is null or static data, which has no count: neither
/// the page-table path (`address < heap`) nor the known path (a count of
/// 0) changes it, in any runtime. An operand is a constant when it comes
/// from a constant push, possibly through tees, or from a local whose
/// every write stores such a value: such a local holds only constants
/// and its initial 0. A local proven from itself never qualifies, so a
/// loop counter stays unproven. A void call drops each operand; a
/// collection copy leaves its input as its result. Gives whether
/// anything changed.
pub fn static_counts(f: &mut Func, retain: Hash128, arity: &Arity, static_params: &[bool]) -> bool {
    let rewrite = |ins: &Ins| -> Option<(usize, usize)> {
        let Ins::Call(id, _) = ins else {
            return None;
        };
        let (operands, results) = (*arity.get(id.idx())?)?;
        match (&*f.symbols.get(*id), operands, results) {
            (Sym::Inst(k), n, 0) if *k == retain => Some((n, n)),
            (
                Sym::Helper(Helper::ReleaseRef | Helper::RetainKnown | Helper::ReleaseKnown)
                | Sym::Shim(_, _, _, false),
                n,
                0,
            ) => Some((n, n)),
            _ => None,
        }
    };
    if !f.body.iter().any(|i| rewrite(i).is_some()) {
        return false;
    }
    let joins = constant_joins(&f.body);
    let writes = Writes::new(f, arity, &joins);
    let fixed = fixed_locals(f.params.len(), f.locals.len(), static_params, &[], &writes);
    let mut found = Vec::new();
    let gone: Vec<(usize, usize)> = f
        .body
        .iter()
        .enumerate()
        .filter_map(|(k, ins)| {
            let (operands, drops) = rewrite(ins)?;
            (0..operands)
                .all(|d| {
                    found.clear();
                    sources(f, (k, d), arity, &joins, &mut found)
                        && found
                            .iter()
                            .all(|&(p, r)| Atom::of(&f.body[p], r).holds(&fixed, &[]))
                })
                .then_some((k, drops))
        })
        .collect();
    if gone.is_empty() {
        return false;
    }
    let mut next = gone.iter().peekable();
    f.rewrite(Vec::new(), |_, k, ins, out| {
        match next.next_if(|&&(at, _)| at == k) {
            Some(&(_, n)) => out.extend(std::iter::repeat_n(Ins::Op(I::Drop), n)),
            None => out.push(ins),
        }
    });
    true
}

/// The instruction and its result index that produced the value `depth`
/// places below the stack top before `at`, within one straight-line run.
const PRODUCER_REACH: usize = 128;

fn producer(
    body: &[Ins],
    at: usize,
    depth: usize,
    arity: &Arity,
    symbols: &Symbols,
) -> Option<(usize, usize)> {
    producer_with(body, at, depth, arity, symbols, |_, _| false)
}

/// One backward walk shared by straight-line queries and scalar joins.
/// A join callback stops the walk after recording the arms to visit.
fn producer_with(
    body: &[Ins],
    at: usize,
    depth: usize,
    arity: &Arity,
    symbols: &Symbols,
    mut join: impl FnMut(usize, usize) -> bool,
) -> Option<(usize, usize)> {
    let mut above = depth;
    for j in (at.saturating_sub(PRODUCER_REACH)..at).rev() {
        if join(j, above) {
            return None;
        }
        let (pops, pushes) = effect(&body[j], arity, symbols)?;
        if above >= pushes {
            above = above - pushes + pops;
        } else if matches!(body[j], Ins::Op(I::LocalTee(_))) {
            // ruled out: a nonzero depth here; LocalTee pushes one and
            // this branch requires above < pushes.
            above = 0;
        } else {
            return Some((j, pushes - 1 - above));
        }
    }
    None
}

// A scalar if with an else and no branch/return into or out of its arms
// yields one of those arms' values. Loops and arbitrary block exits remain
// unproved. The map records the else instruction at each qualifying end.
pub(crate) fn constant_joins(body: &[Ins]) -> Vec<Option<usize>> {
    use wasm_encoder::BlockType;
    if !body
        .iter()
        .any(|i| matches!(i, Ins::Op(I::If(BlockType::Result(_)))))
    {
        return Vec::new();
    }
    let mut joins = vec![None; body.len()];
    let mut stack = Vec::new();
    let mut exits = 0usize;
    for (at, ins) in body.iter().enumerate() {
        match ins {
            Ins::Op(I::If(bt)) => stack.push((matches!(bt, BlockType::Result(_)), None, exits)),
            Ins::Op(I::Block(_) | I::Loop(_)) => stack.push((false, None, exits)),
            Ins::Op(I::Else) => {
                if let Some((_, otherwise, _)) = stack.last_mut() {
                    *otherwise = Some(at);
                }
            }
            Ins::Op(I::End) => {
                if let Some((true, Some(otherwise), before)) = stack.pop()
                    && before == exits
                {
                    joins[at] = Some(otherwise);
                }
            }
            Ins::Op(I::Br(_) | I::BrIf(_) | I::BrTable(..) | I::Return | I::Unreachable) => {
                exits += 1;
            }
            _ => {}
        }
    }
    joins
}

/// Appends to `out` the producers the value `depth` places below the
/// stack top before `at` comes from: its one producer, or every arm's of
/// the scalar `if`s it joins (`constant_joins`). False, with `out` as it
/// was, where the walk cannot tell. It reads no fact, so a fixed point
/// over the facts walks each value once, as SCCP builds its def-use
/// graph once and iterates only the lattice.
fn sources(
    f: &Func,
    (at, depth): (usize, usize),
    arity: &Arity,
    joins: &[Option<usize>],
    out: &mut Vec<(usize, usize)>,
) -> bool {
    let start = out.len();
    let mut work = vec![(at, depth)];
    while let Some((at, depth)) = work.pop() {
        let mut joined = false;
        let found = producer_with(&f.body, at, depth, arity, &f.symbols, |p, above| {
            if above == 0
                && let Some(Some(otherwise)) = joins.get(p)
            {
                work.extend([(*otherwise, 0), (p, 0)]);
                joined = true;
            }
            joined
        });
        if let Some(found) = found {
            out.push(found);
        } else if !joined {
            out.truncate(start);
            return false;
        }
    }
    true
}

/// Each local write's local and the range of [`Writes::sources`] its
/// value comes from, `None` where unknown ([`sources`]).
#[derive(Clone, Default)]
pub(crate) struct Writes {
    pub(crate) writes: Vec<(usize, Option<std::ops::Range<usize>>)>,
    pub(crate) sources: Vec<Atom>,
}

impl Writes {
    fn new(f: &Func, arity: &Arity, joins: &[Option<usize>]) -> Self {
        let mut me = Self::default();
        let mut found = Vec::new();
        for (k, ins) in f.body.iter().enumerate() {
            if let Ins::Op(I::LocalSet(l) | I::LocalTee(l)) = ins {
                found.clear();
                let start = me.sources.len();
                let known = sources(f, (k, 0), arity, joins, &mut found);
                (me.sources).extend(found.iter().map(|&(p, r)| Atom::of(&f.body[p], r)));
                me.writes
                    .push((*l as usize, known.then_some(start..me.sources.len())));
            }
        }
        me
    }
}

/// Which of a function's `np` parameters and `nl` locals hold only
/// constants, given its proved `params` and the proved `results`.
fn fixed_locals(
    np: usize,
    nl: usize,
    params: &[bool],
    results: &[Vec<bool>],
    writes: &Writes,
) -> Vec<bool> {
    let mut fixed = vec![false; np + nl];
    fixed[..np].copy_from_slice(&params[..np]);
    let mut grew = true;
    while grew {
        let mut open = vec![true; fixed.len()];
        for (l, from) in &writes.writes {
            let constant = from
                .clone()
                .is_some_and(|r| writes.sources[r].iter().all(|a| a.holds(&fixed, results)));
            if !constant {
                open[*l] = false;
            }
        }
        for l in 0..np {
            if !open[l] {
                fixed[l] = false;
            }
        }
        grew = false;
        for l in np..fixed.len() {
            if open[l] && !fixed[l] {
                fixed[l] = true;
                grew = true;
            }
        }
    }
    fixed
}

/// What [`quiet_functions`] reads of one function, without its body:
/// whether it may be quiet at all (a runtime helper, a count shim or a
/// cell's drop glue, with no result and a body of its own), its parameter
/// count, whether every instruction but its calls is [`local_only`], and
/// the functions it calls.
#[derive(Clone, Default)]
pub(crate) struct Quiet {
    pub(crate) eligible: bool,
    pub(crate) params: usize,
    pub(crate) local_only: bool,
    pub(crate) calls: Vec<SymId>,
}

impl Quiet {
    /// This summary with each callee renumbered by `sym`; `None` when it
    /// has no number for one.
    pub(crate) fn map_syms(&self, sym: &mut dyn FnMut(SymId) -> Option<SymId>) -> Option<Self> {
        Some(Self {
            calls: self.calls.iter().map(|s| sym(*s)).collect::<Option<_>>()?,
            ..*self
        })
    }
}

/// [`quiet_functions`]'s summary of `f`, whose symbol is `sym`.
pub(crate) fn quiet(sym: &Sym, f: &Func) -> Quiet {
    let mut calls = BTreeSet::new();
    let mut only = true;
    for ins in &f.body {
        match ins {
            Ins::Call(id, _) => {
                calls.insert(*id);
            }
            ins => only &= local_only(ins),
        }
    }
    Quiet {
        eligible: f.raw.is_none()
            && f.results.is_empty()
            && matches!(sym, Sym::Helper(_) | Sym::Shim(..) | Sym::CellDrop(_)),
        params: f.params.len(),
        local_only: only,
        calls: calls.into_iter().collect(),
    }
}

/// The parameter count of each function whose call does nothing, by
/// function, so [`drop_quiet_calls`] makes each direct call of it the
/// `drop` of its arguments. Such a function is a runtime helper, count
/// shim or drop glue with no result whose body only reads and writes its
/// locals and branches forward, or calls another such function, to a
/// fixed point. A release helper or shim whose counted part folded away
/// is one. A body with a loop, a store, a trap or any other call is not.
pub(crate) fn quiet_functions(facts: &[Option<Quiet>]) -> Vec<Option<usize>> {
    let mut free: Vec<Option<usize>> = vec![None; facts.len()];
    loop {
        let mut grew = false;
        for (k, f) in facts.iter().enumerate() {
            let Some(f) = f else { continue };
            if free[k].is_some() || !f.eligible || !f.local_only {
                continue;
            }
            if (f.calls.iter()).all(|id| free.get(id.idx()).is_some_and(Option::is_some)) {
                free[k] = Some(f.params);
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    free
}

/// Makes each call of `f` whose callee `free` gives a parameter count the
/// `drop` of its arguments; gives whether one went.
pub(crate) fn drop_quiet_calls(f: &mut Func, free: &dyn Fn(SymId) -> Option<usize>) -> bool {
    let gone = |ins: &Ins| match ins {
        Ins::Call(id, _) => free(*id),
        _ => None,
    };
    if f.raw.is_some() || !f.body.iter().any(|ins| gone(ins).is_some()) {
        return false;
    }
    f.rewrite(Vec::new(), |_, _, ins, out| match gone(&ins) {
        Some(params) => out.extend(std::iter::repeat_n(Ins::Op(I::Drop), params)),
        None => out.push(ins),
    });
    f.rebuild_callees();
    true
}

/// Inlines the fast paths of the counts on known block starts
/// ([`Helper::RetainKnown`], [`Helper::ReleaseKnown`]; §23.30): a retain
/// adds one to the header's count unless the address is null or a static
/// object of count 0, and a release that leaves a count above zero takes
/// one off. A last count, an unbuffered object that takes part in cycle
/// collection (so its decrement reaches `suspect`), or a release while
/// the collector traces (`Tracing`) still calls the helper, which does all the rest.
/// `acyclic` drops the two collector tests, as no object takes part.
/// The pipeline keeps checked queries as calls, so each audit runs once.
/// Gives whether anything changed.
pub fn inline_counts(f: &mut Func, acyclic: bool) -> bool {
    use crate::module::{HEAP, Val, mem};
    use wasm_encoder::BlockType;
    if !f.body.iter().any(|i| {
        matches!(i, Ins::Call(id, site) if !site.fresh_release && matches!(&*f.symbol(*id), Sym::Helper(Helper::RetainKnown | Helper::ReleaseKnown)))
    }) {
        return false;
    }
    let [t, b, c] = f.locals([Val::I32, Val::I32, Val::I32]);
    let outer_anchor = f.at;
    // Leaves the header's address in `b` and its count in `c`, branching
    // out of the enclosing block for null.
    let header = |f: &mut Func| {
        f.set(t);
        f.op(I::Block(BlockType::Empty));
        f.get(t);
        f.op(I::I32Eqz);
        f.op(I::BrIf(0));
        f.get(t);
        f.sub(8);
        f.op(I::LocalTee(b));
        f.op(I::I32Load(mem(HEAP, 0, 2)));
        f.op(I::LocalTee(c));
    };
    f.replay(|f, _, ins| {
        f.at = ins.call_anchor();
        let known = match ins {
            Ins::Call(id, site) if !site.fresh_release => match &*f.symbol(id) {
                Sym::Helper(Helper::RetainKnown) => Some(true),
                Sym::Helper(Helper::ReleaseKnown) => Some(false),
                _ => None,
            },
            _ => None,
        };
        match known {
            Some(true) => {
                header(f);
                f.op(I::I32Eqz);
                f.op(I::BrIf(0));
                f.get(b);
                f.get(c);
                f.add(1);
                f.op(I::I32Store(mem(HEAP, 0, 2)));
                f.op(I::End);
            }
            Some(false) => {
                header(f);
                f.i32(1);
                f.op(I::I32GtU);
                if !acyclic {
                    f.global_get(Global::Tracing);
                    f.op(I::I32Eqz);
                    f.op(I::I32And);
                    f.get(b);
                    f.op(I::I32Load(mem(HEAP, 4, 2)));
                    // Only high bits 10 need candidate registration; 11
                    // is already buffered, and 00/01 are noncyclic.
                    f.i32(-crate::module::BUFFERED.cast_signed());
                    f.op(I::I32GeS);
                    f.op(I::I32And);
                }
                f.op(I::If(BlockType::Empty));
                f.get(b);
                f.get(c);
                f.sub(1);
                f.op(I::I32Store(mem(HEAP, 0, 2)));
                f.op(I::Else);
                // A count of 0 is a static object's, except while the
                // collector traces: a gray object's count may have reached
                // 0, and `visit` must still see the reference.
                f.get(c);
                if !acyclic {
                    f.global_get(Global::Tracing);
                    f.op(I::I32Or);
                }
                f.op(I::If(BlockType::Empty));
                f.get(t);
                f.call(Sym::Helper(Helper::ReleaseKnown));
                f.op(I::End);
                f.op(I::End);
                f.op(I::End);
            }
            None => f.push(ins),
        }
    });
    f.at = outer_anchor;
    true
}

/// The integer comparison that holds exactly where `op` does not.
fn inverse_compare(op: &I) -> Option<I> {
    Some(match op {
        I::I32Eq => I::I32Ne,
        I::I32Ne => I::I32Eq,
        I::I32LtS => I::I32GeS,
        I::I32GeS => I::I32LtS,
        I::I32LtU => I::I32GeU,
        I::I32GeU => I::I32LtU,
        I::I32GtS => I::I32LeS,
        I::I32LeS => I::I32GtS,
        I::I32GtU => I::I32LeU,
        I::I32LeU => I::I32GtU,
        I::I64Eq => I::I64Ne,
        I::I64Ne => I::I64Eq,
        I::I64LtS => I::I64GeS,
        I::I64GeS => I::I64LtS,
        I::I64LtU => I::I64GeU,
        I::I64GeU => I::I64LtU,
        I::I64GtS => I::I64LeS,
        I::I64LeS => I::I64GtS,
        I::I64GtU => I::I64LeU,
        I::I64LeU => I::I64GtU,
        _ => return None,
    })
}
