// #634 in MoonBit: a filter/map chain behind a trait object returned by a
// function, the same chain as concrete generic types, and a plain loop.
// Each variant runs three times, as the Go port's best of three, and
// prints its sum. MoonBit's core has no stderr writer, so the per-variant
// times the Go port prints to stderr are not printed.

///|
let n : Int64 = 10_000_000L

///|
let calls : Int = 100_000

///|
let short : Int64 = 100L

///|
trait Iter64 {
  next(Self) -> Int64?
}

///|
struct Counter {
  mut next : Int64
  end : Int64
}

///|
impl Iter64 for Counter with next(self) {
  if self.next >= self.end {
    None
  } else {
    let v = self.next
    self.next = v + 1L
    Some(v)
  }
}

///|
struct Filter {
  src : &Iter64
  keep : (Int64) -> Bool
}

///|
impl Iter64 for Filter with next(self) {
  while true {
    match self.src.next() {
      Some(v) => if (self.keep)(v) { return Some(v) }
      None => return None
    }
  }
  None
}

///|
struct Mapper {
  src : &Iter64
  f : (Int64) -> Int64
}

///|
impl Iter64 for Mapper with next(self) {
  match self.src.next() {
    Some(v) => Some((self.f)(v))
    None => None
  }
}

///|
fn sum(it : &Iter64) -> Int64 {
  let mut t = 0L
  while it.next() is Some(v) {
    t = t + v
  }
  t
}

///|
/// (a) The chain behind a trait object, as a function returning it.
fn erased(n : Int64) -> &Iter64 {
  let counter : &Iter64 = Counter::{ next: 0L, end: n }
  let filter : &Iter64 = Filter::{ src: counter, keep: fn(x) { x % 3L != 0L } }
  Mapper::{ src: filter, f: fn(x) { x * 2L } }
}

///|
/// (b) Concrete generic adapters, monomorphized.
struct CFilter[S] {
  src : S
  keep : (Int64) -> Bool
}

///|
fn[S : Iter64] CFilter::next(self : CFilter[S]) -> Int64? {
  while true {
    match self.src.next() {
      Some(v) => if (self.keep)(v) { return Some(v) }
      None => return None
    }
  }
  None
}

///|
fn in_place(n : Int64) -> Int64 {
  let f = CFilter::{ src: Counter::{ next: 0L, end: n }, keep: fn(x) { x % 3L != 0L } }
  let mut t = 0L
  while f.next() is Some(v) {
    t = t + v * 2L
  }
  t
}

///|
fn plain(n : Int64) -> Int64 {
  let mut t = 0L
  let mut x = 0L
  while x < n {
    if x % 3L != 0L {
      t = t + x * 2L
    }
    x = x + 1L
  }
  t
}

///|
fn best(name : String, run : () -> Int64) -> Unit {
  let mut r = 0L
  for _ in 0..<3 {
    r = run()
  }
  println("\{name} \{r}")
}

///|
fn main {
  best("dyn", fn() { sum(erased(n)) })
  best("in-place", fn() { in_place(n) })
  best("loop", fn() { plain(n) })
  best("range", fn() { sum(erased(n)) })
  best("dyn-short", fn() {
    let mut t = 0L
    for _ in 0..<calls {
      t = t + sum(erased(short))
    }
    t
  })
  best("in-place-short", fn() {
    let mut t = 0L
    for _ in 0..<calls {
      t = t + in_place(short)
    }
    t
  })
}
