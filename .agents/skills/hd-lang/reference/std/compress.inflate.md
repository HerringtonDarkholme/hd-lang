# Module `std.compress.inflate`

The DEFLATE decoder (RFC 1951) behind `std.compress`.

## Structs

- [`Inflater`](#Inflater): The DEFLATE decoder: unread input, the bit buffer, the window, and the current block's tables.

## Enums

- [`Stop`](#Stop): Why `Inflater.run` returned: the input ran out, the limit was reached, or the stream ended.

<a id="Stop"></a>
## `Stop`

```hd
pub enum Stop:
    Input
    Limit
    End
```

Why `Inflater.run` returned: the input ran out, the limit was reached, or the stream ended.

<a id="Inflater"></a>
## `Inflater`

```hd
pub struct Inflater:
    # private fields omitted
```

The DEFLATE decoder: unread input, the bit buffer, the window, and the current block's tables.

<a id="Inflater.new"></a>
### `Inflater.new`

```hd
pub fn new() -> Inflater
```

A decoder that has seen no input.

<a id="Inflater.done"></a>
### `Inflater.done`

```hd
pub fn done(&self) -> bool
```

Whether the final block has ended.

<a id="Inflater.pending"></a>
### `Inflater.pending`

```hd
pub fn pending(&self) -> usize
```

The number of decoded bytes not yet taken.

<a id="Inflater.drained"></a>
### `Inflater.drained`

```hd
pub fn drained(&self) -> bool
```

Whether every input byte is read and every decoded byte taken.

<a id="Inflater.unread"></a>
### `Inflater.unread`

```hd
pub fn unread(&self) -> usize
```

The number of input bytes the decoder has not read.

<a id="Inflater.unused"></a>
### `Inflater.unused`

```hd
pub fn unused(&self) -> List[u8]
```

The input bytes the decoder has not read, after the end of the stream.

<a id="Inflater.offset"></a>
### `Inflater.offset`

```hd
pub fn offset(&self) -> u64
```

The offset in the whole input of the next unread byte.

<a id="Inflater.feed"></a>
### `Inflater.feed`

```hd
pub fn feed(&mut self, bytes: &List[u8]) -> void
```

Adds `bytes` after the unread input.

<a id="Inflater.take"></a>
### `Inflater.take`

```hd
pub fn take(&mut self, out: &mut List[u8], max: usize) -> void
```

Moves up to `max` decoded bytes to the end of `out`.

<a id="Inflater.run"></a>
### `Inflater.run`

```hd
pub fn run(&mut self, want: usize) -> Result[Stop, u64]
```

Decodes until `want` bytes are pending, the window is full, the input runs out, or the stream ends.
An error is the input offset of the corrupt data.

