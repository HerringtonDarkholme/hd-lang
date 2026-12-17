# Module `std.num.complex`

## Structs

- [`Complex`](#Complex): A complex number with real and imaginary components.

## Functions

- [`i`](#i): The imaginary literal suffix: 2i is a Complex[f64] with real part zero.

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

<a id="Complex.conj"></a>
### `Complex.conj`

```hd
pub fn conj(self) -> Complex[T]
```

The complex conjugate, with the imaginary component negated.

<a id="Complex.abs"></a>
### `Complex.abs`

```hd
pub fn abs(self) -> T
```

The magnitude, without overflowing intermediate squares.

<a id="Complex.arg"></a>
### `Complex.arg`

```hd
pub fn arg(self) -> T
```

The principal angle in radians, as atan2(imag, real).

<a id="Complex.norm_sqr"></a>
### `Complex.norm_sqr`

```hd
pub fn norm_sqr(self) -> T
```

The sum of the squares of the two components.

<a id="Complex.from_polar"></a>
### `Complex.from_polar`

```hd
pub fn from_polar(radius: T, angle: T) -> Complex[T]
```

A complex number with the given magnitude and angle in radians.

<a id="i"></a>
## `i`

```hd
pub fn i[N < Num](value: N) -> Complex[f64]
```

The imaginary literal suffix: 2i is a Complex[f64] with real part zero.

