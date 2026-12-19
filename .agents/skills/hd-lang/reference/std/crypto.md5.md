# Module `std.crypto.md5`

The MD5 hash, 16 bytes.

## Examples

```hd
use std.crypto.md5.md5

assert_equal(md5(&"abc".to_utf8()).to_hex(), "900150983cd24fb0d6963f7d28e17f72")
```

<a id="Md5"></a>
## `Md5`

```hd
pub struct Md5:
    # private fields omitted
```

A Md5 computation fed in pieces.

Call [`Md5.update`] for each chunk and [`Md5.finish`] for the digest. It gives the same
result as hashing all the bytes at once, and suits data that arrives in
parts.

### Examples

```hd
use std.crypto.md5.{Md5, md5}

hasher := Md5::new()
hasher.update(&"a".to_utf8()).update(&"bc".to_utf8())
assert(hasher.finish() == md5(&"abc".to_utf8()))
```

`impl Md5`

<h3 id="Md5.new"><code>pub fn new() -&gt; *mut Md5</code></h3>

Returns a hasher that has seen no bytes.


<h3 id="Md5.update"><code>pub fn update(*mut self, bytes: &amp;List[u8]) -&gt; *mut Md5</code></h3>

Adds `bytes` to the message and returns the hasher, so calls chain.


<h3 id="Md5.finish"><code>pub fn finish(&amp;self) -&gt; Digest</code></h3>

Returns the digest of every byte added so far.

The hasher is unchanged, so it can take more bytes and finish again.


<a id="md5"></a>
## `md5`

```hd
pub fn md5(bytes: &List[u8]) -> Digest
```

Returns the Md5 digest of `bytes`.

MD5 collisions can be made on purpose, so do not use it for security. It
remains for checksums and old formats.

### Examples

```hd
use std.crypto.md5.md5

digest := md5(&"abc".to_utf8())
assert_equal(digest.bytes.len(), 16)
assert_equal(digest.to_hex(), "900150983cd24fb0d6963f7d28e17f72")
```

Reference: [std.crypto.md5](https://herringtondarkholme.github.io/hd-lang/std/crypto/md5.html)
