# Module `std.compress.inflate`

The DEFLATE decoder (RFC 1951) behind `std.compress`.

## `Inflater`

```hd
pub struct Inflater:
    # private fields omitted
```

The DEFLATE decoder: unread input, the bit buffer, the window, and the current block's tables.

### `Inflater.new`

```hd
pub fn new() -> Inflater
```

A decoder that has seen no input.

### `Inflater.done`

```hd
pub fn done(&self) -> bool
```

Whether the final block has ended.

### `Inflater.pending`

```hd
pub fn pending(&self) -> usize
```

The number of decoded bytes not yet taken.

### `Inflater.drained`

```hd
pub fn drained(&self) -> bool
```

Whether every input byte is read and every decoded byte taken.

### `Inflater.unread`

```hd
pub fn unread(&self) -> usize
```

The number of input bytes the decoder has not read.

### `Inflater.unused`

```hd
pub fn unused(&self) -> List[u8]
```

The input bytes the decoder has not read, after the end of the stream.

### `Inflater.offset`

```hd
pub fn offset(&self) -> u64
```

The offset in the whole input of the next unread byte.

### `Inflater.feed`

```hd
pub fn feed(&mut self, bytes: &List[u8]) -> void
```

Adds `bytes` after the unread input.

### `Inflater.take`

```hd
pub fn take(&mut self, out: &mut List[u8], max: usize) -> void
```

Moves up to `max` decoded bytes to the end of `out`.

### `Inflater.run`

```hd
pub fn run(&mut self, want: usize) -> Result[Stop, u64]
```

Decodes until `want` bytes are pending, the window is full, the input runs out, or the stream ends.
An error is the input offset of the corrupt data.

## `Stop`

```hd
pub enum Stop:
    Input
    Limit
    End
```

Why `Inflater.run` returned: the input ran out, the limit was reached, or the stream ended.
