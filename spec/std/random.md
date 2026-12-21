# Random

Status: standard library specification draft.

This chapter defines `std.random`, which `lib/std` writes in ordinary hd
over the language tier:

- the host capability trait `Random`;
- `SeededRandom`, its deterministic provider;
- `Rng`, a seeded generator with the draws that scripts need, and `rng`.

Which provider a command binds is CLI tier
([Host Capabilities](../cli/command-line.md#host-capabilities)).

## Random Source

`Random` draws values from a source of randomness:

```text type-fragment
pub trait Random:
    fn next_u64(&mut self) -> u64
    fn fill(&mut self, count: usize) -> List[u8]
```

1. r[std-random.decl-ref] `std.random` declares the host capability trait `Random` with the methods above. Code imports it, as in `use std.random.Random`.
2. r[std-random.next] `next_u64` returns the next value of the provider's source.
3. r[std-random.fill] `fill(count)` returns `count` values of that source, as bytes.
4. r[std-random.plain] Both methods are plain calls, not bang calls.
5. r[std-random.mut-ref.reference-values] Both take `&mut self`, so `Random` is a mutable requirement trait, `$.use(Random)` is a `&mut dyn Random` by [`req.ref.use.reference-values`](../lang/11-requirements-and-suspension.md#r-req.ref.use.reference-values), and a seeded provider may advance its own state.
6. r[std-random.fill-free] `std.random` declares `pub fn fill(count: usize) -> List[u8] $ Random`. It returns `fill(count)` of the `Random` provider that covers the call.

```text complete std/random/random-source/random-trait.hd
use std.random.Random

fn roll() -> u64 $ Random:
    $.use(Random).next_u64() % 6 + 1
```

> **Why.** A random draw returns a value from the host, as a clock read
> does, so it needs no driver. A test installs a seeded provider, and
> replay records each draw at the boundary.

> **Note.** `Random.fill` and the free `fill` are the calls for a secret,
> such as a session token (`hex_encode(fill(16))`), because the default
> host provider draws from the system source. An [`Rng`](#rng) repeats for one seed, so it is never a
> source of secrets.

> **Note.** A property test's random draws also come from a `Random`
> provider, one that `std.testing` seeds from the test runner
> ([`std-testing.runner.random`](testing.md#r-std-testing.runner.random)).

## Seeded Random

`SeededRandom` is the deterministic `Random` provider. A test supplies it
with `$.with`, and each seed gives one fixed sequence of draws:

```text complete std/random/seeded-random/seeded-random.hd
use std.random.{Random, SeededRandom}
fn roll() -> u64 $ Random:
    $.use(Random).next_u64() % 6 + 1

tests:
    use std.testing.assert_equal

    it("one seed, one sequence"):
        first := SeededRandom::new(7)
        again := SeededRandom::new(7)
        let rolled: u64 = 0
        $.with(Random=first):
            rolled = roll()
        $.with(Random=again):
            assert_equal(roll(), rolled, reason="the same seed rolls the same")
```

1. r[std-random.seeded.decl-ref] `std.random` declares the struct `SeededRandom`, which implements `Random`, with private fields. Code imports it, as in `use std.random.SeededRandom`. Its methods take `&mut self`, as the trait's do, so a `SeededRandom` serves as a provider through a reference to it.
2. r[std-random.seeded.new-ref] `SeededRandom::new(seed: u64) -> *mut SeededRandom` returns a provider that `seed` starts, a new object. A provider installed from that reference, and every copy of it, draw from the one state, so a draw through the provider advances the generator the caller holds.
3. r[std-random.seeded.same-seed] Two providers that one seed starts return the same values for the same sequence of `next_u64` and `fill` calls.
4. r[std-random.seeded.no-host] A `SeededRandom` draws from its own state only. It reads nothing from the host.

> **Note.** These rules fix no generator, so a seed's values may differ
> between implementations. A test compares draws with each other, not
> with written numbers. An `Rng` fixes its generator, as
> [Rng Generator](#rng-generator) states.

See also: [Mutable Providers](../lang/11-requirements-and-suspension.md#mutable-providers).

## Rng

`Rng` is a generator value with the draws that scripts need. A seed starts
it, or `rng` seeds it from the `Random` provider:

```text complete std/random/rng/rng-from-random.hd
use std.random.{Random, Rng, rng}

fn roll() -> i64 $ Random:
    dice := rng()
    dice.int(1..=6)

fn deal(seed: u64) -> List[string]:
    deck := Rng::new(seed)
    let mut cards: List[string] = ["A", "K", "Q", "J"]
    deck.shuffle(&mut cards)
    cards
```

| Rule | Method | Returns |
| --- | --- | --- |
| r[std-random.rng.next-ref] `next_u64` | `pub fn next_u64(&mut self) -> u64` | the next 64-bit draw |
| r[std-random.rng.int.generic-ref] `int` | `pub fn int[N < Integer](&mut self, range: Range[N]) -> N` | an integer of `range`, each with equal probability |
| r[std-random.rng.float-ref] `float` | `pub fn float(&mut self) -> f64` | an `f64` from 0.0 up to, not including, 1.0 |
| r[std-random.rng.bool-ref] `bool` | `pub fn bool(&mut self) -> bool` | `true` or `false`, each with equal probability |
| r[std-random.rng.choose-ref] `choose` | `pub fn choose[T](&mut self, items: List[T]) -> T?` | one item, each position with equal probability |
| r[std-random.rng.shuffle-ref] `shuffle` | `pub fn shuffle[T](&mut self, items: &mut List[T]) -> void` | nothing: it reorders `items`, each order with equal probability |
| r[std-random.rng.sample-ref] `sample` | `pub fn sample[T](&mut self, items: List[T], count: usize) -> List[T]` | `count` items from distinct positions, in random order |

1. r[std-random.rng.decl-struct] `std.random` declares the struct `Rng`, with private fields, and the methods above. Code imports it, as in `use std.random.Rng`.
2. r[std-random.rng.new-ref] `Rng::new(seed: u64) -> *mut Rng` returns a generator that `seed` starts, a new object, as `SeededRandom::new` returns a provider. Every copy of the reference, and every callee given it, draws from that one generator.
3. r[std-random.rng.from-random-ref] `std.random` declares `pub fn rng() -> *mut Rng $ Random`. It draws one `next_u64` from the `Random` provider that covers the call, and returns `Rng::new` of that draw.
4. r[std-random.rng.plain] Every `Rng` method is a plain call with the empty requirement row. An `Rng` reads nothing from the host.
5. r[std-random.rng.ref-receivers] Every method takes `&mut self`, since each draw advances the generator.

> **Why.** A script that draws many values pays for one host draw, and a
> seeded `Rng` needs no provider at all. Go's `math/rand/v2` pairs a
> seeded generator value with a host-seeded default the same way.

### Rng Generator

An `Rng`'s generator is fixed, so a seed gives the same draws in every
implementation:

| Call | Draws |
| --- | --- |
| `Rng::new(42)`, `next_u64` three times | `12186209167316039401`, `2060537544740691614`, `1459241681827062570` |
| `Rng::new(0)`, `next_u64` twice | `16359567918072254692`, `230122937566968419` |
| `Rng::new(7)`, `int(1..=6)` ten times | `6`, `5`, `2`, `5`, `5`, `5`, `4`, `4`, `1`, `6` |
| `Rng::new(7)`, `float` | `0.23382771772151634` |

1. r[std-random.rng.generator] An `Rng`'s state is four 32-bit words, and each 32-bit draw is one step of xoshiro128** 1.0, as the reference code below gives.
2. r[std-random.rng.seeding] `Rng::new` folds the seed to the 32-bit `z = (seed ^ (seed >> 32)) mod 2^32`. Then for each state word in order, `z` advances by `0x9E3779B9` modulo 2^32, and the word is `mix32(z)`.
3. r[std-random.rng.mix] `mix32` is the 32-bit finalizer of MurmurHash3, as the reference code gives.
4. r[std-random.rng.next-u64] `next_u64` takes two 32-bit draws. The first is the high half of the result, and the second the low half.

```c
uint32_t mix32(uint32_t z) {
    z = (z ^ (z >> 16)) * 0x85EBCA6B;
    z = (z ^ (z >> 13)) * 0xC2B2AE35;
    return z ^ (z >> 16);
}

uint32_t rotl(uint32_t x, int k) { return (x << k) | (x >> (32 - k)); }

uint32_t next32(uint32_t s[4]) {
    uint32_t result = rotl(s[1] * 5, 7) * 9;
    uint32_t t = s[1] << 9;
    s[2] ^= s[0]; s[3] ^= s[1]; s[1] ^= s[2]; s[0] ^= s[3];
    s[2] ^= t;
    s[3] = rotl(s[3], 11);
    return result;
}
```

> **Why.** A seeded `Rng` serves output that must repeat, such as a level
> that a seed names or a fixture's sample. Its draws therefore cannot
> depend on the implementation. xoshiro128** needs only 32-bit steps, so
> no implementation needs a wide multiplication.

> **Note.** `lib/std`'s `SeededRandom` uses the same generator, but
> [Seeded Random](#seeded-random) does not require it.

### Integer Ranges

`int` takes either form of `Range`, so `0..10` draws from 0 through 9 and
`1..=6` from 1 through 6. It is generic over the integer type, so `int(0..items.len())` is a `usize` and `int(0..=255)` can be a `u8`:

1. r[std-random.rng.int.count] The count `n` of `range` is `end - start` for a `..` range and `end - start + 1` for a `..=` range, computed exactly.
2. r[std-random.rng.int.empty] A range with no integer, where `n` is 0 or less, panics. Panic: `explicit-panic`.
3. r[std-random.rng.int.offset] `int` returns `start + below(n)`.
4. r[std-random.rng.int.u64] `int` draws and counts in `u64`, converting bounds and the result with `Integer.to_u64` and `Integer.from_u64`. It never overflows `N`, and a negative bound is converted through its magnitude. For an `i64` range, a seed draws the same values as the `i64`-only `int` did.
5. r[std-random.rng.below] `below(n)` draws `next_u64` values until one, `x`, is at least `2^64 mod n`. It returns `x mod n`.
6. r[std-random.rng.below.full] When `n` is 2^64, the whole `i64` or `u64` range, `below(n)` is one `next_u64` draw.

```text complete std/random/rng/rng-int-range.hd
use std.random.Rng

fn two_rolls(seed: u64) -> List[i64]:
    dice := Rng::new(seed)
    [dice.int(0..10), dice.int(1..=6)]
    # two_rolls(7) is [7, 5]
```

> **Why.** Rejection keeps the result unbiased. The accepted draws, from
> `2^64 mod n` up, number a multiple of `n`, so each remainder has the
> same share. Fewer than two draws are needed on average, as in OpenBSD's
> `arc4random_uniform`.

> **Note.** `below` is not a public method. The rules name it so that the
> list methods can use it.

### Floats And Booleans

1. r[std-random.rng.float.bits] `float` is the top 53 bits of one `next_u64` draw, times 2^-53. So it is a multiple of 2^-53, and below 1.0.
2. r[std-random.rng.bool.bit] `bool` is `true` exactly when the top bit of one `next_u64` draw is set.

```text complete std/random/rng/rng-seeded-sequence.hd
use std.random.Rng

fn coin_and_fraction(seed: u64) -> (f64, bool):
    gen := Rng::new(seed)
    (gen.float(), gen.bool())
    # coin_and_fraction(7) is (0.23382771772151634, false)
```

### Lists

1. r[std-random.rng.choose.index] For a list that is not empty, `choose` returns `.Some(items[below(len)])`.
2. r[std-random.rng.choose.empty] For an empty list, `choose` returns `.None` and draws nothing.
3. r[std-random.rng.shuffle.order] `shuffle` is the Fisher–Yates shuffle from the back. For each `i` from `len - 1` down to 1, it swaps the items at `i` and at `below(i + 1)`.
4. r[std-random.rng.shuffle.permutation] So `shuffle` keeps every item and changes only their order.
5. r[std-random.rng.shuffle.short] A list of fewer than two items is unchanged, and `shuffle` draws nothing.
6. r[std-random.rng.sample.order] `sample` shuffles a copy of `items` from the front, for `count` steps. Step `i`, from 0, swaps the copy's items at `i` and at `i + below(len - i)`.
7. r[std-random.rng.sample.result] `sample` returns the copy's first `count` items.
8. r[std-random.rng.sample.input] `items` itself is unchanged.
9. r[std-random.rng.sample.count] A `count` above the list's length panics. Panic: `explicit-panic`.

| Call on `Rng::new(7)` | Result |
| --- | --- |
| `shuffle` of `[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]` | `[10, 3, 7, 4, 6, 5, 1, 9, 2, 8]` |
| `sample([1, 2, 3, 4, 5, 6, 7, 8, 9, 10], 3)` | `[8, 3, 4]` |
| `choose(["a", "b", "c"])` | `.Some("c")` |

```text complete std/random/rng/rng-shuffle-choose-sample.hd
use std.random.Rng

fn pick_three(seed: u64) -> List[i64]:
    gen := Rng::new(seed)
    gen.sample([1, 2, 3, 4, 5, 6, 7, 8, 9, 10], 3)
    # pick_three(7) is [8, 3, 4]

fn one_letter(seed: u64) -> string?:
    gen := Rng::new(seed)
    gen.choose(["a", "b", "c"])
    # one_letter(7) is .Some("c")
```

> **Why.** A count past the length is a bug in the caller, so it panics,
> as `chunks(0)` does. Python's `random.sample` rejects it too.

See also: [Range Expressions](../lang/05-expressions.md#range-expressions).
