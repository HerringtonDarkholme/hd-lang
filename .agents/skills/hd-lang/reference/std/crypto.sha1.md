# Module `std.crypto.sha1`

The SHA-1 hash, 20 bytes.

## Examples

```hd
use std.crypto.sha1.sha1

assert_equal(sha1(&"abc".to_utf8()).to_hex(), "a9993e364706816aba3e25717850c26c9cd0d89d")
```

## `Sha1`

```hd
pub struct Sha1:
    # private fields omitted
```

A Sha1 computation fed in pieces.

Call `std.crypto.sha1.Sha1.update` for each chunk and `std.crypto.sha1.Sha1.finish` for the digest. It gives the same
result as hashing all the bytes at once, and suits data that arrives in
parts.

### Examples

```hd
use std.crypto.sha1.{Sha1, sha1}

hasher := Sha1::new()
hasher.update(&"a".to_utf8()).update(&"bc".to_utf8())
assert(hasher.finish() == sha1(&"abc".to_utf8()))
```

### `Sha1.new`

```hd
pub fn new() -> *mut Sha1
```

Returns a hasher that has seen no bytes.


### `Sha1.update`

```hd
pub fn update(*mut self, bytes: &List[u8]) -> *mut Sha1
```

Adds `bytes` to the message and returns the hasher, so calls chain.


### `Sha1.finish`

```hd
pub fn finish(&self) -> Digest
```

Returns the digest of every byte added so far.

The hasher is unchanged, so it can take more bytes and finish again.


- `impl Write for Sha1`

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
