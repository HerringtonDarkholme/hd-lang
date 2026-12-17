# Module `std.crypto.block_internal`

The block-hash framing that `std.crypto`'s digests share.

## Structs

- [`BlockHash`](#BlockHash): A hash computation over state `S` that takes its input in pieces.

## Traits

- [`BlockState`](#BlockState): A digest's chaining value and compression function.

<a id="BlockState"></a>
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

<a id="BlockState.initial"></a>
### `BlockState.initial`

```hd
fn initial() -> Self
```

The chaining value before any block.

<a id="BlockState.block_size"></a>
### `BlockState.block_size`

```hd
fn block_size() -> usize
```

The block size in bytes, 64 or 128; the length field fills the padded message's last eighth.

<a id="BlockState.little_endian"></a>
### `BlockState.little_endian`

```hd
fn little_endian() -> bool
```

Whether the length field is little-endian (MD5) rather than big-endian.

<a id="BlockState.compress"></a>
### `BlockState.compress`

```hd
fn compress(self, bytes: &List[u8], at: usize) -> Self
```

The state after the block of `bytes` from `at`.

<a id="BlockState.digest"></a>
### `BlockState.digest`

```hd
fn digest(self) -> List[u8]
```

The digest bytes of a final state.

<a id="BlockHash"></a>
## `BlockHash`

```hd
pub struct BlockHash[S < BlockState]:
    # private fields omitted
```

A hash computation over state `S` that takes its input in pieces.

<a id="BlockHash.new"></a>
### `BlockHash.new`

```hd
pub fn new() -> BlockHash[S]
```

A computation that has seen no bytes.

<a id="BlockHash.hmac"></a>
### `BlockHash.hmac`

```hd
pub fn hmac(key: List[u8]) -> BlockHash[S]
```

A computation whose `finish` gives the HMAC of the message under `key` (RFC 2104).

<a id="BlockHash.absorb"></a>
### `BlockHash.absorb`

```hd
pub fn absorb(&mut self, bytes: &List[u8]) -> void
```

Adds `bytes` to the message. Whole blocks compress straight from `bytes`; only a partial block is copied, so a call costs its blocks and less than a block of copied bytes.

<a id="BlockHash.finish"></a>
### `BlockHash.finish`

```hd
pub fn finish(&self) -> Digest
```

The digest of every byte added so far, or the HMAC under the key of `hmac`. The computation is unchanged, so it can take more bytes.

