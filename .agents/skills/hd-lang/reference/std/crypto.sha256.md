# Module `std.crypto.sha256`

The SHA-256 hash of bytes, per FIPS 180-4.

<a id="Sha256"></a>
## `Sha256`

```hd
pub struct Sha256:
    # private fields omitted
```

A SHA-256 computation fed in pieces: `update` adds bytes and `finish` returns the digest.

`impl Sha256`

<h3 id="Sha256.new"><code>pub fn new() -&gt; *mut Sha256</code></h3>

Returns a hasher that has seen no bytes, a new object that `update` changes.

<h3 id="Sha256.hmac"><code>pub fn hmac(key: List[u8]) -&gt; *mut Sha256</code></h3>

Returns a hasher whose `finish` gives HMAC-SHA256 of the message under `key`.

<h3 id="Sha256.update"><code>pub fn update(*mut self, bytes: &amp;List[u8]) -&gt; *mut Sha256</code></h3>

Adds `bytes` to the message and returns the hasher, so calls chain.

<h3 id="Sha256.finish"><code>pub fn finish(&amp;self) -&gt; Digest</code></h3>

Returns the digest of every byte added so far, or the HMAC-SHA256 under the key of `hmac`. The hasher is unchanged, so it can take more bytes.

<a id="sha256"></a>
## `sha256`

```hd
pub fn sha256(bytes: &List[u8]) -> Digest
```

The 32-byte SHA-256 digest of `bytes`, as FIPS 180-4 defines it.

Reference: [std.crypto.sha256](https://herringtondarkholme.github.io/hd-lang/std/crypto/sha256.html)
