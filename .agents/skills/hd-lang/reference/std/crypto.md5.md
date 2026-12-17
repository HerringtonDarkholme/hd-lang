# Module `std.crypto.md5`

The MD5 digest of bytes, per RFC 1321.

<a id="md5"></a>
## `md5`

```hd
pub fn md5(bytes: &List[u8]) -> Digest
```

The 16-byte MD5 (RFC 1321) digest of `bytes`. Not for security: MD5 is broken for collisions.
See [std-crypto.md5](spec/std/crypto.md#r-std-crypto.md5).

<a id="Md5"></a>
## `Md5`

```hd
pub struct Md5:
    # private fields omitted
```

An MD5 computation fed in pieces: `update` adds bytes and `finish` returns the digest.
See [std-crypto.md5.hasher](spec/std/crypto.md#r-std-crypto.md5.hasher).

`impl Md5`

<h3 id="Md5.new"><code>pub fn new() -&gt; *mut Md5</code></h3>

Returns a hasher that has seen no bytes, a new object that `update` changes.
See [std-crypto.md5.hasher](spec/std/crypto.md#r-std-crypto.md5.hasher).

<h3 id="Md5.update"><code>pub fn update(*mut self, bytes: &amp;List[u8]) -&gt; *mut Md5</code></h3>

Adds `bytes` to the message and returns the hasher, so calls chain.
See [std-crypto.md5.hasher](spec/std/crypto.md#r-std-crypto.md5.hasher).

<h3 id="Md5.finish"><code>pub fn finish(&amp;self) -&gt; Digest</code></h3>

Returns the digest of every byte added so far. The hasher is unchanged, so it can take more bytes.
See [std-crypto.md5.hasher](spec/std/crypto.md#r-std-crypto.md5.hasher).

Reference: [std.crypto.md5](spec/std/crypto.md)
