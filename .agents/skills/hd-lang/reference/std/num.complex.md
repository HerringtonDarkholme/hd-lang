# Module `std.num.complex`

Complex numbers with `f32` or `f64` components.

A [`Complex`] has a `real` and an `imag` part. Add, subtract, multiply, divide
and negate it with the usual operators, mixed with plain floats. The suffix
[`i`] writes an imaginary literal, so `3.0 + 2i` is a complex number. Use it
for signal processing, rotations and anything in the complex plane.

Most programs need the arithmetic, [`Complex.abs`] and [`Complex.from_polar`].

## Examples

```hd
use std.num.complex.{Complex, i}

z := Complex { real: 3.0, imag: 4.0 }
assert_equal(z.abs(), 5.0)
assert_equal((3.0 + 2i).imag, 2.0)
```

<a id="Complex"></a>
## `Complex`

```hd
pub struct Complex[T < Float]:
    pub real: T
    pub imag: T
```

A complex number: `real + imag * i`.

### Examples

```hd
use std.num.complex.Complex

z := Complex { real: 1.0, imag: 2.0 }
w := Complex { real: 0.0, imag: 1.0 }
product := z * w
assert_equal(product.real, -2.0)
assert_equal(product.imag, 1.0)
```

<a id="Complex.real"></a>
### `Complex.real`

```hd
pub real: T
```

The real component.

<a id="Complex.imag"></a>
### `Complex.imag`

```hd
pub imag: T
```

The imaginary component.

`impl[T < Float] Complex[T]`

<h3 id="Complex.conj"><code>pub fn conj(self) -&gt; Complex[T]</code></h3>

Returns the complex conjugate: the imaginary part negated.

#### Examples

```hd
use std.num.complex.Complex

assert_equal(Complex { real: 1.0, imag: 2.0 }.conj().imag, -2.0)
```

<h3 id="Complex.abs"><code>pub fn abs(self) -&gt; T</code></h3>

Returns the magnitude, computed so the squares do not overflow.

#### Examples

```hd
use std.num.complex.Complex

assert_equal(Complex { real: 3.0, imag: 4.0 }.abs(), 5.0)
```

<h3 id="Complex.arg"><code>pub fn arg(self) -&gt; T</code></h3>

Returns the angle in radians, from the positive real axis:
`atan2(imag, real)`.

#### Examples

```hd
use std.num.complex.Complex

assert_equal(Complex { real: 1.0, imag: 0.0 }.arg(), 0.0)
```

<h3 id="Complex.norm_sqr"><code>pub fn norm_sqr(self) -&gt; T</code></h3>

Returns the sum of the squares of the two parts; cheaper than [`Complex.abs`] when
only comparing sizes.

#### Examples

```hd
use std.num.complex.Complex

assert_equal(Complex { real: 3.0, imag: 4.0 }.norm_sqr(), 25.0)
```

<h3 id="Complex.from_polar"><code>pub fn from_polar(radius: T, angle: T) -&gt; Complex[T]</code></h3>

Returns the complex number with magnitude `radius` and angle `angle` in
radians.

#### Examples

```hd
use std.num.complex.Complex

p := Complex::from_polar(2.0, 0.0)
assert_equal(p.real, 2.0)
assert_equal(p.imag, 0.0)
```

<a id="i"></a>
## `i`

```hd
pub fn i[N < Num](value: N) -> Complex[f64]
```

The imaginary literal suffix: `2i` is a `Complex[f64]` with real part zero.

Import it with `use std.num.complex.i`.

### Examples

```hd
use std.num.complex.i

assert_equal((3.0 + 2i).real, 3.0)
assert_equal((3.0 + 2i).imag, 2.0)
```

Reference: [std.num.complex](https://herringtondarkholme.github.io/hd-lang/std/num/complex.html)
