# Module `std.crypto.block_internal`

The block-hash framing that `std.crypto`'s digests share.

## `BlockHash`

```hd
pub struct BlockHash[S < BlockState]:
    # private fields omitted
```

A hash computation over state `S` that takes its input in pieces.

`impl[S < Copy & BlockState] BlockHash[S]`

### `BlockHash.new`

```hd
pub fn new() -> BlockHash[S]
```

A computation that has seen no bytes.

### `BlockHash.hmac`

```hd
pub fn hmac(key: List[u8]) -> BlockHash[S]
```

A computation whose `finish` gives the HMAC of the message under `key` (RFC 2104).

### `BlockHash.absorb`

```hd
pub fn absorb(&mut self, bytes: &List[u8]) -> void
```

Adds `bytes` to the message. Whole blocks compress straight from `bytes`; only a partial block is copied, so a call costs its blocks and less than a block of copied bytes.

### `BlockHash.finish`

```hd
pub fn finish(&self) -> Digest
```

The digest of every byte added so far, or the HMAC under the key of `hmac`. The computation is unchanged, so it can take more bytes.

## `BlockState`

```hd
pub trait BlockState:
    fn initial() -> Self
    fn block_size() -> usize
    fn little_endian() -> bool
    fn compress(self, bytes: &List[u8], at: usize) -> Self
    fn digest(self) -> List[u8]
```

A digest's chaining value and compression function.

### `BlockState.initial`

```hd
fn initial() -> Self
```

The chaining value before any block.

### `BlockState.block_size`

```hd
fn block_size() -> usize
```

The block size in bytes, 64 or 128; the length field fills the padded message's last eighth.

### `BlockState.little_endian`

```hd
fn little_endian() -> bool
```

Whether the length field is little-endian (MD5) rather than big-endian.

### `BlockState.compress`

```hd
fn compress(self, bytes: &List[u8], at: usize) -> Self
```

The state after the block of `bytes` from `at`.

### `BlockState.digest`

```hd
fn digest(self) -> List[u8]
```

The digest bytes of a final state.
