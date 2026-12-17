# Module `std.crypto.sha512`

The SHA-512 hash of bytes, per FIPS 180-4.

<a id="Sha512"></a>
## `Sha512`

```hd
pub struct Sha512:
    # private fields omitted
```

A SHA-512 computation that accepts its message in chunks.
See [std-crypto-sha512.streaming](spec/std/crypto-sha512.md#r-std-crypto-sha512.streaming).

`impl Sha512`

<h3 id="Sha512.new"><code>pub fn new() -&gt; *mut Sha512</code></h3>

Returns a fresh SHA-512 computation.
See [std-crypto-sha512.new](spec/std/crypto-sha512.md#r-std-crypto-sha512.new).

<h3 id="Sha512.hmac"><code>pub fn hmac(key: List[u8]) -&gt; *mut Sha512</code></h3>

Returns a fresh HMAC-SHA512 computation under key.
See [std-crypto-sha512.hmac](spec/std/crypto-sha512.md#r-std-crypto-sha512.hmac).

<h3 id="Sha512.update"><code>pub fn update(*mut self, bytes: &amp;List[u8]) -&gt; *mut Sha512</code></h3>

Adds bytes to the message and returns the same hasher.
See [std-crypto-sha512.update](spec/std/crypto-sha512.md#r-std-crypto-sha512.update).

<h3 id="Sha512.finish"><code>pub fn finish(&amp;self) -&gt; Digest</code></h3>

Returns the digest so far, leaving the hasher available for more input.
See [std-crypto-sha512.finish](spec/std/crypto-sha512.md#r-std-crypto-sha512.finish).

<a id="sha512"></a>
## `sha512`

```hd
pub fn sha512(bytes: &List[u8]) -> Digest
```

The 64-byte SHA-512 digest of bytes, as FIPS 180-4 defines it.
See [std-crypto-sha512.hash](spec/std/crypto-sha512.md#r-std-crypto-sha512.hash).

Reference: [std.crypto.sha512](spec/std/crypto-sha512.md)
