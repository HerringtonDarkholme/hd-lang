# bigint

Whole numbers of any size for [hd](https://herringtondarkholme.github.io/hd-lang/).

```hd
use dep.bigint.{BigInt, n}

fn factorial(k: u32) -> BigInt: (1..=k).into_iter().map(fn(factor): BigInt::from(factor)).product()

pub fn main() -> void $ Console:
    println("${2n.pow(128) - 1}")
    println("${factorial(30)}")
```

A `BigInt` is a value like any number: it copies, compares, hashes, parses and prints, and the operators
take another `BigInt` or an `i64` on the right. `hd doc` in this folder describes the rest: `pow`,
`pow_mod`, `gcd`, `isqrt`, division that rounds down, bit operations, and text in any base up to 36.

A number that fits `i64` holds no memory. Longer ones are 64-bit digits, multiplied by Karatsuba's
method, divided by Burnikel and Ziegler's, and turned to and from text by splitting at powers of the base.
So a product, a quotient and text of very long numbers all take less than quadratic time.
