# Module `std.url`

URI references (RFC 3986): parsing, components, and percent-encoding.

## Structs

- [`Url`](#Url): Parsed URI reference.

## Enums

- [`UrlError`](#UrlError)
- [`UrlComponent`](spec/std/url.md): The URI context whose permitted delimiters the text encoder retains.

## Functions

- [`encode_component`](#encode_component): Percent-encodes UTF-8 text for the required URI component.
- [`decode_component`](#decode_component): Strictly decodes percent escapes as UTF-8; a literal plus stays a plus.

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

<a id="Url.parse"></a>
### `Url.parse`

```hd
pub fn parse(text: string) -> Result[Url, UrlError]
```

<a id="Url.resolve"></a>
### `Url.resolve`

```hd
pub fn resolve(&self, reference: string) -> Result[Url, UrlError]
```

<a id="Url.push_segment"></a>
### `Url.push_segment`

```hd
pub fn push_segment(&mut self, text: string) -> void
```

Appends one decoded path segment, preserving existing empty segments.
See [std-url.segment.push](spec/std/url.md#r-std-url.segment.push).

<a id="Url.path_segments"></a>
### `Url.path_segments`

```hd
pub fn path_segments(&self) -> List[string]
```

Splits the encoded path before decoding, retaining empty segments.
See [std-url.segment.list](spec/std/url.md#r-std-url.segment.list).

<a id="Url.query_as"></a>
### `Url.query_as`

```hd
pub fn query_as[T < Deserialize](&self) -> Result[T, FormError]
```

<a id="Url.set_query_as"></a>
### `Url.set_query_as`

```hd
pub fn set_query_as[T < Serialize](&mut self, value: T) -> void
```

<a id="Url.param"></a>
### `Url.param`

```hd
pub fn param(&self, name: string) -> string?
```

<a id="Url.add_param"></a>
### `Url.add_param`

```hd
pub fn add_param[T < Display](&mut self, name: string, value: T) -> void
```

Reference: [std.url](spec/std/url.md)
