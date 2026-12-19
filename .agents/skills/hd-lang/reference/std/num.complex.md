# Module `std.num.complex`

<a id="Complex"></a>
## `Complex`

```hd
pub struct Complex[T < Float]:
    pub real: T
    pub imag: T
```

A complex number with real and imaginary components.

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

`impl Complex`

<h3 id="Complex.conj"><code>pub fn conj(self) -&gt; Complex[T]</code></h3>

The complex conjugate, with the imaginary component negated.

<h3 id="Complex.abs"><code>pub fn abs(self) -&gt; T</code></h3>

The magnitude, without overflowing intermediate squares.

<h3 id="Complex.arg"><code>pub fn arg(self) -&gt; T</code></h3>

The principal angle in radians, as atan2(imag, real).

<h3 id="Complex.norm_sqr"><code>pub fn norm_sqr(self) -&gt; T</code></h3>

The sum of the squares of the two components.

<h3 id="Complex.from_polar"><code>pub fn from_polar(radius: T, angle: T) -&gt; Complex[T]</code></h3>

A complex number with the given magnitude and angle in radians.

<a id="i"></a>
## `i`

```hd
pub fn i[N < Num](value: N) -> Complex[f64]
```

The imaginary literal suffix: 2i is a Complex[f64] with real part zero.

Reference: [std.num.complex](https://herringtondarkholme.github.io/hd-lang/std/num/complex.html)
