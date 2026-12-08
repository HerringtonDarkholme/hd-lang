// binary-trees, max depth 17 (benchmarks game). Prints one line per depth.
//
// Adapted from the Computer Language Benchmarks Game binarytrees Rust
// program (contributed by the Rust Project Developers and TeXitoi; 3-Clause
// BSD), https://benchmarksgame-team.pages.debian.net/benchmarksgame/program/binarytrees-rust-1.html
// Single-threaded, std only: each node is its own `Box`, freed when its tree
// drops, instead of a `typed_arena` per tree. See SOURCE.md.

const MAX_DEPTH: i32 = 17;
const MIN_DEPTH: i32 = 4;

struct Tree {
    l: Option<Box<Tree>>,
    r: Option<Box<Tree>>,
}

fn item_check(t: &Option<Box<Tree>>) -> i64 {
    match t {
        None => 0,
        Some(t) => 1 + item_check(&t.l) + item_check(&t.r),
    }
}

fn bottom_up_tree(depth: i32) -> Option<Box<Tree>> {
    if depth >= 0 {
        Some(Box::new(Tree {
            l: bottom_up_tree(depth - 1),
            r: bottom_up_tree(depth - 1),
        }))
    } else {
        None
    }
}

fn inner(depth: i32, iterations: i32) -> String {
    let mut chk = 0;
    for _ in 0..iterations {
        chk += item_check(&bottom_up_tree(depth));
    }
    format!("{iterations} {depth} {chk}")
}

fn main() {
    let depth = MAX_DEPTH + 1;
    println!("stretch {depth} {}", item_check(&bottom_up_tree(depth)));

    let long_lived_tree = bottom_up_tree(MAX_DEPTH);

    for depth in (MIN_DEPTH..=MAX_DEPTH).step_by(2) {
        let iterations = 1 << (MAX_DEPTH - depth + MIN_DEPTH);
        println!("{}", inner(depth, iterations));
    }

    println!("long {MAX_DEPTH} {}", item_check(&long_lived_tree));
}
