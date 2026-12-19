# Module `std.crypto.words_internal`

Word helpers that the hash functions share.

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

Reference: [std.crypto.words_internal](https://herringtondarkholme.github.io/hd-lang/std/crypto.html)
