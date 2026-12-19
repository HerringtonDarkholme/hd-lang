# Module `std.encoding.base64`

Bytes as base64 text, and back.

Use base64 to carry binary data in text: tokens, small files in JSON, data
URLs, and basic-auth headers. It makes the data about a third longer. Pick
the variant to match the other side: `Standard` for most uses, `Url` for
text in a URL or a file name. The `NoPad` variants leave off the trailing
`=`. For hashes and dumps people read, `std.encoding.hex` is easier.

Most code needs only `Base64.Standard.encode` and `Base64.Standard.decode`;
choose `Url` for tokens in URLs.

## Examples

```hd
use std.encoding.base64.Base64

token := Base64.Url.encode(&"user:secret?".to_utf8())
assert_equal(token, "dXNlcjpzZWNyZXQ_")
assert_equal(Base64.Url.decode(token), .Ok("user:secret?".to_utf8()))
```

<a id="Base64"></a>
## `Base64`

```hd
pub enum Base64:
    Standard
    StandardNoPad
    Url
    UrlNoPad
```

A base64 variant: the standard or the URL-safe alphabet, each with or
without `=` padding.

Both sides must use the same variant. `Standard` uses `+` and `/`. `Url`
uses `-` and `_` instead, so the text is safe in URLs and file names. The
padded variants fill the text to a multiple of four with `=`, and decoding
them requires it. The `NoPad` variants write no `=` and accept none.

### Examples

```hd
use std.encoding.base64.Base64

data := [251, 255]
assert_equal(Base64.Standard.encode(&data), "+/8=")
assert_equal(Base64.StandardNoPad.encode(&data), "+/8")
assert_equal(Base64.Url.encode(&data), "-_8=")
assert_equal(Base64.UrlNoPad.encode(&data), "-_8")
```

`impl Base64`

<h3 id="Base64.encode"><code>pub fn encode(self, bytes: &amp;List[u8]) -&gt; string</code></h3>

Writes the bytes as base64 text in this variant.

An empty list gives an empty string.

#### Examples

```hd
use std.encoding.base64.Base64

assert_equal(Base64.Standard.encode(&"hi!".to_utf8()), "aGkh")
assert_equal(Base64.Standard.encode(&"hi".to_utf8()), "aGk=")
```

<h3 id="Base64.decode"><code>pub fn decode(self, text: string) -&gt; Result[List[u8], DecodeError]</code></h3>

Reads base64 text in this variant into bytes, or returns the first
error.

The text must use this variant's alphabet and padding rules, with no
spaces or line breaks; strip them first. Errors carry the byte position:
an `InvalidCharacter`, an `InvalidLength` for text that ends mid-unit,
or an `InvalidPadding`.

#### Examples

```hd
use std.encoding.DecodeError
use std.encoding.base64.Base64

assert_equal(Base64.Standard.decode("aGkh"), .Ok([104, 105, 33]))
assert_equal(Base64.Standard.decode("aGk"), .Err(DecodeError.InvalidLength(3)))
assert_equal(Base64.StandardNoPad.decode("aGk"), .Ok([104, 105]))
assert(Base64.Standard.decode("a!kh").is_err())
```

Reference: [std.encoding.base64](https://herringtondarkholme.github.io/hd-lang/std/encoding/base64.html)
