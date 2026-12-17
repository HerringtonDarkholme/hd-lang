// merkletrees (programming-language-benchmarks): build perfect trees,
// compute their hashes bottom-up, and check them.

///|
struct Node {
  mut hash : Int64?
  value : Int64?
  left : Node?
  right : Node?
}

///|
fn Node::is_leaf(self : Node) -> Bool {
  self.value is Some(_)
}

///|
fn Node::get_hash(self : Node) -> Int64 {
  match self.hash {
    Some(h) => h
    None => -1L
  }
}

///|
fn Node::cal_hash(self : Node) -> Unit {
  if self.hash is None {
    if self.is_leaf() {
      self.hash = self.value
    } else if self.left is Some(left) && self.right is Some(right) {
      left.cal_hash()
      right.cal_hash()
      self.hash = Some(left.get_hash() + right.get_hash())
    }
  }
}

///|
fn Node::check(self : Node) -> Bool {
  if self.hash is Some(_) {
    if self.is_leaf() {
      true
    } else if self.left is Some(left) && self.right is Some(right) {
      left.check() && right.check()
    } else {
      false
    }
  } else {
    false
  }
}

///|
fn create(depth : Int) -> Node {
  if depth > 0 {
    let d = depth - 1
    { hash: None, value: None, left: Some(create(d)), right: Some(create(d)) }
  } else {
    { hash: None, value: Some(1L), left: None, right: None }
  }
}

///|
let min_depth : Int = 4

///|
fn main {
  let args = @env.args()
  let n = if args.length() > 1 {
    @string.parse_int(args[1]) catch { _ => 10 }
  } else {
    10
  }
  let max_depth = if min_depth + 2 > n { min_depth + 2 } else { n }
  let stretch_tree = create(max_depth + 1)
  stretch_tree.cal_hash()
  println(
    "stretch tree of depth \{max_depth + 1}\t root hash: \{stretch_tree.get_hash()} check: \{stretch_tree.check()}",
  )
  let long_lived_tree = create(max_depth)
  let mut d = min_depth
  while d <= max_depth {
    let iterations = 1 << (max_depth - d + min_depth)
    let mut sum = 0L
    for _ in 0..<iterations {
      let tree = create(d)
      tree.cal_hash()
      sum = sum + tree.get_hash()
    }
    println("\{iterations}\t trees of depth \{d}\t root hash sum: \{sum}")
    d = d + 2
  }
  long_lived_tree.cal_hash()
  println(
    "long lived tree of depth \{max_depth}\t root hash: \{long_lived_tree.get_hash()} check: \{long_lived_tree.check()}",
  )
}
