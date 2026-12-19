# Module `std.compress.huffman_internal`

Code helpers that DEFLATE's encoder and decoder share.

<a id="code_order"></a>
## `code_order`

```hd
pub fn code_order(index: usize) -> usize
```

<a id="reverse"></a>
## `reverse`

```hd
pub fn reverse(code: u32, count: u32) -> u32
```

Reference: [std.compress.huffman_internal](https://herringtondarkholme.github.io/hd-lang/std/compress.html)
