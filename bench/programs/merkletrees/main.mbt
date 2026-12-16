// merkletrees in the Go/hd shape: a trait object per node, Leaf and Branch.

///|
trait MNode {
  cal_hash(Self) -> Unit
  hash(Self) -> Int64
  check(Self) -> Bool
}

///|
struct Leaf {
  value : Int64
  mut cached : Int64?
}

///|
impl MNode for Leaf with cal_hash(self) {
  if self.cached is None {
    self.cached = Some(self.value)
  }
}

///|
impl MNode for Leaf with hash(self) {
  match self.cached {
    Some(h) => h
    None => -1L
  }
}

///|
impl MNode for Leaf with check(self) {
  self.cached is Some(_)
}

///|
struct Branch {
  left : &MNode
  right : &MNode
  mut cached : Int64?
}

///|
impl MNode for Branch with cal_hash(self) {
  if self.cached is None {
    self.left.cal_hash()
    self.right.cal_hash()
    self.cached = Some(self.left.hash() + self.right.hash())
  }
}

///|
impl MNode for Branch with hash(self) {
  match self.cached {
    Some(h) => h
    None => -1L
  }
}

///|
impl MNode for Branch with check(self) {
  self.cached is Some(_) && self.left.check() && self.right.check()
}

///|
fn create(depth : Int) -> &MNode {
  if depth > 0 {
    (Branch::{ left: create(depth - 1), right: create(depth - 1), cached: None } as &MNode)
  } else {
    (Leaf::{ value: 1L, cached: None } as &MNode)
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
  let depth = max_depth + 1
  let stretch = create(depth)
  stretch.cal_hash()
  println("stretch tree of depth \{depth}\t root hash: \{stretch.hash()} check: \{stretch.check()}")
  let long_lived = create(max_depth)
  let mut d = min_depth
  while d <= max_depth {
    let iterations = 1 << (max_depth - d + min_depth)
    let mut sum = 0L
    for _ in 0..<iterations {
      let tree = create(d)
      tree.cal_hash()
      sum = sum + tree.hash()
    }
    println("\{iterations}\t trees of depth \{d}\t root hash sum: \{sum}")
    d = d + 2
  }
  long_lived.cal_hash()
  println("long lived tree of depth \{max_depth}\t root hash: \{long_lived.hash()} check: \{long_lived.check()}")
}
