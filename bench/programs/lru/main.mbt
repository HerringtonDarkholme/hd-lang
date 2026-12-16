// LRU cache (programming-language-benchmarks): a hash map from key to node
// of a doubly linked list ordered by use, as the Rust port's map of weak
// pointers into an Rc list. MoonBit's nodes are garbage-collected objects
// with mutable links.

///|
struct Node[K, V] {
  mut prev : Node[K, V]?
  mut next : Node[K, V]?
  mut key : K
  mut value : V
}

///|
struct LinkedList[K, V] {
  mut head : Node[K, V]?
  mut tail : Node[K, V]?
  mut len : Int
}

///|
fn[K, V] LinkedList::add(self : LinkedList[K, V], key : K, value : V) -> Node[K, V] {
  let node = { prev: None, next: None, key, value }
  self.add_node(node)
  self.len = self.len + 1
  node
}

///|
fn[K, V] LinkedList::add_node(self : LinkedList[K, V], node : Node[K, V]) -> Unit {
  node.next = None
  match self.tail {
    None => {
      node.prev = None
      self.head = Some(node)
    }
    Some(tail) => {
      node.prev = Some(tail)
      tail.next = Some(node)
    }
  }
  self.tail = Some(node)
}

///|
fn[K, V] LinkedList::remove(self : LinkedList[K, V], node : Node[K, V]) -> Unit {
  if self.head is Some(head) && physical_equal(head, node) {
    self.head = node.next
  }
  if self.tail is Some(tail) && physical_equal(tail, node) {
    self.tail = node.prev
  }
  if node.prev is Some(prev) {
    prev.next = node.next
  }
  if node.next is Some(next) {
    next.prev = node.prev
  }
}

///|
fn[K, V] LinkedList::move_to_end(self : LinkedList[K, V], node : Node[K, V]) -> Unit {
  self.remove(node)
  self.add_node(node)
}

///|
struct Lcg {
  mut seed : UInt
}

///|
fn Lcg::next(self : Lcg) -> UInt {
  self.seed = (1103515245U * self.seed + 12345U) % (1U << 31)
  self.seed
}

///|
struct Lru[K, V] {
  size : Int
  key_lookup : @hashmap.HashMap[K, Node[K, V]]
  entries : LinkedList[K, V]
}

///|
fn[K : Hash + Eq, V] Lru::new(size : Int) -> Lru[K, V] {
  {
    size,
    key_lookup: @hashmap.HashMap::new(capacity=size),
    entries: { head: None, tail: None, len: 0 },
  }
}

///|
fn[K : Hash + Eq, V] Lru::get(self : Lru[K, V], key : K) -> V? {
  match self.key_lookup.get(key) {
    Some(node) => {
      let v = node.value
      self.entries.move_to_end(node)
      Some(v)
    }
    None => None
  }
}

///|
fn[K : Hash + Eq, V] Lru::put(self : Lru[K, V], key : K, value : V) -> Unit {
  match self.key_lookup.get(key) {
    Some(node) => {
      node.value = value
      self.entries.move_to_end(node)
    }
    None =>
      if self.entries.len == self.size {
        if self.entries.head is Some(head) {
          self.key_lookup.remove(head.key)
          head.key = key
          head.value = value
          self.key_lookup.set(key, head)
          self.entries.move_to_end(head)
        }
      } else {
        let node = self.entries.add(key, value)
        self.key_lookup.set(key, node)
      }
  }
}

///|
fn arg(index : Int, default : Int) -> Int {
  let args = @env.args()
  if index < args.length() {
    @string.parse_int(args[index]) catch { _ => default }
  } else {
    default
  }
}

///|
fn main {
  let size = arg(1, 100)
  let n = arg(2, 10000)
  let modular = size.reinterpret_as_uint() * 10U
  let rng0 : Lcg = { seed: 0U }
  let rng1 : Lcg = { seed: 1U }
  let lru : Lru[UInt, UInt] = Lru::new(size)
  let mut hit = 0
  let mut missed = 0
  for _ in 0..<n {
    let n0 = rng0.next() % modular
    lru.put(n0, n0)
    let n1 = rng1.next() % modular
    if lru.get(n1) is Some(_) {
      hit = hit + 1
    } else {
      missed = missed + 1
    }
  }
  println("\{hit}\n\{missed}")
}
