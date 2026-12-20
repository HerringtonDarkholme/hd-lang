# Module `std.crypto.sha512`

The SHA-512 hash, 64 bytes, from FIPS 180-4.

## Examples

```hd
use std.crypto.sha512.sha512

assert_equal(sha512(&"abc".to_utf8()).to_hex(), "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f")
```

<a id="Sha512"></a>
## `Sha512`

```hd
pub struct Sha512:
    # private fields omitted
```

A Sha512 computation fed in pieces.

Call [`Sha512.update`] for each chunk and [`Sha512.finish`] for the digest. It gives the same
result as hashing all the bytes at once, and suits data that arrives in
parts.

### Examples

```hd
use std.crypto.sha512.{Sha512, sha512}

hasher := Sha512::new()
hasher.update(&"a".to_utf8()).update(&"bc".to_utf8())
assert(hasher.finish() == sha512(&"abc".to_utf8()))
```

`impl Sha512`

<h3 id="Sha512.new"><code>pub fn new() -&gt; *mut Sha512</code></h3>

Returns a hasher that has seen no bytes.


<h3 id="Sha512.hmac"><code>pub fn hmac(key: List[u8]) -&gt; *mut Sha512</code></h3>

Returns a hasher whose [`Sha512.finish`] gives HMAC-SHA512 of the message under
`key`.

Use it to authenticate a message with a shared secret. Compare MACs with
`==`.

#### Examples

```hd
use std.crypto.sha512.Sha512

mac := Sha512::hmac("key".to_utf8())
mac.update(&"message".to_utf8())
assert_equal(mac.finish().bytes.len(), 64)
```

<h3 id="Sha512.update"><code>pub fn update(*mut self, bytes: &amp;List[u8]) -&gt; *mut Sha512</code></h3>

Adds `bytes` to the message and returns the hasher, so calls chain.


<h3 id="Sha512.finish"><code>pub fn finish(&amp;self) -&gt; Digest</code></h3>

Returns the digest of every byte added so far, or the HMAC under the key given to [`Sha512.hmac`].

The hasher is unchanged, so it can take more bytes and finish again.


<a id="sha512"></a>
## `sha512`

```hd
pub fn sha512(bytes: &List[u8]) -> Digest
```

Returns the Sha512 digest of `bytes`.

It is faster than SHA-256 on 64-bit machines for large input.

### Examples

```hd
use std.crypto.sha512.sha512

digest := sha512(&"abc".to_utf8())
assert_equal(digest.bytes.len(), 64)
assert_equal(digest.to_hex(), "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f")
```

Reference: [std.crypto.sha512](https://herringtondarkholme.github.io/hd-lang/std/crypto/sha512.html)
