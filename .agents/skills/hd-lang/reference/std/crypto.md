# Module `std.crypto`

Cryptography: hashes, HMAC, AES, authenticated encryption and secure random
bytes.

`sha256` and `sha512` hash bytes to a `std.crypto.Digest`; `Sha256::hmac` and
`Sha512::hmac` add a secret key to make a message authentication code. `md5`
and `sha1` exist for old formats and checksums, and are broken for security.
`Aes` is the block cipher, and `Gcm` on top of it encrypts and authenticates
a message in one step: `seal` and `open`. `Ctr` is the streaming counter
mode, with no authentication. `rand.fill` draws secure random bytes for keys
and nonces. Compare digests with `==`, which takes the same time wherever
they differ. Never reuse a nonce under the same key.

Most programs need `sha256`, and `Gcm` with `rand.fill` for encryption.

## Examples

```hd
use std.crypto.sha256.sha256

digest := sha256(&"abc".to_utf8())
assert(digest == sha256(&"abc".to_utf8()))
assert_equal(digest.to_hex(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
```

## `Digest`

```hd
pub struct Digest:
    pub bytes: List[u8]
```

The result of a hash: its bytes.

Compare two digests with `==`, which runs in the same time wherever they
differ, so it does not leak how much of a secret matched. Use `std.crypto.Digest.to_hex` to
show one.

### Examples

```hd
use std.crypto.sha256.sha256

a := sha256(&"abc".to_utf8())
b := sha256(&"abd".to_utf8())
assert(a != b)
assert_equal(a.bytes.len(), 32)
```

### `Digest.to_hex`

```hd
pub fn to_hex(self) -> string
```

Returns the digest as lowercase hex, two digits per byte.

#### Examples

```hd
use std.crypto.md5.md5

assert_equal(md5(&"abc".to_utf8()).to_hex(), "900150983cd24fb0d6963f7d28e17f72")
```

- `impl Eq for Digest`

## Modules

- `std.crypto.sha256`: The SHA-256 hash, 32 bytes, from FIPS 180-4.
- `std.crypto.sha512`: The SHA-512 hash, 64 bytes, from FIPS 180-4.
- `std.crypto.md5`: The MD5 hash, 16 bytes.
- `std.crypto.sha1`: The SHA-1 hash, 20 bytes.
- `std.crypto.aes`: The AES block cipher: encrypts and decrypts one 16-byte block, in constant time.
- `std.crypto.cipher`: Authenticated encryption with AES-GCM, and AES counter mode.
- `std.crypto.rand`: Secure random bytes for keys, nonces and salts.
