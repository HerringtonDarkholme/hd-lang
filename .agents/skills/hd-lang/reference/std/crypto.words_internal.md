# Module `std.crypto.words_internal`

Word helpers that the hash functions share.

## Functions

- [`rotl`](#rotl)
- [`word_be`](#word_be)

<a id="rotl"></a>
## `rotl`

```hd
pub fn rotl(word: u32, count: u32) -> u32
```

<a id="word_be"></a>
## `word_be`

```hd
pub fn word_be(bytes: &List[u8], at: usize) -> u32
```

