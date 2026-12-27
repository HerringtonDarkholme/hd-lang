//! The std items the compiler recognizes, resolved once per run.
//!
//! A `DefId` is a path interned in the run's `PathTable`, so a known item's
//! id is fixed by its path alone: it is looked up here exactly once, and
//! every recognition site compares ids instead of rendering a path and
//! matching text. Paths stay text only where text is the output: messages,
//! TIR text, wire encodings and host names.

use hd_base::{DefId, PathId};
use hd_types::intern::{PathKind, PathTable};

/// Shared module spellings for source seeding, runtime roots and textual import hints.
pub const CORE_MODULE: &str = "std.core";
const TASK_MODULE: &str = "std.task";
/// The property engine, a program of std alone whose entry is `step`
/// (`std-testing.runner.engine`).
pub const ENGINE_MODULE: &str = "std.testing.engine";
pub const ENTRY_MODULE: &str = "std.rt.entry";
const CHECKED_MODULE: &str = "std.rt.checked";
const FORMAT_MODULE: &str = "std.format";

/// The std items and modules the compiler gives meaning to.
#[derive(Clone, Debug)]
pub struct KnownItems {
    pub result: DefId,
    /// `std.rt.memory.room` and `std.rt.alloc.alloc`, which a checked
    /// build's room allocation swaps for `std.rt.checked.allocate`.
    pub room: DefId,
    pub alloc: DefId,
    /// `std.rt.alloc.retain_value` and `release_value`: a count shim is
    /// one of these at its type (`selfhost/src/layout/shims.hd`).
    pub retain_value: DefId,
    pub release_value: DefId,
    pub checked_allocate: DefId,
    /// `std.rt.memory.free_room` and `std.rt.cycle.collect`, whose
    /// `std.rt.alloc.free_block` a checked build swaps for
    /// `std.rt.checked.free_acyclic`.
    pub free_room: DefId,
    pub cycle_collect: DefId,
    pub free_block: DefId,
    /// `std.rt.alloc.free_sized`, the free in `free_room`, which a checked
    /// build swaps for `std.rt.checked.free_sized`, as it swaps
    /// `free_block` in `collect` for `checked_free_acyclic`.
    pub free_sized: DefId,
    pub checked_free_sized: DefId,
    pub checked_free_acyclic: DefId,
}

impl KnownItems {
    /// Every known item, by its path. The ids exist whether or not the run
    /// declares the item; comparing against an absent one never matches.
    #[must_use]
    pub fn new(paths: &PathTable) -> Self {
        let module = |m: &str| {
            let mut segs = m.split('.');
            let mut p = paths.intern(PathId::NONE, PathKind::Package, segs.next().unwrap_or(""));
            for s in segs {
                p = paths.intern(p, PathKind::Module, s);
            }
            p
        };
        let item =
            |m: &str, n: &str| DefId::from_raw(paths.intern(module(m), PathKind::Item, n).raw());
        Self {
            result: item(CORE_MODULE, "Result"),
            room: item("std.rt.memory", "room"),
            alloc: item("std.rt.alloc", "alloc"),
            retain_value: item("std.rt.alloc", "retain_value"),
            release_value: item("std.rt.alloc", "release_value"),
            checked_allocate: item(CHECKED_MODULE, "allocate"),
            free_room: item("std.rt.memory", "free_room"),
            cycle_collect: item("std.rt.cycle", "collect"),
            free_block: item("std.rt.alloc", "free_block"),
            free_sized: item("std.rt.alloc", "free_sized"),
            checked_free_sized: item(CHECKED_MODULE, "free_sized"),
            checked_free_acyclic: item(CHECKED_MODULE, "free_acyclic"),
        }
    }
}

/// The prelude (spec/lang/10-modules.md#prelude) as fixed uses: origin
/// module and names. `lib/std/prelude.hd` re-exports exactly these; a test
/// checks the two agree. The `std.testing` row is test code only.
pub const PRELUDE: &[(&str, &[&str])] = &[
    (
        CORE_MODULE,
        &[
            "never", "bool", "i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64", "usize", "f32",
            "f64", "char", "string", "void", "Any", "AnyVal", "AnyRef", "Option", "Result",
            "panic", "box",
        ],
    ),
    ("std.collections", &["List", "Map"]),
    (FORMAT_MODULE, &["Display", "Debug", "debug", "dbg"]),
    ("std.cmp", &["Eq", "PartialOrd", "Ord", "Ordering"]),
    ("std.hash", &["Hash"]),
    (
        "std.iter",
        &[
            "Iterator",
            "Iterable",
            "DoubleEndedIterator",
            "ExactSizeIterator",
        ],
    ),
    ("std.console", &["Console", "ConsoleError", "println"]),
    (TASK_MODULE, &["Suspend"]),
    ("std.ops", &["Copy", "Clone"]),
];
