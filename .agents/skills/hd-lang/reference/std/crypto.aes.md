# Module `std.crypto.aes`

The AES block cipher: encrypts and decrypts one 16-byte block, in constant
time.

Use it through `Gcm` or `Ctr` for real messages. A block alone, with the
same key, always gives the same output, so it hides nothing about
repetition.

## Examples

```hd
use std.crypto.aes.Aes

key := [for n in 0..16 => u8(n)]
aes := Aes::new(key).unwrap()
block := [for n in 0..16 => u8(n)]
assert_equal(aes.decrypt_block(aes.encrypt_block(block.clone())), block)
```

## `Aes`

```hd
pub struct Aes:
    # private fields omitted
```

An expanded AES key that encrypts and decrypts blocks.

It is immutable and can be shared. Use it with `Gcm` for authenticated
encryption.


### `Aes.new`

```hd
pub fn new(key: List[u8]) -> Result[Aes, AesError]
```

Expands a key of 16, 24 or 32 bytes, for AES-128, AES-192 or AES-256.

#### Errors

Returns `AesError.InvalidKeyLength` for any other length.

#### Examples

```hd
use std.crypto.aes.{Aes, AesError}

assert(Aes::new([for _ in 0..32 => u8(1)]).is_ok())
assert_equal(Aes::new([1u8]).err().unwrap(), AesError.InvalidKeyLength(1))
```

### `Aes.block_size`

```hd
pub fn block_size(&self) -> usize
```

Returns 16, the size of every AES block.


### `Aes.encrypt_block`

```hd
pub fn encrypt_block(&self, block: List[u8]) -> List[u8]
```

Encrypts one 16-byte block and returns the 16 bytes.

#### Panics

Panics when `block` is not 16 bytes.

#### Examples

```hd
use std.crypto.aes.Aes

aes := Aes::new([for _ in 0..16 => u8(0)]).unwrap()
sealed := aes.encrypt_block([for _ in 0..16 => u8(0)])
assert_equal(sealed.len(), 16)
```

### `Aes.encrypt_block_into`

```hd
pub fn encrypt_block_into(&self, block: &mut List[u8], offset: usize) -> void
```

Encrypts the 16 bytes at `offset` in `block`, in place.

Use it to avoid allocating a list per block.


### `Aes.decrypt_block`

```hd
pub fn decrypt_block(&self, block: List[u8]) -> List[u8]
```

Decrypts one 16-byte block and returns the 16 bytes.

#### Panics

Panics when `block` is not 16 bytes.


- `impl Block for Aes`

## `AesError`

```hd
@error
pub enum AesError:
    @error("AES key must contain 16, 24, or 32 bytes; got $length")
    InvalidKeyLength(length: usize)
```

Why an AES key was rejected: its length was not 16, 24 or 32 bytes.


- `impl Display for AesError`
- `impl Error for AesError`
- `impl Debug for AesError` (derived)
- `impl Eq for AesError` (derived)
