// binary-trees, max depth 17 (benchmarks game). Prints one line per depth.
//
// The same trees as main.hd: each node is its own counted, shared box
// (`Rc<RefCell<Node>>`), the way hd's `box` is a counted object, and is
// freed when its last count drops. See SOURCE.md.

use std::cell::RefCell;
use std::rc::Rc;

const MAX_DEPTH: i32 = 17;
const MIN_DEPTH: i32 = 4;

struct Node {
    left: Option<Rc<RefCell<Node>>>,
    right: Option<Rc<RefCell<Node>>>,
}

fn make(depth: i32) -> Rc<RefCell<Node>> {
    if depth == 0 {
        Rc::new(RefCell::new(Node {
            left: None,
            right: None,
        }))
    } else {
        Rc::new(RefCell::new(Node {
            left: Some(make(depth - 1)),
            right: Some(make(depth - 1)),
        }))
    }
}

fn check(node: &Rc<RefCell<Node>>) -> i64 {
    let node = node.borrow();
    match (&node.left, &node.right) {
        (None, _) => 1,
        (Some(left), None) => 1 + check(left),
        (Some(left), Some(right)) => 1 + check(left) + check(right),
    }
}

fn main() {
    println!("stretch {} {}", MAX_DEPTH + 1, check(&make(MAX_DEPTH + 1)));
    let long = make(MAX_DEPTH);
    let mut depth = MIN_DEPTH;
    while depth <= MAX_DEPTH {
        let iterations = 1i64 << (MAX_DEPTH - depth + MIN_DEPTH);
        let mut sum = 0;
        for _ in 0..iterations {
            sum += check(&make(depth));
        }
        println!("{iterations} {depth} {sum}");
        depth += 2;
    }
    println!("long {MAX_DEPTH} {}", check(&long));
}
