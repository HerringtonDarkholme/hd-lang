# Module `std.core`

The core declarations that the primitives, `List`, `Map`, `Option` and `Result` name.

## Traits

- [`Copy`](#Copy): Marks a type whose values copy.
- [`Clone`](#Clone): A type whose values `clone` duplicates.
- [`Eq`](#Eq): The one equality trait: `==` and `!=` invoke its `eq`, which must be reflexive.
- [`Hasher`](#Hasher): A sink that hashes the bytes written to it; its methods change it through `&mut self`.
- [`Hash`](#Hash): A type whose values write their hash bytes to a `Hasher`; a map key needs it with `Eq`.

## Functions

- [`bytes_len`](#bytes_len): The number of bytes in `text`.
- [`bytes_mismatch`](#bytes_mismatch): The offset of the first differing byte, or the shorter length when one string is a prefix of the other.
- [`char_scalar`](#char_scalar): The scalar value of `value`: a `char` is its scalar value at run time.
- [`string_to_bytes`](#string_to_bytes)

<a id="Copy"></a>
## `Copy`

```hd
pub trait Copy
```

Marks a type whose values copy. The compiler answers it from the type's structure: every type is `Copy` but a `&mut T`, a type declared `impl !Copy`, a type parameter without a `Copy` bound, and a type that holds one by value. A type parameter is `Copy` only when a bound says so. No code implements it.
See [ref.copy.marker](../../../spec/lang/13-values-and-references.md#r-ref.copy.marker).

<a id="Clone"></a>
## `Clone`

```hd
pub trait Clone:
    fn clone(&self) -> Self
```

A type whose values `clone` duplicates. Every `Copy` type is `Clone`: one with no implementation of its own clones by copying. An automatic clone of a non-Copy value clones each member in declaration order.
See [ref.clone.trait](../../../spec/lang/13-values-and-references.md#r-ref.clone.trait).

<a id="Clone.clone"></a>
### `Clone.clone`

```hd
fn clone(&self) -> Self
```

Returns a value equal to this one that owns its own parts.
See [ref.clone.trait](../../../spec/lang/13-values-and-references.md#r-ref.clone.trait).

<a id="Eq"></a>
## `Eq`

```hd
pub trait Eq:
    fn eq(&self, other: &Self) -> bool
```

The one equality trait: `==` and `!=` invoke its `eq`, which must be reflexive.
See [trait.cmp.equality](../../../spec/lang/09-traits.md#r-trait.cmp.equality).

<a id="Hasher"></a>
## `Hasher`

```hd
pub trait Hasher:
    fn write(&mut self, bytes: &List[u8]) -> void
    fn write_u8(&mut self, value: u8) -> void
    fn write_u16(&mut self, value: u16) -> void
    fn write_u32(&mut self, value: u32) -> void
    fn write_u64(&mut self, value: u64) -> void
    fn write_usize(&mut self, value: usize) -> void
    fn write_i8(&mut self, value: i8) -> void
    fn write_i16(&mut self, value: i16) -> void
    fn write_i32(&mut self, value: i32) -> void
    fn write_i64(&mut self, value: i64) -> void
    fn write_str(&mut self, text: string) -> void
```

A sink that hashes the bytes written to it; its methods change it through `&mut self`.
See [trait.hash.generic-hasher](../../../spec/lang/09-traits.md#r-trait.hash.generic-hasher).

<a id="Hasher.write_u8"></a>
### `Hasher.write_u8`

```hd
fn write_u8(&mut self, value: u8) -> void
```

Writes the byte `value`.
See [trait.hash.typed-methods](../../../spec/lang/09-traits.md#r-trait.hash.typed-methods).

<a id="Hasher.write_u16"></a>
### `Hasher.write_u16`

```hd
fn write_u16(&mut self, value: u16) -> void
```

Writes the 2 little-endian bytes of `value`.
See [trait.hash.typed-methods](../../../spec/lang/09-traits.md#r-trait.hash.typed-methods).

<a id="Hasher.write_u32"></a>
### `Hasher.write_u32`

```hd
fn write_u32(&mut self, value: u32) -> void
```

Writes the 4 little-endian bytes of `value`.
See [trait.hash.typed-methods](../../../spec/lang/09-traits.md#r-trait.hash.typed-methods).

<a id="Hasher.write_u64"></a>
### `Hasher.write_u64`

```hd
fn write_u64(&mut self, value: u64) -> void
```

Writes the 8 little-endian bytes of `value`.
See [trait.hash.typed-methods](../../../spec/lang/09-traits.md#r-trait.hash.typed-methods).

<a id="Hasher.write_usize"></a>
### `Hasher.write_usize`

```hd
fn write_usize(&mut self, value: usize) -> void
```

Writes the 4 little-endian bytes of `value`.
See [trait.hash.typed-methods](../../../spec/lang/09-traits.md#r-trait.hash.typed-methods).

<a id="Hasher.write_i8"></a>
### `Hasher.write_i8`

```hd
fn write_i8(&mut self, value: i8) -> void
```

Writes the two's-complement bytes of `value` at its width.
See [trait.hash.typed-methods](../../../spec/lang/09-traits.md#r-trait.hash.typed-methods).

<a id="Hasher.write_i16"></a>
### `Hasher.write_i16`

```hd
fn write_i16(&mut self, value: i16) -> void
```

Writes the two's-complement bytes of `value` at its width.
See [trait.hash.typed-methods](../../../spec/lang/09-traits.md#r-trait.hash.typed-methods).

<a id="Hasher.write_i32"></a>
### `Hasher.write_i32`

```hd
fn write_i32(&mut self, value: i32) -> void
```

Writes the two's-complement bytes of `value` at its width.
See [trait.hash.typed-methods](../../../spec/lang/09-traits.md#r-trait.hash.typed-methods).

<a id="Hasher.write_i64"></a>
### `Hasher.write_i64`

```hd
fn write_i64(&mut self, value: i64) -> void
```

Writes the two's-complement bytes of `value` at its width.
See [trait.hash.typed-methods](../../../spec/lang/09-traits.md#r-trait.hash.typed-methods).

<a id="Hasher.write_str"></a>
### `Hasher.write_str`

```hd
fn write_str(&mut self, text: string) -> void
```

Writes the UTF-8 bytes of `text`, with no length, as `write` would.
See [trait.hash.typed-methods](../../../spec/lang/09-traits.md#r-trait.hash.typed-methods).

<a id="Hash"></a>
## `Hash`

```hd
pub trait Hash:
    fn hash[H < Hasher](&self, state: &mut H) -> void
```

A type whose values write their hash bytes to a `Hasher`; a map key needs it with `Eq`.
See [trait.hash.module](../../../spec/lang/09-traits.md#r-trait.hash.module).

<a id="bytes_len"></a>
## `bytes_len`

```hd
pub fn bytes_len(text: string) -> usize
```

The number of bytes in `text`.

<a id="bytes_mismatch"></a>
## `bytes_mismatch`

```hd
pub fn bytes_mismatch(left: string, right: string) -> usize
```

The offset of the first differing byte, or the shorter length when one string is a prefix of the other.

<a id="char_scalar"></a>
## `char_scalar`

```hd
pub fn char_scalar(value: char) -> u32
```

The scalar value of `value`: a `char` is its scalar value at run time.

<a id="string_to_bytes"></a>
## `string_to_bytes`

```hd
pub fn string_to_bytes(text: string) -> List[u8]
```

