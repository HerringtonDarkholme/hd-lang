# Module `std.random`

Random numbers: the host capability `Random` and its deterministic provider.

## Structs

- [`SeededRandom`](#SeededRandom): The deterministic `Random` provider: a seeded generator for tests, with no host access.
- [`Rng`](#Rng): A random generator: seeded, so its draws repeat for one seed.

## Traits

- [`Random`](#Random): The host capability to fill bytes from the system random source.

## Functions

- [`fill`](#fill): `count` random bytes of the covering `Random` provider.
- [`rng`](#rng): Returns a generator seeded from the `Random` provider that covers the call.

<a id="Random"></a>
## `Random`

```hd
pub trait Random:
    fn next_u64(&mut self) -> u64
    fn fill(&mut self, count: usize) -> List[u8]
```

The host capability to fill bytes from the system random source.
See [std-random.decl-ref](spec/std/random.md#r-std-random.decl-ref).

<a id="fill"></a>
## `fill`

```hd
pub fn fill(count: usize) -> List[u8] $ Random
```

`count` random bytes of the covering `Random` provider.
See [std-random.fill-free](spec/std/random.md#r-std-random.fill-free).

<a id="SeededRandom"></a>
## `SeededRandom`

```hd
pub struct SeededRandom:
    # private fields omitted
```

The deterministic `Random` provider: a seeded generator for tests, with no host access.
See [std-random.seeded.decl-ref](spec/std/random.md#r-std-random.seeded.decl-ref).

<a id="SeededRandom.new"></a>
### `SeededRandom.new`

```hd
pub fn new(seed: u64) -> *mut SeededRandom
```

Returns the provider of `seed`; two providers of one seed answer the same.
See [std-random.seeded.new-ref](spec/std/random.md#r-std-random.seeded.new-ref).

<a id="Rng"></a>
## `Rng`

```hd
pub struct Rng:
    # private fields omitted
```

A random generator: seeded, so its draws repeat for one seed.
Its draws are predictable from the seed, so never use them for a secret; `Random.fill` draws from the host's source.
See [std-random.rng.decl-struct](spec/std/random.md#r-std-random.rng.decl-struct).

<a id="Rng.new"></a>
### `Rng.new`

```hd
pub fn new(seed: u64) -> *mut Rng
```

Returns the generator of `seed`.
See [std-random.rng.new-ref](spec/std/random.md#r-std-random.rng.new-ref).

<a id="Rng.next_u64"></a>
### `Rng.next_u64`

```hd
pub fn next_u64(&mut self) -> u64
```

The next random `u64`.
See [std-random.rng.next-u64](spec/std/random.md#r-std-random.rng.next-u64).

<a id="Rng.int"></a>
### `Rng.int`

```hd
pub fn int[N < Integer](&mut self, range: Range[N]) -> N
```

A random integer of `range`, each with the same chance.
See [std-random.rng.int.generic-ref](spec/std/random.md#r-std-random.rng.int.generic-ref).

<a id="Rng.float"></a>
### `Rng.float`

```hd
pub fn float(&mut self) -> f64
```

A random float from 0 up to, not including, 1.
See [std-random.rng.float-ref](spec/std/random.md#r-std-random.rng.float-ref).

<a id="Rng.bool"></a>
### `Rng.bool`

```hd
pub fn bool(&mut self) -> bool
```

A random `bool`, each value with the same chance.
See [std-random.rng.bool-ref](spec/std/random.md#r-std-random.rng.bool-ref).

<a id="Rng.choose"></a>
### `Rng.choose`

```hd
pub fn choose[T](&mut self, mut items: List[T]) -> T?
```

One of `items`, each with the same chance, or `.None` for an empty list.
See [std-random.rng.choose-ref](spec/std/random.md#r-std-random.rng.choose-ref).

<a id="Rng.shuffle"></a>
### `Rng.shuffle`

```hd
pub fn shuffle[T](&mut self, items: &mut List[T]) -> void
```

Reorders `items` at random, each permutation with the same chance.
See [std-random.rng.shuffle-ref](spec/std/random.md#r-std-random.rng.shuffle-ref).

<a id="Rng.sample"></a>
### `Rng.sample`

```hd
pub fn sample[T](&mut self, items: List[T], count: usize) -> List[T]
```

`count` of `items`, drawn without replacement in random order.
See [std-random.rng.sample-ref](spec/std/random.md#r-std-random.rng.sample-ref).

<a id="rng"></a>
## `rng`

```hd
pub fn rng() -> *mut Rng $ Random
```

Returns a generator seeded from the `Random` provider that covers the call.
See [std-random.rng.from-random-ref](spec/std/random.md#r-std-random.rng.from-random-ref).

Reference: [std.random](spec/std/random.md)
