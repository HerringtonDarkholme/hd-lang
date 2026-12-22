# Module `std.cmp`

Comparing and ordering values: `std.core.Eq`, `std.cmp.PartialOrd`, `std.cmp.Ord` and `std.cmp.Ordering`.

`Eq` is the `==` operator. `Ord` says a type has a total order: `a.cmp(&b)`
returns an `Ordering`, `Less`, `Equal` or `Greater`, and sorting, `std.cmp.min`,
`std.cmp.max` and ordered collections use it. `PartialOrd` is the weaker form for
types where some pairs do not compare, such as floats with NaN:
`std.cmp.PartialOrd.partial_cmp` returns `.None` for those. Derive all of them with
`@derive(Eq, PartialOrd, Ord)`; the order is field by field, in declaration
order. Chain keys by hand with `std.cmp.Ordering.then`. Wrap a value in `std.cmp.Reverse` to
sort the other way.

Most programs need only `@derive(Eq, Ord)` and `Ordering.then`.

## Examples

```hd
use std.cmp.{Ord, Ordering, PartialOrd, max}

struct Version:
    major: i32
    minor: i32

impl Eq for Version:
    fn eq(&self, other: &Version) -> bool:
        self.major == other.major && self.minor == other.minor

impl PartialOrd for Version:
    fn partial_cmp(&self, other: &Version) -> Ordering?:
        .Some(self.major.cmp(&other.major).then(self.minor.cmp(&other.minor)))

impl Ord for Version:
    fn cmp(&self, other: &Version) -> Ordering:
        self.major.cmp(&other.major).then(self.minor.cmp(&other.minor))

a := Version { major: 1, minor: 9 }
b := Version { major: 2, minor: 0 }
assert_equal(a.cmp(&b), Ordering.Less)
assert(a < b)
assert_equal(max(a, b).major, 2)
```

## `Reverse`

```hd
pub struct Reverse[T]:
    pub value: T
```

A wrapper that orders its value backwards.

Use it to sort descending, or to make a max-heap from a min-heap.

### Examples

```hd
use std.cmp.{Ordering, Reverse}

assert_equal(Reverse { value: 1 }.cmp(&Reverse { value: 2 }), Ordering.Greater)
let mut items = [Reverse { value: 1 }, Reverse { value: 3 }, Reverse { value: 2 }]
items.sort()
assert_equal(items[0].value, 3)
```

### `Reverse.value`

```hd
pub value: T
```

The wrapped value.

- `impl Eq for Reverse[T]`
- `impl PartialOrd for Reverse[T]`
- `impl Ord for Reverse[T]`
- `impl Debug for Reverse[T]` (derived)

## `Id`

```hd
pub struct Id[T]:
    pub target: *T
```

A reference that compares and hashes by where it points, not by the value
there.

Use it as a map key to keep one entry per object, even when two objects hold
equal values.

### Examples

```hd
use std.cmp.Id

x := box(5)
y := box(5)
assert(Id { target: x } == Id { target: x })
assert(Id { target: x } != Id { target: y })
```

### `Id.target`

```hd
pub target: *T
```

The reference.

- `impl Eq for Id[T]`
- `impl Hash for Id[T]`

## `DeepVisits`

```hd
pub struct DeepVisits:
    # private fields omitted
```

The pairs of references a `std.cmp.deep_equal` call is comparing; derived `std.cmp.DeepEq` uses it to stop at cycles.


## `Ordering`

```hd
pub enum Ordering:
    Less
    Equal
    Greater
```

How two values compare: `Less`, `Equal` or `Greater`.

It is what `std.cmp.Ord.cmp` returns, and what a sort comparator returns.

### Examples

```hd
use std.cmp.Ordering

assert_equal(1.cmp(&2), Ordering.Less)
assert_equal("b".cmp(&"a"), Ordering.Greater)
assert_equal(3.cmp(&3), Ordering.Equal)
```

### `Ordering.then`

```hd
pub fn then(self, other: Ordering) -> Ordering
```

Returns `self` unless it is `Equal`, and `other` otherwise.

Use it to compare by one key and break ties with the next.

#### Examples

```hd
use std.cmp.Ordering

by_length := "bb".len().cmp(&"aa".len())
assert_equal(by_length.then("bb".cmp(&"aa")), Ordering.Greater)
assert_equal(Ordering.Less.then(Ordering.Greater), Ordering.Less)
```

- `impl Debug for Ordering` (derived)
- `impl Eq for Ordering` (derived)

## `PartialOrd`

```hd
pub trait PartialOrd < Eq:
    fn partial_cmp(&self, other: &Self) -> Ordering?
```

A partial order: `std.cmp.PartialOrd.partial_cmp` returns `.None` for values that cannot be
compared.

Floats are the common case, since NaN compares with nothing. The `<`, `<=`,
`>` and `>=` operators use it. Implement `std.cmp.Ord` instead when every pair
compares.

### Examples

```hd
use std.cmp.Ordering

assert_equal(2.5.partial_cmp(&1.0), .Some(Ordering.Greater))
nan := 0.0 / 0.0
assert(nan.partial_cmp(&1.0).is_none())
assert(!(nan < 1.0) && !(nan > 1.0))
```

## `Ord`

```hd
pub trait Ord < PartialOrd:
    fn cmp(&self, other: &Self) -> Ordering
```

A total order: `std.cmp.Ord.cmp` always returns an `std.cmp.Ordering`, and agrees with
`std.cmp.PartialOrd.partial_cmp`.

Sorting, `std.cmp.min`, `std.cmp.max`, `std.cmp.clamp` and ordered collections need it. Derive it
with `@derive(Eq, PartialOrd, Ord)`, or write `cmp` by hand to order by
chosen keys.

### Examples

```hd
use std.cmp.{Ord, Ordering, PartialOrd}

struct Version:
    major: i32
    minor: i32

impl Eq for Version:
    fn eq(&self, other: &Version) -> bool:
        self.major == other.major && self.minor == other.minor

impl PartialOrd for Version:
    fn partial_cmp(&self, other: &Version) -> Ordering?:
        .Some(self.major.cmp(&other.major).then(self.minor.cmp(&other.minor)))

impl Ord for Version:
    fn cmp(&self, other: &Version) -> Ordering:
        self.major.cmp(&other.major).then(self.minor.cmp(&other.minor))

let mut versions = [Version { major: 2, minor: 0 }, Version { major: 1, minor: 5 }]
versions.sort()
assert_equal(versions[0].major, 1)
```

Derived, the fields compare in their declared order:

```hd
use std.cmp.{Ord, Ordering, PartialOrd, max}

@derive(Eq, PartialOrd, Ord, Debug)
struct Version:
    major: i32
    minor: i32

# Derived, the fields compare in order: `major` first, then `minor`.
assert(Version { major: 1, minor: 9 } < Version { major: 2, minor: 0 })
assert_equal(Version { major: 1, minor: 2 }.cmp(&Version { major: 1, minor: 3 }), Ordering.Less)
assert_equal(max(Version { major: 1, minor: 0 }, Version { major: 0, minor: 7 }), Version { major: 1, minor: 0 })
```

## `DeepEq`

```hd
pub trait DeepEq:
    fn deep_eq(&self, other: &Self, visits: &mut DeepVisits) -> bool
```

Types that `std.cmp.deep_equal` can compare through references, member by member.

Derive it with `@derive(DeepEq)`. A cycle of references ends the walk as equal
instead of looping.

### Examples

```hd
use std.cmp.{DeepEq, deep_equal}

@derive(DeepEq)
struct Node:
    value: i32
    next: (*Node)?

a := Node { value: 1, next: .Some(box(Node { value: 2, next: .None })) }
b := Node { value: 1, next: .Some(box(Node { value: 2, next: .None })) }
c := Node { value: 1, next: .None }
assert(deep_equal(&a, &b))
assert(!deep_equal(&a, &c))
```

## `min`

```hd
pub fn min[T < Ord](a: T, b: T) -> T
```

Returns the smaller of two values; the first when they are equal.

### Examples

```hd
use std.cmp.min

assert_equal(min(3, 5), 3)
assert_equal(min("b", "a"), "a")
```

## `max`

```hd
pub fn max[T < Ord](a: T, b: T) -> T
```

Returns the larger of two values; the second when they are equal.

### Examples

```hd
use std.cmp.max

assert_equal(max(3, 5), 5)
assert_equal(max("b", "a"), "b")
```

## `clamp`

```hd
pub fn clamp[T < Ord](value: T, low: T, high: T) -> T
```

Returns `value`, or `low` if it is below, or `high` if it is above.

### Panics

Panics when `low` is greater than `high`.

### Examples

```hd
use std.cmp.clamp

assert_equal(clamp(10, 0, 5), 5)
assert_equal(clamp(-3, 0, 5), 0)
assert_equal(clamp(3, 0, 5), 3)
```

## `deep_equal`

```hd
pub fn deep_equal[T < DeepEq](left: T, right: T) -> bool
```

Tells whether two values are equal member by member, following references.

`==` on references compares the places; this compares the values behind
them. A pair of references met again while comparing counts as equal, so
cyclic data terminates.

### Examples

```hd
use std.cmp.deep_equal

x := box(5)
y := box(5)
assert(deep_equal(x, y))
assert(!deep_equal(x, box(6)))
```

## Traits

- `std.cmp.Eq`: The one equality trait: `==` and `!=` invoke its `eq`, which must be reflexive.
