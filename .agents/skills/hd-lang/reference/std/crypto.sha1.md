# Module `std.crypto.sha1`

The SHA-1 hash, 20 bytes.

## Examples

```hd
use std.crypto.sha1.sha1

assert_equal(sha1(&"abc".to_utf8()).to_hex(), "a9993e364706816aba3e25717850c26c9cd0d89d")
```

<a id="Sha1"></a>
## `Sha1`

```hd
pub struct Sha1:
    # private fields omitted
```

A Sha1 computation fed in pieces.

Call [`Sha1.update`] for each chunk and [`Sha1.finish`] for the digest. It gives the same
result as hashing all the bytes at once, and suits data that arrives in
parts.

### Examples

```hd
use std.crypto.sha1.{Sha1, sha1}

hasher := Sha1::new()
hasher.update(&"a".to_utf8()).update(&"bc".to_utf8())
assert(hasher.finish() == sha1(&"abc".to_utf8()))
```

`impl Sha1`

<h3 id="Sha1.new"><code>pub fn new() -&gt; *mut Sha1</code></h3>

Returns a hasher that has seen no bytes.


<h3 id="Sha1.update"><code>pub fn update(*mut self, bytes: &amp;List[u8]) -&gt; *mut Sha1</code></h3>

Adds `bytes` to the message and returns the hasher, so calls chain.


<h3 id="Sha1.finish"><code>pub fn finish(&amp;self) -&gt; Digest</code></h3>

Returns the digest of every byte added so far.

The hasher is unchanged, so it can take more bytes and finish again.


<a id="sha1"></a>
## `sha1`

```hd
pub fn sha1(bytes: &List[u8]) -> Digest
```

Returns the Sha1 digest of `bytes`.

SHA-1 collisions can be made on purpose, so do not use it for security. It
remains for old formats such as git.

### Examples

```hd
use std.crypto.sha1.sha1

digest := sha1(&"abc".to_utf8())
assert_equal(digest.bytes.len(), 20)
assert_equal(digest.to_hex(), "a9993e364706816aba3e25717850c26c9cd0d89d")
```

Reference: [std.crypto.sha1](https://herringtondarkholme.github.io/hd-lang/std/crypto/sha1.html)
