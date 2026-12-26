//! What a run keeps of a module's test registrations (spec/lang/10-modules.md,
//! "Test Cases"), which hd's checker reads (`selfhost/src/check/cases.hd`).

/// The stable panic categories (`flow.panic.known-categories`), which an
/// `expect_panic` option must name.
pub const PANIC_CATEGORIES: [&str; 21] = [
    "assertion-failed",
    "borrow-conflict",
    "durable-unsupported",
    "explicit-panic",
    "fact-evaluation-failed",
    "heap-exhausted",
    "host-contract",
    "integer-overflow",
    "integer-division-by-zero",
    "invalid-shift",
    "index-out-of-bounds",
    "iterator-invalidated",
    "stack-exhausted",
    "structure-variant-mismatch",
    "suspension-competing-driver",
    "suspension-deadlock",
    "suspension-forbidden-context",
    "suspension-invalid-state",
    "suspension-reentrant-poll",
    "thread-stopped",
    "time-limit",
];

/// One registration in test position, in source order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TestReg {
    pub name: String,
    /// `it`, `it_each`, `it_prop` or `it_prop_with`.
    pub kind: String,
    /// The body's item name in the module (`$test0`), when it is checked.
    pub body: Option<String>,
    pub ignore: Option<String>,
    pub expect_panic: Option<String>,
    /// Why this case cannot run yet; every body form runs today.
    pub unsupported: Option<String>,
    /// The registration's byte offset in its file.
    pub at: u32,
}
