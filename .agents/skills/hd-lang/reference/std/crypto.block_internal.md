# Module `std.crypto.block_internal`

The block-hash framing that `std.crypto`'s digests share.

<a id="BlockHash"></a>
## `BlockHash`

```hd
pub struct BlockHash[S < BlockState]:
    # private fields omitted
```

A hash computation over state `S` that takes its input in pieces.

`impl[S < Copy & BlockState] BlockHash[S]`

<h3 id="BlockHash.new"><code>pub fn new() -&gt; BlockHash[S]</code></h3>

A computation that has seen no bytes.

<h3 id="BlockHash.hmac"><code>pub fn hmac(key: List[u8]) -&gt; BlockHash[S]</code></h3>

A computation whose `finish` gives the HMAC of the message under `key` (RFC 2104).

<h3 id="BlockHash.absorb"><code>pub fn absorb(&amp;mut self, bytes: &amp;List[u8]) -&gt; void</code></h3>

Adds `bytes` to the message. Whole blocks compress straight from `bytes`; only a partial block is copied, so a call costs its blocks and less than a block of copied bytes.

<h3 id="BlockHash.finish"><code>pub fn finish(&amp;self) -&gt; Digest</code></h3>

The digest of every byte added so far, or the HMAC under the key of `hmac`. The computation is unchanged, so it can take more bytes.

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

<h3 id="BlockState.initial"><code>fn initial() -&gt; Self</code></h3>

The chaining value before any block.

<h3 id="BlockState.block_size"><code>fn block_size() -&gt; usize</code></h3>

The block size in bytes, 64 or 128; the length field fills the padded message's last eighth.

<h3 id="BlockState.little_endian"><code>fn little_endian() -&gt; bool</code></h3>

Whether the length field is little-endian (MD5) rather than big-endian.

<h3 id="BlockState.compress"><code>fn compress(self, bytes: &amp;List[u8], at: usize) -&gt; Self</code></h3>

The state after the block of `bytes` from `at`.

<h3 id="BlockState.digest"><code>fn digest(self) -&gt; List[u8]</code></h3>

The digest bytes of a final state.

Reference: [std.crypto.block_internal](https://herringtondarkholme.github.io/hd-lang/std/crypto.html)
