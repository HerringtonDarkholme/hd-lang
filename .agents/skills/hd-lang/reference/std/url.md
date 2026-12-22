# Module `std.url`

Parse, build and compare URLs, and percent-encode text for them.

Use it to take an address apart (host, path, query), to resolve a link
against a base, or to build a URL from pieces without gluing strings.
`Url::parse` reads text into a `std.url.Url`, and `Display` writes it back. Use
`std.url.encode_component` and `std.url.decode_component` for text that goes inside a URL,
so spaces and symbols are escaped for the part they are in. A `Url` is a
value: the fields are plain data you can read, and changing the path or
query is done with its methods.

Most programs only need `std.url.Url.parse` and the fields of the result. Use
`std.url.Url.resolve` for relative links and `std.url.encode_component` for user text.

## Examples

```hd
use std.url.Url

url := Url::parse("https://example.com:8080/a/b?x=1&y=two#top").unwrap()
assert_equal(url.host, .Some("example.com"))
assert_equal(url.port, .Some(8080))
assert_equal(url.path, "/a/b")
assert_equal(url.param("y"), .Some("two"))
assert_equal(url.fragment, .Some("top"))
assert_equal("$url", "https://example.com:8080/a/b?x=1&y=two#top")
```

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

A parsed URL, or relative reference: scheme, host, port, path, query and
fragment.

The fields are plain values: `scheme`, `host` and `port` can be missing,
`path` is decoded, `query` is a list of decoded name and value pairs, and
`fragment` is the part after `#`. Writing a `Url` with `Display` gives the
escaped text. Read pairs with `std.url.Url.param` or a typed struct with `std.url.Url.query_as`, and
change the URL with `std.url.Url.push_segment`, `std.url.Url.add_param` and `std.url.Url.set_query_as`.

### Examples

```hd
use std.url.Url

let mut url = Url::parse("https://example.com/docs").unwrap()
url.push_segment("my file.txt")
url.add_param("page", 2)
assert_equal("$url", "https://example.com/docs/my%20file.txt?page=2")
```

### `Url.parse`

```hd
pub fn parse(text: string) -> Result[Url, UrlError]
```

Reads `text` as a URL or relative reference.

It accepts an absolute URL such as `https://host/path`, and a relative
reference such as `/a/b` or `../c`. A relative reference has no scheme
or host; use `std.url.Url.resolve` to join it to a base.

#### Errors

Returns `.Invalid(text)` when the text is not a URL, and
`.InvalidEncoding` for a bad `%` escape.

#### Examples

```hd
use std.url.Url

url := Url::parse("https://example.com/a?b=c").unwrap()
assert_equal(url.scheme, .Some("https"))
assert_equal(url.path, "/a")
relative := Url::parse("../x").unwrap()
assert_equal(relative.host, .None)
```

### `Url.resolve`

```hd
pub fn resolve(&self, reference: string) -> Result[Url, UrlError]
```

Resolves `reference` against this URL, as a browser resolves a link.

Use it to follow a redirect or a link in a page:
`base.resolve("../next")`. An absolute reference replaces the base, and
`.` and `..` segments are removed.

#### Errors

Returns a `std.url.UrlError` when `reference` is not a valid URL reference.

#### Examples

```hd
use std.url.Url

base := Url::parse("https://example.com/a/b/c").unwrap()
assert_equal("${base.resolve("../d").unwrap()}", "https://example.com/a/d")
assert_equal("${base.resolve("/root").unwrap()}", "https://example.com/root")
assert_equal("${base.resolve("https://other.test/").unwrap()}", "https://other.test/")
```

### `Url.push_segment`

```hd
pub fn push_segment(&mut self, text: string) -> void
```

Adds `text` as one more path segment, escaping it.

A `/` inside `text` is escaped, so it stays one segment, and `.` and
`..` are kept as literal names. Use it to build a path from user input
safely.

#### Examples

```hd
use std.url.Url

let mut url = Url::parse("https://example.com/files").unwrap()
url.push_segment("a/b")
assert_equal("$url", "https://example.com/files/a%2Fb")
```

### `Url.path_segments`

```hd
pub fn path_segments(&self) -> List[string]
```

Returns the decoded segments of the path, keeping empty ones.

An escaped slash stays inside its segment, which is why this is safer
than splitting `path` on `/`.

#### Examples

```hd
use std.url.Url

url := Url::parse("https://example.com/a/b%2Fc/").unwrap()
assert_equal(url.path_segments(), ["a", "b/c", ""])
```

### `Url.query_as`

```hd
pub fn query_as[T < Deserialize](&self) -> Result[T, FormError]
```

Reads the query pairs into a `T`.

Use a struct that derives `std.encoding.Deserialize`; its fields are read from the pairs by
name.

#### Errors

Returns a `std.http.FormError` when a pair is missing or does not fit its field.

#### Examples

```hd
use std.encoding.Deserialize
use std.url.Url

@derive(Deserialize, Debug, Eq)
struct Search:
    q: string
    page: u32 = 1

url := Url::parse("https://example.com/search?q=tea&page=3").unwrap()
assert_equal(url.query_as::[Search](), .Ok(Search { q: "tea", page: 3 }))
assert(Url::parse("https://example.com/search?page=3").unwrap().query_as::[Search]().is_err())
```

### `Url.set_query_as`

```hd
pub fn set_query_as[T < Serialize](&mut self, value: T) -> void
```

Replaces the query with the pairs of `value`.

Use a struct that derives `std.encoding.Serialize`; its fields become the pairs.

#### Examples

```hd
use std.encoding.Serialize
use std.url.Url

@derive(Serialize)
struct Search:
    q: string
    page: u32

let mut url = Url::parse("https://example.com/search?old=1").unwrap()
url.set_query_as(Search { q: "green tea", page: 1 })
assert_equal(url.to_string(), "https://example.com/search?q=green%20tea&page=1")
```

### `Url.param`

```hd
pub fn param(&self, name: string) -> string?
```

Returns the first query value named `name`, or `.None`.

Use it for a single value. For several, read `query` or use `std.url.Url.query_as`.

#### Examples

```hd
use std.url.Url

url := Url::parse("https://example.com/?a=1&a=2&b=x").unwrap()
assert_equal(url.param("a"), .Some("1"))
assert_equal(url.param("c"), .None)
```

### `Url.add_param`

```hd
pub fn add_param[T < Display](&mut self, name: string, value: T) -> void
```

Adds a query pair, writing `value` as text.

The pair goes after the existing ones, and escaping happens when the URL
is written.

#### Examples

```hd
use std.url.Url

let mut url = Url::parse("https://example.com/search").unwrap()
url.add_param("q", "a b")
url.add_param("page", 3)
assert_equal("$url", "https://example.com/search?q=a%20b&page=3")
```

- `impl UrlWire for Url`
- `impl Display for Url`
- `impl Debug for Url` (derived)
- `impl Eq for Url` (derived)

## `UrlError`

```hd
@error
pub enum UrlError:
    @error("${url_invalid_message(&text)}")
    Invalid(text: string)
    @error("relative URL without a base: ${text}")
    RelativeWithoutBase(text: string)
    @error("invalid URL encoding at byte ${offset}")
    InvalidEncoding(text: string, offset: usize)
```

Why text could not be read as a URL.

`Invalid` carries the text that did not parse, `RelativeWithoutBase` means a
relative reference had nothing to resolve against, and `InvalidEncoding`
gives the byte offset of a bad `%` escape.

### Examples

```hd
use std.url.{Url, UrlError}

assert(Url::parse("http://[::1").is_err())
assert_equal(Url::parse("/just/a/path").is_ok(), true)
```

- `impl Display for UrlError`
- `impl Error for UrlError`
- `impl Debug for UrlError` (derived)
- `impl Eq for UrlError` (derived)

## `UrlComponent`

```hd
pub enum UrlComponent:
    Path
    PathSegment
    Query
    Fragment
```

The part of a URL that text is being encoded for.

Each part allows different characters unescaped. `Path` keeps `/`,
`PathSegment` escapes it, `Query` escapes everything except letters, digits
and `-._~`, and `Fragment` also keeps `?`. Pass one to `encode_component`.

### Examples

```hd
use std.url.{UrlComponent, encode_component}

assert_equal(encode_component("a/b?c", UrlComponent.Path), "a/b%3Fc")
assert_equal(encode_component("a/b?c", UrlComponent.Fragment), "a/b?c")
```

- `impl Debug for UrlComponent` (derived)
- `impl Eq for UrlComponent` (derived)

## `encode_component`

```hd
pub fn encode_component(text: string, component: UrlComponent) -> string
```

Percent-encodes `text` so it is safe inside one part of a URL.

Pick the part with `component`: `.Path`, `.PathSegment` (also escapes `/`),
`.Query` or `.Fragment`. Letters, digits and `-._~` are left alone; every
other byte becomes `%XX`. Use it for user text that goes into a URL you
build by hand.

### Examples

```hd
use std.url.encode_component

assert_equal(encode_component("a b&c", .Query), "a%20b%26c")
assert_equal(encode_component("dir/file", .PathSegment), "dir%2Ffile")
assert_equal(encode_component("dir/file", .Path), "dir/file")
```

## `decode_component`

```hd
pub fn decode_component(text: string) -> Result[string, UrlError]
```

Decodes `%XX` escapes in `text` as UTF-8.

A plus sign stays a plus sign; only form data uses it for a space.

### Errors

Returns `.InvalidEncoding` when an escape is malformed or the bytes are not
valid UTF-8.

### Examples

```hd
use std.url.{UrlError, decode_component}

assert_equal(decode_component("a%20b+c"), .Ok("a b+c"))
assert(decode_component("%zz").is_err())
```
