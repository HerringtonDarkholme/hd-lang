// binary-trees, max depth 17 (benchmarks game). Prints one line per depth.
//
// Adapted from the Computer Language Benchmarks Game binarytrees Rust
// program (contributed by the Rust Project Developers and TeXitoi; 3-Clause
// BSD), https://benchmarksgame-team.pages.debian.net/benchmarksgame/program/binarytrees-rust-1.html
// Single-threaded: each tree is allocated in its own `typed_arena`, as
// upstream, and freed when the arena drops. See SOURCE.md.

use typed_arena::Arena;

const MAX_DEPTH: i32 = 17;
const MIN_DEPTH: i32 = 4;

struct Tree<'a> {
    l: Option<&'a Tree<'a>>,
    r: Option<&'a Tree<'a>>,
}

fn item_check(t: &Option<&Tree>) -> i64 {
    match *t {
        None => 0,
        Some(Tree { l, r }) => 1 + item_check(l) + item_check(r),
    }
}

fn bottom_up_tree<'r>(arena: &'r Arena<Tree<'r>>, depth: i32) -> Option<&'r Tree<'r>> {
    if depth >= 0 {
        let t: &Tree<'r> = arena.alloc(Tree {
            l: bottom_up_tree(arena, depth - 1),
            r: bottom_up_tree(arena, depth - 1),
        });
        Some(t)
    } else {
        None
    }
}

fn inner(depth: i32, iterations: i32) -> String {
    let mut chk = 0;
    for _ in 0..iterations {
        let arena = Arena::new();
        let a = bottom_up_tree(&arena, depth);
        chk += item_check(&a);
    }
    format!("{iterations} {depth} {chk}")
}

fn main() {
    {
        let arena = Arena::new();
        let depth = MAX_DEPTH + 1;
        let tree = bottom_up_tree(&arena, depth);
        println!("stretch {depth} {}", item_check(&tree));
    }

    let long_lived_arena = Arena::new();
    let long_lived_tree = bottom_up_tree(&long_lived_arena, MAX_DEPTH);

    for depth in (MIN_DEPTH..=MAX_DEPTH).step_by(2) {
        let iterations = 1 << (MAX_DEPTH - depth + MIN_DEPTH);
        println!("{}", inner(depth, iterations));
    }

    println!("long {MAX_DEPTH} {}", item_check(&long_lived_tree));
}
