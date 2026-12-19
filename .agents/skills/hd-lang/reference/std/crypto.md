# Module `std.crypto`

Cryptography: digests, AES, authenticated ciphers and secure random bytes.

<a id="Digest"></a>
## `Digest`

```hd
pub struct Digest:
    pub bytes: List[u8]
```

The result of a hash, as bytes. Compare digests with `==`, which takes the same time wherever they differ.

`impl Digest`

<h3 id="Digest.to_hex"><code>pub fn to_hex(self) -&gt; string</code></h3>

The digest as lowercase hex text, two digits per byte.

Reference: [std.crypto](https://herringtondarkholme.github.io/hd-lang/std/crypto.html)
