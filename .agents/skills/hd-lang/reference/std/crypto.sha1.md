# Module `std.crypto.sha1`

The SHA-1 digest of bytes, per FIPS 180-4.

<a id="Sha1"></a>
## `Sha1`

```hd
pub struct Sha1:
    # private fields omitted
```

A SHA-1 computation fed in pieces: `update` adds bytes and `finish` returns the digest.

`impl Sha1`

<h3 id="Sha1.new"><code>pub fn new() -&gt; *mut Sha1</code></h3>

Returns a hasher that has seen no bytes, a new object that `update` changes.

<h3 id="Sha1.update"><code>pub fn update(*mut self, bytes: &amp;List[u8]) -&gt; *mut Sha1</code></h3>

Adds `bytes` to the message and returns the hasher, so calls chain.

<h3 id="Sha1.finish"><code>pub fn finish(&amp;self) -&gt; Digest</code></h3>

Returns the digest of every byte added so far. The hasher is unchanged, so it can take more bytes.

<a id="sha1"></a>
## `sha1`

```hd
pub fn sha1(bytes: &List[u8]) -> Digest
```

The 20-byte SHA-1 (FIPS 180-4) digest of `bytes`. Not for security: SHA-1 is broken for collisions.

Reference: [std.crypto.sha1](https://herringtondarkholme.github.io/hd-lang/std/crypto/sha1.html)
