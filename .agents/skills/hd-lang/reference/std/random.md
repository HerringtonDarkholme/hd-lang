# Module `std.random`

Generate repeatable random numbers for simulations and tests or draw
random bytes from the system.

## Choosing a source

| Goal | Use |
|---|---|
| Start with a fresh seed from the system | `rng()` |
| Repeat a simulation or test | `Rng::new` with the same seed |
| Generate keys, tokens or salts | [`fill`] or `std.crypto` with the system source |

[`Rng`] is fast and predictable from its seed. Equal seeds produce equal
draws. Never use its output for a secret.

## Drawing values

Use [`Rng.int`] for an integer in a range and [`Rng.shuffle`] to reorder
a list. You can also draw floats from 0 to 1 and booleans, choose one
list element or take a sample.

## System randomness in tests

A function that draws from the system declares `$ Random`. A program
run by `hd` gets the real [`Random`] source. Install [`SeededRandom`]
in a test.

## Examples

```hd
use std.random.Rng

dice := Rng::new(42)
roll := dice.int(1..=6)
assert(roll >= 1 && roll <= 6)
same := Rng::new(42)
assert_equal(Rng::new(42).next_u64(), same.next_u64())
```

<a id="SeededRandom"></a>
## `SeededRandom`

```hd
pub struct SeededRandom:
    # private fields omitted
```

The test [`Random`] provider: a seeded generator with no access to the host.

Two providers made from one seed give the same bytes, so a test is
repeatable.

### Examples

```hd
use std.random.{Random, SeededRandom, fill}

let mut first: List[u8] = []
$.with(Random=SeededRandom::new(7)):
    first = fill(4)
let mut second: List[u8] = []
$.with(Random=SeededRandom::new(7)):
    second = fill(4)
assert_equal(&first, &second)
```

`impl SeededRandom`

<h3 id="SeededRandom.new"><code>pub fn new(seed: u64) -&gt; *mut SeededRandom</code></h3>

Returns the provider for `seed`; two providers of one seed answer the same.


<a id="Rng"></a>
## `Rng`

```hd
pub struct Rng:
    # private fields omitted
```

A seeded random generator.

Equal seeds give equal draws, which makes simulations and tests repeatable.
It is fast but predictable, so do not use it for secrets. It is a shared
reference: calls advance it in place. Methods draw uniformly, with no modulo
bias.

### Examples

```hd
use std.random.Rng

rng := Rng::new(1)
n := rng.int(0..10)
assert(n < 10)
assert(rng.float() < 1.0)
```

`impl Rng`

<h3 id="Rng.new"><code>pub fn new(seed: u64) -&gt; *mut Rng</code></h3>

Returns the generator for `seed`.

#### Examples

```hd
use std.random.Rng

a := Rng::new(5)
b := Rng::new(5)
assert_equal(a.next_u64(), b.next_u64())
```

<h3 id="Rng.next_u64"><code>pub fn next_u64(&amp;mut self) -&gt; u64</code></h3>

Returns the next random `u64`, using all 64 bits.


<h3 id="Rng.int"><code>pub fn int[N &lt; Integer](&amp;mut self, range: Range[N]) -&gt; N</code></h3>

Returns a random integer in `range`, each value equally likely.

Works for `a..b` and `a..=b`, with negative bounds and any integer type.

#### Panics

Panics when the range is empty.

#### Examples

```hd
use std.random.Rng

rng := Rng::new(3)
roll := rng.int(1..=6)
assert(roll >= 1 && roll <= 6)
shift := rng.int(-5..5)
assert(shift >= -5 && shift < 5)
```

<h3 id="Rng.float"><code>pub fn float(&amp;mut self) -&gt; f64</code></h3>

Returns a random float from 0 up to, but not including, 1.

Scale it to get another range: `lo + rng.float() * (hi - lo)`.

#### Examples

```hd
use std.random.Rng

x := Rng::new(9).float()
assert(x >= 0.0 && x < 1.0)
```

<h3 id="Rng.bool"><code>pub fn bool(&amp;mut self) -&gt; bool</code></h3>

Returns a random bool, each value equally likely.

#### Examples

```hd
use std.random.Rng

rng := Rng::new(2)
let mut heads = 0
for _ in 0..100:
    if rng.bool():
        heads += 1
assert(heads > 20 && heads < 80)
```

<h3 id="Rng.choose"><code>pub fn choose[T](&amp;mut self, mut items: List[T]) -&gt; T?</code></h3>

Returns one of `items`, each equally likely, or `.None` for an empty
list.

#### Examples

```hd
use std.random.Rng

rng := Rng::new(4)
pick := rng.choose(["a", "b", "c"])
assert(pick.is_some())
let empty: List[string] = []
assert(rng.choose(empty).is_none())
```

<h3 id="Rng.shuffle"><code>pub fn shuffle[T](&amp;mut self, items: &amp;mut List[T]) -&gt; void</code></h3>

Reorders `items` in place, each order equally likely.

It runs in O(n) time.

#### Examples

```hd
use std.random.Rng

rng := Rng::new(8)
let mut cards = [1, 2, 3, 4, 5]
rng.shuffle(&mut cards)
cards.sort()
assert_equal(&cards, &[1, 2, 3, 4, 5])
```

<h3 id="Rng.sample"><code>pub fn sample[T](&amp;mut self, items: List[T], count: usize) -&gt; List[T]</code></h3>

Returns `count` of `items`, chosen without repeats, in random order.

#### Panics

Panics when `count` is more than the number of items.

#### Examples

```hd
use std.random.Rng

rng := Rng::new(6)
picked := rng.sample([1, 2, 3, 4, 5], 3)
assert_equal(picked.len(), 3)
```

<a id="Random"></a>
## `Random`

```hd
pub trait Random:
    fn next_u64(&mut self) -> u64
    fn fill(&mut self, count: usize) -> List[u8]
```

The capability that supplies random numbers and bytes.

Most code calls [`fill`] or `rng()`. In a test, install a [`SeededRandom`] so
the draws repeat.

### Examples

```hd
use std.random.{Random, SeededRandom, fill}

$.with(Random=SeededRandom::new(1)):
    assert_equal(fill(4).len(), 4)
```

<h3 id="Random.next_u64"><code>fn next_u64(&amp;mut self) -&gt; u64</code></h3>

<h3 id="Random.fill"><code>fn fill(&amp;mut self, count: usize) -&gt; List[u8]</code></h3>

<a id="fill"></a>
## `fill`

```hd
pub fn fill(count: usize) -> List[u8] $ Random
```

Returns `count` random bytes from the system source.

Use it for keys, tokens and salts. The bytes come from the host's source,
not from a seeded generator, so they are not predictable.

### Examples

```hd
use std.random.{Random, SeededRandom, fill}

$.with(Random=SeededRandom::new(1)):
    bytes := fill(16)
    assert_equal(bytes.len(), 16)
```

<a id="rng"></a>
## `rng`

```hd
pub fn rng() -> *mut Rng $ Random
```

Returns a generator seeded from the [`Random`] capability.

It is the usual way to get a fresh generator: unpredictable in a real run,
repeatable in a test that installs [`SeededRandom`].

### Examples

```hd
use std.random.{Random, SeededRandom, rng}

$.with(Random=SeededRandom::new(11)):
    generator := rng()
    assert(generator.int(0..10) < 10)
```

Reference: [std.random](https://herringtondarkholme.github.io/hd-lang/std/random.html)
