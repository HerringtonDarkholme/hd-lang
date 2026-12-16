// Are We Fast Yet Havlak: loop recognition over a synthetic control-flow
// graph, with the published AWFY Vector, Set and IdentityDictionary. Node
// and loop records are mutable objects referenced by index, as the Rust
// port's boxes in vectors.

///|
struct Vector[T] {
  mut storage : Array[T?]
  mut first : Int
  mut last : Int
}

///|
fn[T] Vector::new(capacity : Int) -> Vector[T] {
  { storage: Array::make(capacity, None), first: 0, last: 0 }
}

///|
fn[T] Vector::at(self : Vector[T], i : Int) -> T? {
  if i < self.storage.length() {
    self.storage[i]
  } else {
    None
  }
}

///|
fn[T] Vector::get(self : Vector[T], i : Int) -> T {
  self.storage[i].unwrap()
}

///|
fn[T] Vector::grow(self : Vector[T], n : Int) -> Unit {
  let storage : Array[T?] = Array::make(n, None)
  for i, value in self.storage {
    storage[i] = value
  }
  self.storage = storage
}

///|
fn[T] Vector::at_put(self : Vector[T], i : Int, value : T) -> Unit {
  if self.storage.is_empty() {
    self.grow(@cmp.maximum(i + 1, 10))
  } else if i >= self.storage.length() {
    let mut n = self.storage.length()
    while n <= i {
      n = n * 2
    }
    self.grow(n)
  }
  self.storage[i] = Some(value)
  self.last = @cmp.maximum(self.last, i + 1)
}

///|
fn[T] Vector::append(self : Vector[T], value : T) -> Unit {
  if self.storage.is_empty() {
    self.grow(10)
  } else if self.last >= self.storage.length() {
    self.grow(self.storage.length() * 2)
  }
  self.storage[self.last] = Some(value)
  self.last = self.last + 1
}

///|
fn[T] Vector::size(self : Vector[T]) -> Int {
  self.last - self.first
}

///|
fn[T] Vector::remove_first(self : Vector[T]) -> T? {
  if self.first == self.last {
    return None
  }
  self.first = self.first + 1
  self.at(self.first - 1)
}

///|
fn[T] Vector::remove_all(self : Vector[T]) -> Unit {
  self.first = 0
  self.last = 0
  self.storage = Array::make(self.storage.length(), None)
}

///|
fn[T : Eq] Vector::has(self : Vector[T], value : T) -> Bool {
  for i in self.first..<self.last {
    if self.at(i) is Some(v) && v == value {
      return true
    }
  }
  false
}

///|
struct Set {
  items : Vector[Int]
}

///|
fn Set::new() -> Set {
  { items: Vector::new(10) }
}

///|
fn Set::add(self : Set, value : Int) -> Unit {
  if !self.items.has(value) {
    self.items.append(value)
  }
}

///|
struct BasicBlock {
  name : Int
  in_edges : Vector[Int]
  out_edges : Vector[Int]
}

///|
struct Edge {
  from : Int
  to : Int
}

///|
struct Cfg {
  mut start : Int?
  blocks : Vector[BasicBlock]
  edges : Vector[Edge]
}

///|
fn Cfg::new() -> Cfg {
  { start: None, blocks: Vector::new(0), edges: Vector::new(0) }
}

///|
fn Cfg::create_node(self : Cfg, name : Int) -> Int {
  if self.blocks.at(name) is None {
    self.blocks.at_put(name, { name, in_edges: Vector::new(2), out_edges: Vector::new(2) })
  }
  if self.blocks.size() == 1 {
    self.start = Some(name)
  }
  name
}

///|
fn Cfg::edge(self : Cfg, from : Int, to : Int) -> Unit {
  let f = self.create_node(from)
  let t = self.create_node(to)
  self.blocks.get(f).out_edges.append(t)
  self.blocks.get(t).in_edges.append(f)
  self.edges.append({ from: f, to: t })
}

///|
struct Entry {
  hash : UInt
  key : Int
  mut value : Int
  mut next : Int?
}

///|
struct IdentityDictionary {
  mut buckets : Array[Int?]
  entries : Array[Entry]
  mut size : Int
}

///|
fn IdentityDictionary::new() -> IdentityDictionary {
  { buckets: Array::make(16, None), entries: [], size: 0 }
}

///|
fn identity_hash(key : Int) -> UInt {
  let hash = key.reinterpret_as_uint()
  hash ^ (hash >> 16)
}

///|
fn IdentityDictionary::at(self : IdentityDictionary, key : Int) -> Int? {
  let h = identity_hash(key)
  let mut current = self.buckets[h.reinterpret_as_int() & (self.buckets.length() - 1)]
  while current is Some(i) {
    let e = self.entries[i]
    if e.hash == h && e.key == key {
      return Some(e.value)
    }
    current = e.next
  }
  None
}

///|
fn IdentityDictionary::entry(self : IdentityDictionary, key : Int, value : Int, hash : UInt) -> Int {
  let id = self.entries.length()
  self.entries.push({ key, value, hash, next: None })
  id
}

///|
fn IdentityDictionary::at_put(self : IdentityDictionary, key : Int, value : Int) -> Unit {
  let h = identity_hash(key)
  let bucket = h.reinterpret_as_int() & (self.buckets.length() - 1)
  match self.buckets[bucket] {
    Some(head) => {
      let mut current = head
      while true {
        let e = self.entries[current]
        if e.hash == h && e.key == key {
          e.value = value
          break
        }
        match e.next {
          Some(next) => current = next
          None => {
            let new = self.entry(key, value, h)
            self.entries[current].next = Some(new)
            self.size = self.size + 1
            break
          }
        }
      }
    }
    None => {
      let new = self.entry(key, value, h)
      self.buckets[bucket] = Some(new)
      self.size = self.size + 1
    }
  }
  if self.size > self.buckets.length() {
    self.resize()
  }
}

///|
fn IdentityDictionary::resize(self : IdentityDictionary) -> Unit {
  let n = self.buckets.length()
  let old = self.buckets
  self.buckets = Array::make(n * 2, None)
  for i, slot in old {
    guard slot is Some(head) else { continue }
    if self.entries[head].next is None {
      self.buckets[self.entries[head].hash.reinterpret_as_int() & (n * 2 - 1)] = Some(head)
      continue
    }
    let mut lo_head : Int? = None
    let mut lo_tail : Int? = None
    let mut hi_head : Int? = None
    let mut hi_tail : Int? = None
    let mut current : Int? = Some(head)
    while current is Some(id) {
      if (self.entries[id].hash.reinterpret_as_int() & n) == 0 {
        match lo_tail {
          Some(tail) => self.entries[tail].next = Some(id)
          None => lo_head = Some(id)
        }
        lo_tail = Some(id)
      } else {
        match hi_tail {
          Some(tail) => self.entries[tail].next = Some(id)
          None => hi_head = Some(id)
        }
        hi_tail = Some(id)
      }
      current = self.entries[id].next
    }
    if lo_tail is Some(tail) {
      self.entries[tail].next = None
      self.buckets[i] = lo_head
    }
    if hi_tail is Some(tail) {
      self.entries[tail].next = None
      self.buckets[i + n] = hi_head
    }
  }
}

///|
fn IdentityDictionary::remove_all(self : IdentityDictionary) -> Unit {
  self.buckets = Array::make(self.buckets.length(), None)
  self.entries.clear()
  self.size = 0
}

///|
struct SimpleLoop {
  reducible : Bool
  mut parent : Int?
  mut root : Bool
  mut nesting : Int
  mut depth : Int
  mut counter : Int
  blocks : Set
  children : Set
  header : Int?
}

///|
fn SimpleLoop::new(bb : Int?, reducible : Bool) -> SimpleLoop {
  let blocks = Set::new()
  if bb is Some(b) {
    blocks.add(b)
  }
  {
    reducible,
    parent: None,
    root: false,
    nesting: 0,
    depth: 0,
    counter: 0,
    blocks,
    children: Set::new(),
    header: bb,
  }
}

///|
fn SimpleLoop::set_nesting(self : SimpleLoop, n : Int) -> Unit {
  self.nesting = n
  if n == 0 {
    self.root = true
  }
}

///|
struct Lsg {
  mut counter : Int
  loops : Vector[SimpleLoop]
  root : Int
}

///|
fn Lsg::new() -> Lsg {
  let root = SimpleLoop::new(None, true)
  root.set_nesting(0)
  root.counter = 0
  let loops = Vector::new(0)
  loops.append(root)
  { counter: 1, loops, root: 0 }
}

///|
fn Lsg::create(self : Lsg, bb : Int, reducible : Bool) -> Int {
  let value = SimpleLoop::new(Some(bb), reducible)
  value.counter = self.counter
  self.counter = self.counter + 1
  let id = self.loops.last
  self.loops.append(value)
  id
}

///|
fn Lsg::set_parent(self : Lsg, id : Int, parent : Int) -> Unit {
  self.loops.get(id).parent = Some(parent)
  self.loops.get(parent).children.add(id)
}

///|
fn Lsg::calculate_nesting(self : Lsg) -> Unit {
  for id in self.loops.first..<self.loops.last {
    let value = self.loops.get(id)
    if !value.root && value.parent is None {
      self.set_parent(id, self.root)
    }
  }
  self.calculate_nesting_rec(self.root, 0)
}

///|
fn Lsg::calculate_nesting_rec(self : Lsg, id : Int, depth : Int) -> Unit {
  let value = self.loops.get(id)
  value.depth = depth
  let mut i = value.children.items.first
  while i < value.children.items.last {
    let child = value.children.items.get(i)
    self.calculate_nesting_rec(child, depth + 1)
    let nesting = 1 + self.loops.get(child).nesting
    if value.nesting < nesting {
      value.set_nesting(nesting)
    }
    i = i + 1
  }
}

///|
struct UnionFindNode {
  mut parent : Int
  mut bb : Int?
  mut dfs : Int
  mut loop_id : Int?
}

///|
fn UnionFindNode::new() -> UnionFindNode {
  { parent: 0, bb: None, dfs: 0, loop_id: None }
}

///|
let unvisited : Int = 2147483647

///|
let max_non_back_preds : Int = 32 * 1024

///|
enum Kind {
  NonHeader
  Dead
  Reducible
  Irreducible
  SelfLoop
} derive(Eq)

///|
struct Finder {
  non_back : Vector[Set]
  back : Vector[Vector[Int]]
  number : IdentityDictionary
  mut max_size : Int
  mut header : Array[Int]
  mut kind : Array[Kind]
  mut last : Array[Int]
  mut nodes : Array[UnionFindNode]
  cfg : Cfg
  lsg : Lsg
}

///|
fn Finder::new(cfg : Cfg, lsg : Lsg) -> Finder {
  {
    non_back: Vector::new(0),
    back: Vector::new(0),
    number: IdentityDictionary::new(),
    max_size: 0,
    header: [],
    kind: [],
    last: [],
    nodes: [],
    cfg,
    lsg,
  }
}

///|
fn Finder::ancestor(self : Finder, w : Int, v : Int) -> Bool {
  w <= v && v <= self.last[w]
}

///|
fn Finder::dfs(self : Finder, bb : Int, current : Int) -> Int {
  let node = self.nodes[current]
  node.parent = current
  node.bb = Some(bb)
  node.dfs = current
  node.loop_id = None
  let block = self.cfg.blocks.get(bb)
  self.number.at_put(block.name, current)
  let mut last = current
  let edges = block.out_edges
  for i in 0..<edges.size() {
    let target = edges.get(i)
    if self.number.at(target) == Some(unvisited) {
      last = self.dfs(target, last + 1)
    }
  }
  self.last[current] = last
  last
}

///|
fn Finder::init_all(self : Finder) -> Unit {
  for i in self.cfg.blocks.first..<self.cfg.blocks.last {
    self.number.at_put(self.cfg.blocks.get(i).name, unvisited)
  }
  let _ = self.dfs(self.cfg.start.unwrap(), 0)
}

///|
fn Finder::identify_edges(self : Finder, size : Int) -> Unit {
  for w in 0..<size {
    self.header[w] = 0
    self.kind[w] = NonHeader
    match self.nodes[w].bb {
      Some(bb) => self.process_edges(bb, w)
      None => self.kind[w] = Dead
    }
  }
}

///|
fn Finder::process_edges(self : Finder, bb : Int, w : Int) -> Unit {
  let edges = self.cfg.blocks.get(bb).in_edges
  if edges.size() > 0 {
    for i in edges.first..<edges.last {
      let v = self.number.at(edges.get(i)).unwrap()
      if v != unvisited {
        if self.ancestor(w, v) {
          self.back.get(w).append(v)
        } else {
          self.non_back.get(w).add(v)
        }
      }
    }
  }
}

///|
fn Finder::find_set(self : Finder, start : Int) -> Int {
  let list = Vector::new(0)
  let mut node = start
  while node != self.nodes[node].parent {
    let parent = self.nodes[node].parent
    if parent != self.nodes[parent].parent {
      list.append(node)
    }
    node = parent
  }
  for i in list.first..<list.last {
    let id = list.get(i)
    self.nodes[id].parent = self.nodes[start].parent
  }
  node
}

///|
fn Finder::find_loops(self : Finder) -> Unit {
  if self.cfg.start is None {
    return
  }
  let size = self.cfg.blocks.size()
  self.non_back.remove_all()
  self.back.remove_all()
  self.number.remove_all()
  if size > self.max_size {
    self.header = Array::make(size, 0)
    self.kind = Array::make(size, NonHeader)
    self.last = Array::make(size, 0)
    self.nodes = Array::new(capacity=size)
    self.max_size = size
  }
  for i in 0..<size {
    self.non_back.append(Set::new())
    self.back.append(Vector::new(0))
    if i < self.nodes.length() {
      self.nodes[i] = UnionFindNode::new()
    } else {
      self.nodes.push(UnionFindNode::new())
    }
  }
  self.init_all()
  self.identify_edges(size)
  self.header[0] = 0
  for w = size - 1; w >= 0; w = w - 1 {
    let pool = Vector::new(0)
    guard self.nodes[w].bb is Some(bb) else { continue }
    self.step_d(w, pool)
    let work = Vector::new(0)
    for i in pool.first..<pool.last {
      work.append(pool.get(i))
    }
    if pool.size() != 0 {
      self.kind[w] = Reducible
    }
    while work.size() != 0 {
      let x = work.remove_first().unwrap()
      if self.non_back.get(self.nodes[x].dfs).items.size() > max_non_back_preds {
        return
      }
      self.step_e(w, pool, work, x)
    }
    if pool.size() > 0 || self.kind[w] == SelfLoop {
      let id = self.lsg.create(bb, self.kind[w] != Irreducible)
      self.set_loop_attributes(w, pool, id)
    }
  }
}

///|
fn Finder::step_e(self : Finder, w : Int, pool : Vector[Int], work : Vector[Int], x : Int) -> Unit {
  let index = self.nodes[x].dfs
  let mut i = self.non_back.get(index).items.first
  while i < self.non_back.get(index).items.last {
    let iter = self.non_back.get(index).items.get(i)
    let ydash = self.find_set(iter)
    let dfs = self.nodes[ydash].dfs
    if !self.ancestor(w, dfs) {
      self.kind[w] = Irreducible
      self.non_back.get(w).add(dfs)
    } else if dfs != w && !pool.has(ydash) {
      work.append(ydash)
      pool.append(ydash)
    }
    i = i + 1
  }
}

///|
fn Finder::set_loop_attributes(self : Finder, w : Int, pool : Vector[Int], id : Int) -> Unit {
  self.nodes[w].loop_id = Some(id)
  for i in pool.first..<pool.last {
    let node = pool.get(i)
    self.header[self.nodes[node].dfs] = w
    self.nodes[node].parent = w
    match self.nodes[node].loop_id {
      Some(child) => self.lsg.set_parent(child, id)
      None => self.lsg.loops.get(id).blocks.add(self.nodes[node].bb.unwrap())
    }
  }
}

///|
fn Finder::step_d(self : Finder, w : Int, pool : Vector[Int]) -> Unit {
  let mut i = self.back.get(w).first
  while i < self.back.get(w).last {
    let v = self.back.get(w).get(i)
    if v != w {
      pool.append(self.find_set(v))
    } else {
      self.kind[w] = SelfLoop
    }
    i = i + 1
  }
}

///|
struct App {
  cfg : Cfg
  lsg : Lsg
}

///|
fn App::new() -> App {
  let cfg = Cfg::new()
  let _ = cfg.create_node(0)
  { cfg, lsg: Lsg::new() }
}

///|
fn App::diamond(self : App, start : Int) -> Int {
  self.cfg.edge(start, start + 1)
  self.cfg.edge(start, start + 2)
  self.cfg.edge(start + 1, start + 3)
  self.cfg.edge(start + 2, start + 3)
  start + 3
}

///|
fn App::straight(self : App, start : Int, n : Int) -> Int {
  for i in 0..<n {
    self.cfg.edge(start + i, start + i + 1)
  }
  start + n
}

///|
fn App::base_loop(self : App, from : Int) -> Int {
  let header = self.straight(from, 1)
  let diamond1 = self.diamond(header)
  let d11 = self.straight(diamond1, 1)
  let diamond2 = self.diamond(d11)
  let footer = self.straight(diamond2, 1)
  self.cfg.edge(diamond2, d11)
  self.cfg.edge(diamond1, header)
  self.cfg.edge(footer, from)
  self.straight(footer, 1)
}

///|
fn App::construct_simple(self : App) -> Unit {
  let _ = self.cfg.create_node(0)
  let _ = self.base_loop(0)
  let _ = self.cfg.create_node(1)
  self.cfg.edge(0, 2)
}

///|
fn App::construct(self : App, par : Int, ppar : Int, pppar : Int) -> Unit {
  let mut n = 2
  for _ in 0..<par {
    let _ = self.cfg.create_node(n + 1)
    self.cfg.edge(2, n + 1)
    n = n + 1
    for _ in 0..<ppar {
      let top = n
      n = self.straight(n, 1)
      for _ in 0..<pppar {
        n = self.base_loop(n)
      }
      let bottom = self.straight(n, 1)
      self.cfg.edge(n, top)
      n = bottom
    }
    self.cfg.edge(n, 1)
  }
}

///|
fn App::run(self : App, dummy : Int, iterations : Int, par : Int, ppar : Int, pppar : Int) -> (Int, Int) {
  self.construct_simple()
  for _ in 0..<dummy {
    Finder::new(self.cfg, self.lsg).find_loops()
  }
  self.construct(par, ppar, pppar)
  Finder::new(self.cfg, self.lsg).find_loops()
  for _ in 0..<iterations {
    Finder::new(self.cfg, Lsg::new()).find_loops()
  }
  self.lsg.calculate_nesting()
  (self.lsg.loops.size(), self.cfg.blocks.size())
}

///|
fn main {
  let args = @env.args()
  let inner = if args.length() > 1 {
    @string.parse_int(args[1]) catch { _ => 1 }
  } else {
    1
  }
  let (loops, nodes) = App::new().run(inner, 50, 10, 10, 5)
  println("\{loops}\n\{nodes}")
}
