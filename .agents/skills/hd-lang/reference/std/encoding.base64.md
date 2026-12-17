# Module `std.encoding.base64`

Bytes as base64 text, and back.

<a id="Base64"></a>
## `Base64`

```hd
pub enum Base64:
    Standard
    StandardNoPad
    Url
    UrlNoPad
```

A base64 encoding: the standard or URL-safe alphabet, with or without `=` padding.
See [std-encoding.base64.variants](spec/std/encoding.md#r-std-encoding.base64.variants).

`impl Base64`

<h3 id="Base64.encode"><code>pub fn encode(self, bytes: &amp;List[u8]) -&gt; string</code></h3>

The bytes as text in this encoding.
See [std-encoding.base64.encode](spec/std/encoding.md#r-std-encoding.base64.encode).

<h3 id="Base64.decode"><code>pub fn decode(self, text: string) -&gt; Result[List[u8], DecodeError]</code></h3>

Reads text in this encoding into bytes, or returns the first error.
See [std-encoding.base64.decode](spec/std/encoding.md#r-std-encoding.base64.decode).

Reference: [std.encoding.base64](spec/std/encoding.md)
