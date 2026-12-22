# Module `std.crypto`

Cryptography: hashes, HMAC, AES, authenticated encryption and secure random bytes.

std.crypto.sha256  The SHA-256 hash, 32 bytes, from FIPS 180-4.
std.crypto.sha512  The SHA-512 hash, 64 bytes, from FIPS 180-4.
std.crypto.md5  The MD5 hash, 16 bytes.
std.crypto.sha1  The SHA-1 hash, 20 bytes.
std.crypto.aes  The AES block cipher: encrypts and decrypts one 16-byte block, in constant time.
std.crypto.cipher  Authenticated encryption with AES-GCM, and AES counter mode.
std.crypto.rand  Secure random bytes for keys, nonces and salts.
std.crypto.Digest  pub struct Digest  The result of a hash: its bytes.
