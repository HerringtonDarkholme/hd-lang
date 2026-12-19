# Module `std.crypto.aes`

The AES block cipher, in constant time.

<a id="Aes"></a>
## `Aes`

```hd
pub struct Aes:
    # private fields omitted
```

An immutable expanded AES key for encryption and decryption.

`impl Aes`

<h3 id="Aes.new"><code>pub fn new(key: List[u8]) -&gt; Result[Aes, AesError]</code></h3>

Expands a 16-, 24-, or 32-byte AES key.

<h3 id="Aes.block_size"><code>pub fn block_size(&amp;self) -&gt; usize</code></h3>

AES always processes 16-byte blocks.

<h3 id="Aes.encrypt_block"><code>pub fn encrypt_block(&amp;self, block: List[u8]) -&gt; List[u8]</code></h3>

Encrypts one block, returning a new 16-byte list.

<h3 id="Aes.encrypt_block_into"><code>pub fn encrypt_block_into(&amp;self, block: &amp;mut List[u8], offset: usize) -&gt; void</code></h3>

Encrypts sixteen bytes in a caller buffer, starting at offset.

<h3 id="Aes.decrypt_block"><code>pub fn decrypt_block(&amp;self, block: List[u8]) -&gt; List[u8]</code></h3>

Decrypts one block, returning a new 16-byte list.

<a id="AesError"></a>
## `AesError`

```hd
pub enum AesError:
    InvalidKeyLength(length: usize)
```

Why an AES key was rejected.

Reference: [std.crypto.aes](https://herringtondarkholme.github.io/hd-lang/std/crypto/aes.html)
