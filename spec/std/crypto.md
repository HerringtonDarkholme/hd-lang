# Crypto

Status: standard library specification draft.

This chapter defines `std.crypto` and its child modules `std.crypto.sha256`,
`std.crypto.md5` and `std.crypto.sha1`, which `lib/std` writes in ordinary
hd over the language tier:

- `Digest`, the result of a hash, with constant-time equality;
- `Sha256`, a SHA-256 computation that takes its input in pieces;
- `Sha256::hmac`, the same hasher keyed for HMAC-SHA256;
- `sha256`, the SHA-256 digest of bytes in one call;
- `md5` and `sha1`, with `Md5` and `Sha1`, for digests other tools
  publish, not for security;
- each hasher as a `std.io.Write` sink.

Nothing in it is language tier. The 32-bit word arithmetic uses the
wrapping methods of [Num](num.md#wrapping-arithmetic) and the shifts of
[Shifts](../lang/05-expressions.md#shifts).

1. r[std-crypto.import] `std.crypto` declares `Digest`, and its child module `std.crypto.sha256`, which it re-exports, declares `Sha256` and `sha256`. None is a prelude name; code imports them, as in `use std.crypto.sha256.sha256`.

```text complete std/crypto/sha-256/digest-sha256-vectors.hd
use std.crypto.sha256.sha256

fn digest_of(text: string) -> string:
    sha256(&text.bytes().collect()).to_hex()
```

## Digest

A `Digest` holds the bytes of a hash result. It compares in constant time,
as Go's `hmac.Equal` does, so checking a received signature does not
reveal how many leading bytes were right.

```text type-fragment
pub struct Digest:
    pub bytes: List[u8]

impl Digest:
    pub fn to_hex(self) -> string

impl Eq for Digest
```

1. r[std-crypto.digest-value] `Digest` is a struct, a value, with one public field, `bytes: List[u8]`. A copy of a digest is independent of the original. Code may build one from bytes it received, as `Digest { bytes: hex_decode(text)? }`.
2. r[std-crypto.digest.to-hex] `to_hex` returns the bytes as lowercase hex text, as [`hex_encode`](encoding.md#r-std-encoding.hex.encode) does.
3. r[std-crypto.digest.eq] Two digests are equal when their byte lists have the same length and the same bytes.
4. r[std-crypto.digest.eq.constant-time] When the lengths are equal, `==` reads every byte pair, and neither its control flow nor its memory accesses depend on the byte values.
5. r[std-crypto.digest.eq.length] Digests of different lengths are unequal, and the comparison may return before it reads any byte.
6. r[std-crypto.digest.eq.scope] The property covers `==` on two `Digest` values only. Comparing their `bytes` lists or `to_hex` texts is not constant time.

```text complete std/crypto/digest/digest-eq.hd
use std.crypto.{Digest}
use std.crypto.sha256.{sha256}
use std.encoding.hex.hex_decode

fn signature_matches(body: List[u8], sent_hex: string) -> bool:
    match hex_decode(sent_hex):
        .Ok(sent) => sha256(&body) == Digest { bytes: sent }
        .Err(_) => false
```

> **Why.** A `List[u8]` comparison stops at the first differing byte. An
> attacker who times many forged signatures learns the right bytes one at
> a time. The length is not secret: a SHA-256 digest is always 32 bytes.

## SHA-256

`sha256` hashes bytes with SHA-256:

```text complete std/crypto/sha-256/digest-sha256-vectors.hd
use std.crypto.sha256.sha256

fn checksum(text: string) -> string:
    sha256(&text.bytes().collect()).to_hex()

fn same_content(left: List[u8], right: List[u8]) -> bool:
    sha256(&left) == sha256(&right)
```

| Rule | Function | Result |
| --- | --- | --- |
| r[std-crypto.sha256] `sha256` | `pub fn sha256(bytes: &List[u8]) -> Digest` | the SHA-256 digest of `bytes` |

1. r[std-crypto.sha256.fips] The digest is SHA-256 as FIPS 180-4 defines it, of the message that `bytes` holds in order.
2. r[std-crypto.sha256.length] The result's `bytes` holds 32 bytes: the eight words of the final hash value in order, each written high byte first.
3. r[std-crypto.sha256.hex] So `sha256(bytes).to_hex()` returns 64 lowercase hex digits.
4. r[std-crypto.sha256.oneshot] `sha256(bytes)` returns the same digest as `Sha256::new().update(bytes).finish()`, and does not copy `bytes`.
5. r[std-crypto.no-panic] `sha256`, `Sha256::new`, `Sha256::hmac`, `update`, `finish`, `to_hex` and `==` on digests do not panic.

| Message | `to_hex` gives |
| --- | --- |
| `""` | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `"abc"` | `ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad` |

> **Note.** A string's message is its UTF-8 bytes, from the language-tier
> `bytes` method
> ([`module.string.bytes`](../lang/10-modules.md#r-module.string.bytes)).
> So the digest of a text matches the `sha256sum` of a file that holds
> exactly that text.

> **Why.** SHA-256 covers what a script needs: checksums, content
> addresses, and comparison with other tools. MD5 and SHA-1 are broken for
> collisions, so they are only for matching digests that other tools
> publish ([MD5 And SHA-1](#md5-and-sha-1)).

## Streaming

`Sha256` hashes input that arrives in pieces, as Go's `hash.Hash` and
Rust's `Digest` do: `new`, then `update` for each piece, then `finish`.
A reader of a large file or a socket feeds each chunk to `update` and
never holds the whole message.

```text type-fragment
pub struct Sha256: ...

impl Sha256:
    pub fn new() -> *mut Sha256
    pub fn update(*mut self, bytes: &List[u8]) -> *mut Sha256
    pub fn finish(&self) -> Digest
```

```text complete std/crypto/streaming/digest-sha256-stream.hd
use std.crypto.{Digest}
use std.crypto.sha256.{Sha256}

fn digest_of_chunks(chunks: List[List[u8]]) -> Digest:
    hasher := Sha256::new()
    for chunk in chunks:
        hasher.update(&chunk)
    hasher.finish()
```

1. r[std-crypto.sha256.decl-struct] `Sha256` is a struct with private fields, used behind `*mut`. Code cannot build one except with `Sha256::new`.
2. r[std-crypto.sha256.new-ref] `Sha256::new() -> &mut Sha256` returns a new object, a hasher that has seen no bytes. Copies of the reference share it.
3. r[std-crypto.sha256.update-ref] `h.update(bytes: &List[u8]) -> *mut Sha256` adds `bytes` to the end of the message and returns `h`, so calls chain; it takes `*mut self`. The message is the bytes of all calls in call order, so how it is split across calls does not change the digest.
4. r[std-crypto.sha256.finish] `h.finish() -> Digest` returns the digest of the message added so far, as [`sha256`](#r-std-crypto.sha256) defines it. It takes `self`, so it leaves `h` as it was: `h` takes more `update` calls, and a second `finish` returns the same digest.
5. r[std-crypto.sha256.memory] `Sha256` keeps at most one partial block of the message, fewer than 64 bytes. `update` hashes each full block as it arrives, and `finish` pads only the last block.

> **Why.** `sha256` needs the whole message in memory. Streaming lets a
> script hash a file larger than memory. Keeping the hasher usable after
> `finish` is what Go's `Sum` does.

## HMAC

`Sha256::hmac` keys the hasher, as BLAKE3's `Hasher::new_keyed` does.
Webhooks and signed tokens carry an HMAC-SHA256 of the body; the receiver
computes the same MAC under the shared secret and compares.

```text type-fragment
impl Sha256:
    pub fn hmac(key: List[u8]) -> *mut Sha256
```

```text complete std/crypto/hmac/digest-hmac.hd
use std.crypto.{Digest}
use std.crypto.sha256.{Sha256}
use std.encoding.hex.hex_decode

fn signature_ok(secret: string, body: string, sent_hex: string) -> bool:
    match hex_decode(sent_hex):
        .Ok(sent) =>
            expected := Sha256::hmac(secret.bytes().collect()).update(&body.bytes().collect()).finish()
            expected == Digest { bytes: sent }
        .Err(_) => false
```

1. r[std-crypto.hmac-ref] `Sha256::hmac(key: List[u8]) -> &mut Sha256` returns a new object, a hasher that has seen no message bytes. Its `finish` returns HMAC-SHA256 of the message under `key`, as RFC 2104 defines it with SHA-256 as the hash.
2. r[std-crypto.hmac.key] A key longer than 64 bytes is replaced by its SHA-256 digest first; a key of up to 64 bytes is used as given. The result is padded with zero bytes to 64 bytes. An empty key is allowed.
3. r[std-crypto.hmac.finish] `update`, and `finish` leaving the hasher unchanged, behave as for a plain hasher ([`update`](#r-std-crypto.sha256.update-ref), [`finish`](#r-std-crypto.sha256.finish)): the split of the message across calls does not change the MAC.
4. r[std-crypto.hmac.result] The result is a `Digest` of 32 bytes. Checking a received MAC is `expected == sent`, constant time by [`==`](#r-std-crypto.digest.eq.constant-time).
5. r[std-crypto.hmac.vectors] The MACs of RFC 4231 test cases 1 to 7 are the values that RFC lists for HMAC-SHA-256 (case 5 in full, not truncated).

> **Cost.** A keyed hasher compresses three more 64-byte blocks than a
> plain one: the inner key block, the outer key block, and the block that
> holds the inner digest.

> **Why.** Hashing `key || message` is not a MAC: an attacker who sees
> the digest can extend it. HMAC's two nested hashes avoid that.

## MD5 And SHA-1

`md5` and `sha1` compute the digests that other tools publish: an S3
ETag, a `.md5` file beside a download, a git object id. They have the
shape of `sha256`:

```text complete std/crypto/md5-and-sha-1/sha1-fips-180-vectors.hd
use std.crypto.{Digest}
use std.crypto.md5.md5
use std.crypto.sha1.Sha1

fn etag_matches(part: List[u8], etag: Digest) -> bool:
    md5(&part) == etag

fn git_blob_id(content: List[u8]) -> string:
    let header: List[u8] = "blob ${content.len()}\0".bytes().collect()
    Sha1::new().update(&header).update(&content).finish().to_hex()
```

1. r[std-crypto.md5-sha1.import] `std.crypto.md5` declares `md5` and `Md5`, and `std.crypto.sha1` declares `sha1` and `Sha1`. `std.crypto` re-exports both modules; none is a prelude name.
2. r[std-crypto.md5] `md5(bytes: &List[u8]) -> Digest` is the MD5 digest of RFC 1321 of the message that `bytes` holds in order.
3. r[std-crypto.md5.length] An MD5 digest holds 16 bytes: the four words of the final state in order, each written low byte first.
4. r[std-crypto.sha1] `sha1(bytes: &List[u8]) -> Digest` is the SHA-1 digest of FIPS 180-4 of the message that `bytes` holds in order.
5. r[std-crypto.sha1.length] A SHA-1 digest holds 20 bytes: the five words of the final state in order, each written high byte first.
6. r[std-crypto.md5.hasher] `Md5` has `new`, `update` and `finish` with the rules of `Sha256`'s, from [`decl-struct`](#r-std-crypto.sha256.decl-struct) to [`memory`](#r-std-crypto.sha256.memory), and gives MD5 digests.
7. r[std-crypto.sha1.hasher] `Sha1` has `new`, `update` and `finish` with the same rules, and gives SHA-1 digests.
8. r[std-crypto.md5-sha1.no-panic] `md5`, `sha1`, and the methods of `Md5` and `Sha1` do not panic.
9. r[std-crypto.md5-sha1.not-security] MD5 and SHA-1 are broken for collisions: anyone can build two messages with one digest. A digest of either proves nothing about a message an adversary chose.

| Message | `md5` | `sha1` |
| --- | --- | --- |
| `""` | `d41d8cd98f00b204e9800998ecf8427e` | `da39a3ee5e6b4b0d3255bfef95601890afd80709` |
| `"abc"` | `900150983cd24fb0d6963f7d28e17f72` | `a9993e364706816aba3e25717850c26c9cd0d89d` |

> **Why.** Go keeps both in `crypto`, documented as broken, and so do
> Python's `hashlib` and Rust's RustCrypto. They return a `Digest` and
> share `sha256`'s rules, so they live beside it. Use `sha256` for a new
> format.

## Hashers As Write Sinks

`Md5`, `Sha1`, `Sha256` and `Sha512` are `std.io.Write` sinks, as Go's
`hash.Hash` embeds `io.Writer`. So `io.copy!` streams any reader into a
hasher one chunk at a time:

```text complete std/crypto/md5-and-sha-1/hashers-are-write-sinks.hd
use std.crypto.md5.Md5
use std.io.{IoError, Read, copy}

fn md5sum![R < Read](input: &mut R) -> Result[string, IoError]:
    hasher := Md5::new()
    _ := copy!(input, hasher)?
    .Ok(hasher.finish().to_hex())
```

1. r[std-crypto.hasher.write] `Md5`, `Sha1`, `Sha256` and `Sha512` implement [`Write`](io.md#r-std-io.write.decl), so a `*mut` hasher passes where a `&mut W` with `W < Write` is wanted.
2. r[std-crypto.hasher.write-update] `write!(bytes)` adds `bytes` to the message as `update` does. It never waits and returns `.Ok(())`; `flush!` returns `.Ok(())`.

> **Why.** A shared digest trait, as Rust's `Digest`, would serve code
> that picks an algorithm at run time. No program in scope does, and
> `Write` already lets `copy!` feed every hasher.

See also: [Encoding](encoding.md), [Hash](hash.md), [IO](io.md).
