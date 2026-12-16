// Are We Fast Yet CD: aircraft collision detection over a voxel map kept
// in a red-black tree keyed by 2D points, with the published AWFY
// SOMVector and RedBlackTree. Tree nodes are garbage-collected objects
// with mutable links; the Rust port keeps raw pointers plus an owner list.

///|
struct SomVector[T] {
  mut storage : Array[T?]
  first_idx : Int
  mut last_idx : Int
}

///|
fn[T] SomVector::new() -> SomVector[T] {
  { storage: [], first_idx: 0, last_idx: 0 }
}

///|
fn[T] SomVector::append(self : SomVector[T], value : T) -> Unit {
  if self.storage.is_empty() {
    self.storage = Array::make(10, None)
  } else if self.last_idx >= self.storage.length() {
    let next : Array[T?] = Array::make(self.storage.length() * 2, None)
    for i, slot in self.storage {
      next[i] = slot
    }
    self.storage = next
  }
  self.storage[self.last_idx] = Some(value)
  self.last_idx = self.last_idx + 1
}

///|
fn[T] SomVector::at(self : SomVector[T], i : Int) -> T {
  self.storage[i].unwrap()
}

///|
fn[T] SomVector::size(self : SomVector[T]) -> Int {
  self.last_idx - self.first_idx
}

///|
fn[T] SomVector::for_each(self : SomVector[T], f : (T) -> Unit) -> Unit {
  for i in self.first_idx..<self.last_idx {
    f(self.at(i))
  }
}

///|
trait Ordered {
  compare_to(Self, Self) -> Int
}

///|
struct Node[K, V] {
  key : K
  mut value : V
  mut left : Node[K, V]?
  mut right : Node[K, V]?
  mut parent : Node[K, V]?
  mut red : Bool
}

///|
fn[K, V] same(a : Node[K, V]?, b : Node[K, V]?) -> Bool {
  match (a, b) {
    (Some(x), Some(y)) => physical_equal(x, y)
    (None, None) => true
    _ => false
  }
}

///|
fn[K, V] black(x : Node[K, V]?) -> Bool {
  match x {
    None => true
    Some(n) => !n.red
  }
}

///|
struct RedBlackTree[K, V] {
  mut root : Node[K, V]?
}

///|
fn[K, V] RedBlackTree::new() -> RedBlackTree[K, V] {
  { root: None }
}

///|
fn[K, V] minimum(x : Node[K, V]) -> Node[K, V] {
  let mut x = x
  while x.left is Some(l) {
    x = l
  }
  x
}

///|
fn[K, V] successor(x : Node[K, V]) -> Node[K, V]? {
  if x.right is Some(r) {
    return Some(minimum(r))
  }
  let mut x = x
  let mut y = x.parent
  while y is Some(yn) && same(Some(x), yn.right) {
    x = yn
    y = yn.parent
  }
  y
}

///|
fn[K : Ordered, V] RedBlackTree::find_node(self : RedBlackTree[K, V], key : K) -> Node[K, V]? {
  let mut x = self.root
  while x is Some(n) {
    let c = key.compare_to(n.key)
    if c == 0 {
      return x
    }
    x = if c < 0 { n.left } else { n.right }
  }
  None
}

///|
fn[K : Ordered, V] RedBlackTree::get(self : RedBlackTree[K, V], key : K) -> V? {
  match self.find_node(key) {
    None => None
    Some(n) => Some(n.value)
  }
}

///|
fn[K, V] RedBlackTree::for_each(self : RedBlackTree[K, V], f : (K, V) -> Unit) -> Unit {
  guard self.root is Some(root) else { return }
  let mut x = Some(minimum(root))
  while x is Some(n) {
    f(n.key, n.value)
    x = successor(n)
  }
}

///|
fn[K, V] RedBlackTree::left_rotate(self : RedBlackTree[K, V], x : Node[K, V]) -> Unit {
  let y = x.right.unwrap()
  x.right = y.left
  if y.left is Some(yl) {
    yl.parent = Some(x)
  }
  y.parent = x.parent
  match x.parent {
    None => self.root = Some(y)
    Some(xp) => if same(Some(x), xp.left) { xp.left = Some(y) } else { xp.right = Some(y) }
  }
  y.left = Some(x)
  x.parent = Some(y)
}

///|
fn[K, V] RedBlackTree::right_rotate(self : RedBlackTree[K, V], y : Node[K, V]) -> Unit {
  let x = y.left.unwrap()
  y.left = x.right
  if x.right is Some(xr) {
    xr.parent = Some(y)
  }
  x.parent = y.parent
  match y.parent {
    None => self.root = Some(x)
    Some(yp) => if same(Some(y), yp.left) { yp.left = Some(x) } else { yp.right = Some(x) }
  }
  x.right = Some(y)
  y.parent = Some(x)
}

///|
fn[K : Ordered, V] RedBlackTree::put(self : RedBlackTree[K, V], key : K, value : V) -> V? {
  let mut y : Node[K, V]? = None
  let mut x = self.root
  while x is Some(n) {
    y = x
    let c = key.compare_to(n.key)
    if c < 0 {
      x = n.left
    } else if c > 0 {
      x = n.right
    } else {
      let old = n.value
      n.value = value
      return Some(old)
    }
  }
  let z = { key, value, left: None, right: None, parent: y, red: true }
  match y {
    None => self.root = Some(z)
    Some(yn) => if key.compare_to(yn.key) < 0 { yn.left = Some(z) } else { yn.right = Some(z) }
  }
  let mut x = z
  while !same(Some(x), self.root) && x.parent.unwrap().red {
    let xp = x.parent.unwrap()
    let xpp = xp.parent.unwrap()
    if same(Some(xp), xpp.left) {
      let uncle = xpp.right
      if uncle is Some(u) && u.red {
        xp.red = false
        u.red = false
        xpp.red = true
        x = xpp
      } else {
        if same(Some(x), xp.right) {
          x = xp
          self.left_rotate(x)
        }
        let xp = x.parent.unwrap()
        let xpp = xp.parent.unwrap()
        xp.red = false
        xpp.red = true
        self.right_rotate(xpp)
      }
    } else {
      let uncle = xpp.left
      if uncle is Some(u) && u.red {
        xp.red = false
        u.red = false
        xpp.red = true
        x = xpp
      } else {
        if same(Some(x), xp.left) {
          x = xp
          self.right_rotate(x)
        }
        let xp = x.parent.unwrap()
        let xpp = xp.parent.unwrap()
        xp.red = false
        xpp.red = true
        self.left_rotate(xpp)
      }
    }
  }
  self.root.unwrap().red = false
  None
}

///|
fn[K, V] RedBlackTree::remove_fixup(self : RedBlackTree[K, V], x : Node[K, V]?, p : Node[K, V]?) -> Unit {
  let mut x = x
  let mut p = p
  while !same(x, self.root) && black(x) {
    let pn = p.unwrap()
    if same(x, pn.left) {
      let mut w = pn.right.unwrap()
      if w.red {
        w.red = false
        pn.red = true
        self.left_rotate(pn)
        w = pn.right.unwrap()
      }
      if black(w.left) && black(w.right) {
        w.red = true
        x = Some(pn)
        p = pn.parent
      } else {
        if black(w.right) {
          w.left.unwrap().red = false
          w.red = true
          self.right_rotate(w)
          w = pn.right.unwrap()
        }
        w.red = pn.red
        pn.red = false
        if w.right is Some(wr) {
          wr.red = false
        }
        self.left_rotate(pn)
        x = self.root
        p = x.unwrap().parent
      }
    } else {
      let mut w = pn.left.unwrap()
      if w.red {
        w.red = false
        pn.red = true
        self.right_rotate(pn)
        w = pn.left.unwrap()
      }
      if black(w.right) && black(w.left) {
        w.red = true
        x = Some(pn)
        p = pn.parent
      } else {
        if black(w.left) {
          w.right.unwrap().red = false
          w.red = true
          self.left_rotate(w)
          w = pn.left.unwrap()
        }
        w.red = pn.red
        pn.red = false
        if w.left is Some(wl) {
          wl.red = false
        }
        self.right_rotate(pn)
        x = self.root
        p = x.unwrap().parent
      }
    }
  }
  if x is Some(xn) {
    xn.red = false
  }
}

///|
fn[K : Ordered, V] RedBlackTree::remove(self : RedBlackTree[K, V], key : K) -> V? {
  guard self.find_node(key) is Some(z) else { return None }
  let y = if z.left is None || z.right is None { z } else { successor(z).unwrap() }
  let x = if y.left is Some(_) { y.left } else { y.right }
  let mut p = y.parent
  if x is Some(xn) {
    xn.parent = y.parent
    p = xn.parent
  }
  match y.parent {
    None => self.root = x
    Some(yp) => if same(Some(y), yp.left) { yp.left = x } else { yp.right = x }
  }
  if !physical_equal(y, z) {
    if !y.red {
      self.remove_fixup(x, p)
    }
    y.parent = z.parent
    y.red = z.red
    y.left = z.left
    y.right = z.right
    if z.left is Some(zl) {
      zl.parent = Some(y)
    }
    if z.right is Some(zr) {
      zr.parent = Some(y)
    }
    match z.parent {
      Some(zp) => if same(zp.left, Some(z)) { zp.left = Some(y) } else { zp.right = Some(y) }
      None => self.root = Some(y)
    }
  } else if !y.red {
    self.remove_fixup(x, p)
  }
  Some(z.value)
}

///|
struct Vector2D {
  x : Double
  y : Double
}

///|
fn Vector2D::plus(self : Vector2D, b : Vector2D) -> Vector2D {
  { x: self.x + b.x, y: self.y + b.y }
}

///|
fn Vector2D::minus(self : Vector2D, b : Vector2D) -> Vector2D {
  { x: self.x - b.x, y: self.y - b.y }
}

///|
fn compare_numbers(a : Double, b : Double) -> Int {
  if a == b {
    0
  } else if a < b {
    -1
  } else if a > b || !a.is_nan() {
    1
  } else {
    -1
  }
}

///|
impl Ordered for Vector2D with compare_to(self, b) {
  let c = compare_numbers(self.x, b.x)
  if c != 0 {
    c
  } else {
    compare_numbers(self.y, b.y)
  }
}

///|
struct CallSign(Int)

///|
impl Ordered for CallSign with compare_to(self, b) {
  if self.0 == b.0 {
    0
  } else if self.0 < b.0 {
    -1
  } else {
    1
  }
}

///|
struct Vector3D {
  x : Double
  y : Double
  z : Double
}

///|
fn Vector3D::plus(self : Vector3D, b : Vector3D) -> Vector3D {
  { x: self.x + b.x, y: self.y + b.y, z: self.z + b.z }
}

///|
fn Vector3D::minus(self : Vector3D, b : Vector3D) -> Vector3D {
  { x: self.x - b.x, y: self.y - b.y, z: self.z - b.z }
}

///|
fn Vector3D::dot(self : Vector3D, b : Vector3D) -> Double {
  self.x * b.x + self.y * b.y + self.z * b.z
}

///|
fn Vector3D::squared_magnitude(self : Vector3D) -> Double {
  self.dot(self)
}

///|
fn Vector3D::magnitude(self : Vector3D) -> Double {
  self.squared_magnitude().sqrt()
}

///|
fn Vector3D::times(self : Vector3D, n : Double) -> Vector3D {
  { x: self.x * n, y: self.y * n, z: self.z * n }
}

///|
struct Motion {
  callsign : CallSign
  pos_one : Vector3D
  pos_two : Vector3D
}

///|
struct Collision {
  aircraft_a : CallSign
  aircraft_b : CallSign
  position : Vector3D
}

///|
struct Aircraft {
  callsign : CallSign
  position : Vector3D
}

///|
let min_x : Double = 0.0

///|
let min_y : Double = 0.0

///|
let min_z : Double = 0.0

///|
let max_x : Double = 1000.0

///|
let max_y : Double = 1000.0

///|
let max_z : Double = 10.0

///|
let proximity_radius : Double = 1.0

///|
let good_voxel_size : Double = 2.0

///|
let horizontal : Vector2D = { x: good_voxel_size, y: 0.0 }

///|
let vertical : Vector2D = { x: 0.0, y: good_voxel_size }

///|
fn is_in_voxel(voxel : Vector2D, m : Motion) -> Bool {
  if voxel.x > max_x || voxel.x < min_x || voxel.y > max_y || voxel.y < min_y {
    return false
  }
  let init = m.pos_one
  let fin = m.pos_two
  let vs = good_voxel_size
  let r = proximity_radius / 2.0
  let vx = voxel.x
  let x0 = init.x
  let xv = fin.x - init.x
  let vy = voxel.y
  let y0 = init.y
  let yv = fin.y - init.y
  let mut low_x = (vx - r - x0) / xv
  let mut high_x = (vx + vs + r - x0) / xv
  if xv < 0.0 {
    let t = low_x
    low_x = high_x
    high_x = t
  }
  let mut low_y = (vy - r - y0) / yv
  let mut high_y = (vy + vs + r - y0) / yv
  if yv < 0.0 {
    let t = low_y
    low_y = high_y
    high_y = t
  }
  ((xv == 0.0 && vx <= x0 + r && x0 - r <= vx + vs) ||
  (low_x <= 1.0 && 1.0 <= high_x) ||
  (low_x <= 0.0 && 0.0 <= high_x) ||
  (0.0 <= low_x && high_x <= 1.0)) &&
  ((yv == 0.0 && vy <= y0 + r && y0 - r <= vy + vs) ||
  (low_y <= 1.0 && 1.0 <= high_y) ||
  (low_y <= 0.0 && 0.0 <= high_y) ||
  (0.0 <= low_y && high_y <= 1.0)) &&
  (xv == 0.0 ||
  yv == 0.0 ||
  (low_y <= high_x && high_x <= high_y) ||
  (low_y <= low_x && low_x <= high_y) ||
  (low_x <= low_y && high_y <= high_x))
}

///|
fn put_into_map(map : RedBlackTree[Vector2D, SomVector[Motion]], voxel : Vector2D, m : Motion) -> Unit {
  let vec = match map.get(voxel) {
    Some(v) => v
    None => {
      let v = SomVector::new()
      let _ = map.put(voxel, v)
      v
    }
  }
  vec.append(m)
}

///|
fn recurse(
  map : RedBlackTree[Vector2D, SomVector[Motion]],
  seen : RedBlackTree[Vector2D, Bool],
  next : Vector2D,
  m : Motion,
) -> Unit {
  if !is_in_voxel(next, m) {
    return
  }
  if seen.put(next, true) is Some(_) {
    return
  }
  put_into_map(map, next, m)
  recurse(map, seen, next.minus(horizontal), m)
  recurse(map, seen, next.plus(horizontal), m)
  recurse(map, seen, next.minus(vertical), m)
  recurse(map, seen, next.plus(vertical), m)
  recurse(map, seen, next.minus(horizontal).minus(vertical), m)
  recurse(map, seen, next.minus(horizontal).plus(vertical), m)
  recurse(map, seen, next.plus(horizontal).minus(vertical), m)
  recurse(map, seen, next.plus(horizontal).plus(vertical), m)
}

///|
fn voxel_hash(p : Vector3D) -> Vector2D {
  let mut x = good_voxel_size * (p.x / good_voxel_size).to_int().to_double()
  let mut y = good_voxel_size * (p.y / good_voxel_size).to_int().to_double()
  if p.x < 0.0 {
    x = x - good_voxel_size
  }
  if p.y < 0.0 {
    y = y - good_voxel_size
  }
  { x, y }
}

///|
fn draw_motion_on_voxel_map(map : RedBlackTree[Vector2D, SomVector[Motion]], m : Motion) -> Unit {
  let seen = RedBlackTree::new()
  recurse(map, seen, voxel_hash(m.pos_one), m)
}

///|
fn reduce_collision_set(motions : SomVector[Motion]) -> SomVector[SomVector[Motion]] {
  let map = RedBlackTree::new()
  motions.for_each(fn(m) { draw_motion_on_voxel_map(map, m) })
  let result = SomVector::new()
  map.for_each(fn(_, v) { if v.size() > 1 { result.append(v) } })
  result
}

///|
fn Motion::delta(self : Motion) -> Vector3D {
  self.pos_two.minus(self.pos_one)
}

///|
fn Motion::find_intersection(self : Motion, other : Motion) -> Vector3D? {
  let init1 = self.pos_one
  let init2 = other.pos_one
  let vec1 = self.delta()
  let vec2 = other.delta()
  let radius = proximity_radius
  let a = vec2.minus(vec1).squared_magnitude()
  if a != 0.0 {
    let b = 2.0 * init1.minus(init2).dot(vec1.minus(vec2))
    let c = -radius * radius + init2.minus(init1).squared_magnitude()
    let discr = b * b - 4.0 * a * c
    if discr < 0.0 {
      return None
    }
    let v1 = (-b - discr.sqrt()) / (2.0 * a)
    let v2 = (-b + discr.sqrt()) / (2.0 * a)
    if v1 <= v2 &&
      ((v1 <= 1.0 && 1.0 <= v2) || (v1 <= 0.0 && 0.0 <= v2) || (0.0 <= v1 && v2 <= 1.0)) {
      let v = if v1 <= 0.0 { 0.0 } else { v1 }
      let result1 = init1.plus(vec1.times(v))
      let result2 = init2.plus(vec2.times(v))
      let result = result1.plus(result2).times(0.5)
      if result.x >= min_x &&
        result.x <= max_x &&
        result.y >= min_y &&
        result.y <= max_y &&
        result.z >= min_z &&
        result.z <= max_z {
        return Some(result)
      }
    }
    return None
  }
  if init2.minus(init1).magnitude() <= radius {
    Some(init1.plus(init2).times(0.5))
  } else {
    None
  }
}

///|
struct CollisionDetector {
  state : RedBlackTree[CallSign, Vector3D]
}

///|
fn CollisionDetector::handle_new_frame(self : CollisionDetector, frame : SomVector[Aircraft]) -> SomVector[Collision] {
  let motions = SomVector::new()
  let seen : RedBlackTree[CallSign, Bool] = RedBlackTree::new()
  frame.for_each(fn(a) {
    let old = self.state.put(a.callsign, a.position).unwrap_or(a.position)
    let _ = seen.put(a.callsign, true)
    motions.append({ callsign: a.callsign, pos_one: old, pos_two: a.position })
  })
  let to_remove = SomVector::new()
  self.state.for_each(fn(k, _) { if seen.get(k) is None { to_remove.append(k) } })
  to_remove.for_each(fn(k) { let _ = self.state.remove(k) })
  let all_reduced = reduce_collision_set(motions)
  let collisions = SomVector::new()
  all_reduced.for_each(fn(reduced) {
    for i in 0..<reduced.size() {
      let m1 = reduced.at(i)
      for j in (i + 1)..<reduced.size() {
        let m2 = reduced.at(j)
        if m1.find_intersection(m2) is Some(p) {
          collisions.append({ aircraft_a: m1.callsign, aircraft_b: m2.callsign, position: p })
        }
      }
    }
  })
  collisions
}

///|
fn simulate(aircraft : SomVector[CallSign], time : Double) -> SomVector[Aircraft] {
  let frame = SomVector::new()
  let mut i = 0
  while i < aircraft.size() {
    frame.append({
      callsign: aircraft.at(i),
      position: { x: time, y: @math.cos(time) * 2.0 + i.to_double() * 3.0, z: 10.0 },
    })
    frame.append({
      callsign: aircraft.at(i + 1),
      position: { x: time, y: @math.sin(time) * 2.0 + i.to_double() * 3.0, z: 10.0 },
    })
    i = i + 2
  }
  frame
}

///|
fn cd(n : Int) -> Int {
  let aircraft = SomVector::new()
  for i in 0..<n {
    aircraft.append(CallSign(i))
  }
  let detector = { state: RedBlackTree::new() }
  let mut total = 0
  for i in 0..<200 {
    total = total + detector.handle_new_frame(simulate(aircraft, i.to_double() / 10.0)).size()
  }
  total
}

///|
fn expected(n : Int) -> Int {
  match n {
    2 => 42
    10 => 390
    100 => 4305
    200 => 8655
    250 => 10830
    500 | 1000 => 14484
    _ => abort("no AWFY verification result for aircraft count")
  }
}

///|
fn main {
  let args = @env.args()
  let n = if args.length() > 1 {
    @string.parse_int(args[1]) catch { _ => abort("aircraft count") }
  } else {
    1000
  }
  let want = expected(n)
  let actual = cd(n)
  guard actual == want else { abort("AWFY CD verification: \{actual} != \{want}") }
  println(actual)
}
