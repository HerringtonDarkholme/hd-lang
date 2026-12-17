# Module `std.crypto`

Cryptography: digests, AES, authenticated ciphers and secure random bytes.

<a id="Digest"></a>
## `Digest`

```hd
pub struct Digest:
    pub bytes: List[u8]
```

The result of a hash, as bytes. Compare digests with `==`, which takes the same time wherever they differ.
See [std-crypto.digest-value](spec/std/crypto.md#r-std-crypto.digest-value).

`impl Digest`

<h3 id="Digest.to_hex"><code>pub fn to_hex(self) -&gt; string</code></h3>

The digest as lowercase hex text, two digits per byte.
See [std-crypto.digest.to-hex](spec/std/crypto.md#r-std-crypto.digest.to-hex).

Reference: [std.crypto](spec/std/crypto.md)
