# Module `std.url`

URI references (RFC 3986): parsing, components, and percent-encoding.

<a id="Url"></a>
## `Url`

```hd
pub struct Url:
    pub scheme: string?
    pub host: string?
    pub port: u16?
    pub path: string
    pub query: List[(string, string)] = []
    pub fragment: string? = .None
    pub raw_path: string
    # private fields omitted
```

Parsed URI reference. Public components are values, not references.

`impl Url`

<h3 id="Url.parse"><code>pub fn parse(text: string) -&gt; Result[Url, UrlError]</code></h3>

<h3 id="Url.resolve"><code>pub fn resolve(&amp;self, reference: string) -&gt; Result[Url, UrlError]</code></h3>

<h3 id="Url.push_segment"><code>pub fn push_segment(&amp;mut self, text: string) -&gt; void</code></h3>

Appends one decoded path segment, preserving existing empty segments.
See [std-url.segment.push](spec/std/url.md#r-std-url.segment.push).

<h3 id="Url.path_segments"><code>pub fn path_segments(&amp;self) -&gt; List[string]</code></h3>

Splits the encoded path before decoding, retaining empty segments.
See [std-url.segment.list](spec/std/url.md#r-std-url.segment.list).

<h3 id="Url.query_as"><code>pub fn query_as[T &lt; Deserialize](&amp;self) -&gt; Result[T, FormError]</code></h3>

<h3 id="Url.set_query_as"><code>pub fn set_query_as[T &lt; Serialize](&amp;mut self, value: T) -&gt; void</code></h3>

<h3 id="Url.param"><code>pub fn param(&amp;self, name: string) -&gt; string?</code></h3>

<h3 id="Url.add_param"><code>pub fn add_param[T &lt; Display](&amp;mut self, name: string, value: T) -&gt; void</code></h3>

<a id="UrlError"></a>
## `UrlError`

```hd
pub enum UrlError:
    Invalid(text: string)
    RelativeWithoutBase(text: string)
    InvalidEncoding(text: string, offset: usize)
```

<a id="encode_component"></a>
## `encode_component`

```hd
pub fn encode_component(text: string, component: UrlComponent) -> string
```

Percent-encodes UTF-8 text for the required URI component.
See [std-url.component.encode](spec/std/url.md#r-std-url.component.encode).

<a id="decode_component"></a>
## `decode_component`

```hd
pub fn decode_component(text: string) -> Result[string, UrlError]
```

Strictly decodes percent escapes as UTF-8; a literal plus stays a plus.
See [std-url.component.decode](spec/std/url.md#r-std-url.component.decode).

## Enums

- [`UrlComponent`](spec/std/url.md): The URI context whose permitted delimiters the text encoder retains.

Reference: [std.url](spec/std/url.md)
