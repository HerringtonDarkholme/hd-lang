//! What the compiler establishes about the documentation's examples
//! (`HD_DOC.md` "Shared semantic data", #3318): for each identifier of an
//! example, the item it names, or the local it is with the local's
//! inferred type and, where the checker establishes exactly one, the
//! place it borrows from. `hd doc` checks the examples as doc tests and
//! hands the facts here; the data files carry them.

use hd_base::HashMap;

/// A place in an example block: a line of the block, counted from 0, and
/// a byte range of that line as the documentation writes it, a hidden
/// line's `\` marker included.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Spot {
    pub line: u32,
    pub lo: u32,
    pub hi: u32,
}

/// What one identifier of an example names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fact {
    /// An item or a member: its declaring module's full path and its name
    /// below the module, a member under its owner (`List.push`).
    Item { module: String, path: String },
    /// A local binding: where it is declared, so a shadowing binding is
    /// another one, its type as the checker prints it, and the place it
    /// borrows from when the checker establishes one.
    Local {
        binding: Spot,
        ty: Option<String>,
        borrows: Option<Spot>,
    },
}

/// The facts of every checked example, by the example's code as the
/// documentation writes it between its fences, lines joined by `\n`.
/// Two examples with the same code check alike, so they share facts.
#[derive(Default, Debug)]
pub struct Examples {
    pub blocks: HashMap<String, ExampleFacts>,
}

#[derive(Default, Debug)]
pub struct ExampleFacts {
    pub tokens: Vec<(Spot, Fact)>,
    /// Complete browser input and inferred host row. None means unknown.
    pub repl: Option<(String, Vec<String>)>,
}
