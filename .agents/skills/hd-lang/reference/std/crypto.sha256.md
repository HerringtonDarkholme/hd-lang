# Module `std.crypto.sha256`

The SHA-256 hash, 32 bytes, from FIPS 180-4.

## Examples

```hd
use std.crypto.sha256.sha256

assert_equal(sha256(&"abc".to_utf8()).to_hex(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
```

<a id="Sha256"></a>
## `Sha256`

```hd
pub struct Sha256:
    # private fields omitted
```

A Sha256 computation fed in pieces.

Call [`Sha256.update`] for each chunk and [`Sha256.finish`] for the digest. It gives the same
result as hashing all the bytes at once, and suits data that arrives in
parts.

### Examples

```hd
use std.crypto.sha256.{Sha256, sha256}

hasher := Sha256::new()
hasher.update(&"a".to_utf8()).update(&"bc".to_utf8())
assert(hasher.finish() == sha256(&"abc".to_utf8()))
```

`impl Sha256`

<h3 id="Sha256.new"><code>pub fn new() -&gt; *mut Sha256</code></h3>

Returns a hasher that has seen no bytes.


<h3 id="Sha256.hmac"><code>pub fn hmac(key: List[u8]) -&gt; *mut Sha256</code></h3>

Returns a hasher whose [`Sha256.finish`] gives HMAC-SHA256 of the message under
`key`.

Use it to authenticate a message with a shared secret. Compare MACs with
`==`.

#### Examples

```hd
use std.crypto.sha256.Sha256

mac := Sha256::hmac("key".to_utf8())
mac.update(&"message".to_utf8())
assert_equal(mac.finish().bytes.len(), 32)
```

<h3 id="Sha256.update"><code>pub fn update(*mut self, bytes: &amp;List[u8]) -&gt; *mut Sha256</code></h3>

Adds `bytes` to the message and returns the hasher, so calls chain.


<h3 id="Sha256.finish"><code>pub fn finish(&amp;self) -&gt; Digest</code></h3>

Returns the digest of every byte added so far, or the HMAC under the key given to [`Sha256.hmac`].

The hasher is unchanged, so it can take more bytes and finish again.


<a id="sha256"></a>
## `sha256`

```hd
pub fn sha256(bytes: &List[u8]) -> Digest
```

Returns the Sha256 digest of `bytes`.

It is a good default for integrity and fingerprints.

### Examples

```hd
use std.crypto.sha256.sha256

digest := sha256(&"abc".to_utf8())
assert_equal(digest.bytes.len(), 32)
assert_equal(digest.to_hex(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
```

Reference: [std.crypto.sha256](https://herringtondarkholme.github.io/hd-lang/std/crypto/sha256.html)
