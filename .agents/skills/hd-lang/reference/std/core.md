# Module `std.core`

The core declarations that the primitives, `List`, `Map`, `Option` and `Result` name.

## `Copy`

```hd
pub trait Copy
```

Marks a type whose values copy. The compiler answers it from the type's structure: every type is `Copy` but a `&mut T`, a type declared `impl !Copy`, a type parameter without a `Copy` bound, and a type that holds one by value. A type parameter is `Copy` only when a bound says so. No code implements it.

## `Clone`

```hd
pub trait Clone:
    fn clone(&self) -> Self
```

A type whose values `clone` duplicates. Every `Copy` type is `Clone`: one with no implementation of its own clones by copying. An automatic clone of a non-Copy value clones each member in declaration order.

### `Clone.clone`

```hd
fn clone(&self) -> Self
```

Returns a value equal to this one that owns its own parts.

## `Eq`

```hd
pub trait Eq:
    fn eq(&self, other: &Self) -> bool
```

The one equality trait: `==` and `!=` invoke its `eq`, which must be reflexive.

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

### `Hasher.write_u8`

```hd
fn write_u8(&mut self, value: u8) -> void
```

Writes the byte `value`.

### `Hasher.write_u16`

```hd
fn write_u16(&mut self, value: u16) -> void
```

Writes the 2 little-endian bytes of `value`.

### `Hasher.write_u32`

```hd
fn write_u32(&mut self, value: u32) -> void
```

Writes the 4 little-endian bytes of `value`.

### `Hasher.write_u64`

```hd
fn write_u64(&mut self, value: u64) -> void
```

Writes the 8 little-endian bytes of `value`.

### `Hasher.write_usize`

```hd
fn write_usize(&mut self, value: usize) -> void
```

Writes the 4 little-endian bytes of `value`.

### `Hasher.write_i8`

```hd
fn write_i8(&mut self, value: i8) -> void
```

Writes the two's-complement bytes of `value` at its width.

### `Hasher.write_i16`

```hd
fn write_i16(&mut self, value: i16) -> void
```

Writes the two's-complement bytes of `value` at its width.

### `Hasher.write_i32`

```hd
fn write_i32(&mut self, value: i32) -> void
```

Writes the two's-complement bytes of `value` at its width.

### `Hasher.write_i64`

```hd
fn write_i64(&mut self, value: i64) -> void
```

Writes the two's-complement bytes of `value` at its width.

### `Hasher.write_str`

```hd
fn write_str(&mut self, text: string) -> void
```

Writes the UTF-8 bytes of `text`, with no length, as `write` would.

## `Hash`

```hd
pub trait Hash:
    fn hash[H < Hasher](&self, state: &mut H) -> void
```

A type whose values write their hash bytes to a `Hasher`; a map key needs it with `Eq`.

## `bytes_len`

```hd
pub fn bytes_len(text: string) -> usize
```

The number of bytes in `text`.

## `bytes_mismatch`

```hd
pub fn bytes_mismatch(left: string, right: string) -> usize
```

The offset of the first differing byte, or the shorter length when one string is a prefix of the other.

## `char_scalar`

```hd
pub fn char_scalar(value: char) -> u32
```

The scalar value of `value`: a `char` is its scalar value at run time.

## `string_to_bytes`

```hd
pub fn string_to_bytes(text: string) -> List[u8]
```
