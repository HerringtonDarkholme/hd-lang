# Module `std.random`

Random numbers: the host capability `Random` and its deterministic provider.

<a id="SeededRandom"></a>
## `SeededRandom`

```hd
pub struct SeededRandom:
    # private fields omitted
```

The deterministic `Random` provider: a seeded generator for tests, with no host access.
See [std-random.seeded.decl-ref](spec/std/random.md#r-std-random.seeded.decl-ref).

`impl SeededRandom`

<h3 id="SeededRandom.new"><code>pub fn new(seed: u64) -&gt; *mut SeededRandom</code></h3>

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

`impl Rng`

<h3 id="Rng.new"><code>pub fn new(seed: u64) -&gt; *mut Rng</code></h3>

Returns the generator of `seed`.
See [std-random.rng.new-ref](spec/std/random.md#r-std-random.rng.new-ref).

<h3 id="Rng.next_u64"><code>pub fn next_u64(&amp;mut self) -&gt; u64</code></h3>

The next random `u64`.
See [std-random.rng.next-u64](spec/std/random.md#r-std-random.rng.next-u64).

<h3 id="Rng.int"><code>pub fn int[N &lt; Integer](&amp;mut self, range: Range[N]) -&gt; N</code></h3>

A random integer of `range`, each with the same chance.
See [std-random.rng.int.generic-ref](spec/std/random.md#r-std-random.rng.int.generic-ref).

<h3 id="Rng.float"><code>pub fn float(&amp;mut self) -&gt; f64</code></h3>

A random float from 0 up to, not including, 1.
See [std-random.rng.float-ref](spec/std/random.md#r-std-random.rng.float-ref).

<h3 id="Rng.bool"><code>pub fn bool(&amp;mut self) -&gt; bool</code></h3>

A random `bool`, each value with the same chance.
See [std-random.rng.bool-ref](spec/std/random.md#r-std-random.rng.bool-ref).

<h3 id="Rng.choose"><code>pub fn choose[T](&amp;mut self, mut items: List[T]) -&gt; T?</code></h3>

One of `items`, each with the same chance, or `.None` for an empty list.
See [std-random.rng.choose-ref](spec/std/random.md#r-std-random.rng.choose-ref).

<h3 id="Rng.shuffle"><code>pub fn shuffle[T](&amp;mut self, items: &amp;mut List[T]) -&gt; void</code></h3>

Reorders `items` at random, each permutation with the same chance.
See [std-random.rng.shuffle-ref](spec/std/random.md#r-std-random.rng.shuffle-ref).

<h3 id="Rng.sample"><code>pub fn sample[T](&amp;mut self, items: List[T], count: usize) -&gt; List[T]</code></h3>

`count` of `items`, drawn without replacement in random order.
See [std-random.rng.sample-ref](spec/std/random.md#r-std-random.rng.sample-ref).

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

<a id="rng"></a>
## `rng`

```hd
pub fn rng() -> *mut Rng $ Random
```

Returns a generator seeded from the `Random` provider that covers the call.
See [std-random.rng.from-random-ref](spec/std/random.md#r-std-random.rng.from-random-ref).

Reference: [std.random](spec/std/random.md)
