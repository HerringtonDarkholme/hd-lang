# Module `std.crypto.rand`

Secure random bytes for keys, nonces and salts.

`fill(n)` returns `n` bytes from the system's secure source. Use it, not
`std.random.Rng`, for anything an attacker must not guess.

## Examples

```hd
use std.crypto.rand.fill
use std.random.{Random, SeededRandom}

$.with(Random=SeededRandom::new(1)):
    key := fill(32)
    assert_equal(key.len(), 32)
```

## Functions

- [`fill`](https://herringtondarkholme.github.io/hd-lang/std/random/fn.fill.html): Returns `count` random bytes from the system source.

Reference: [std.crypto.rand](https://herringtondarkholme.github.io/hd-lang/std/crypto/rand.html)
