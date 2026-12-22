# URL References

`std.url` parses and resolves URI references independently of their transport.

## Parsed URLs

```hd complete
use std.url.{Url, UrlError}

fn decoded_path(text: string) -> Result[string, UrlError]:
    Url::parse(text).map(fn(url): url.path)
```

1. r[std-url.parsed-url.declaration] `std.url.Url` is a value with these public fields and private query and authority metadata.

| Field | Type | Meaning |
| --- | --- | --- |
| `scheme` | `string?` | Scheme when present |
| `host` | `string?` | Authority host when present, including IP-literal brackets |
| `port` | `u16?` | Explicit port when present |
| `path` | `string` | Percent-decoded path |
| `raw_path` | `string` | Encoded path, preserving encoded separators |
| `query` | `List[(string, string)]` | Decoded query pairs in order |
| `fragment` | `string?` | Decoded fragment when present |

2. r[std-url.parsed-url.parse] `Url::parse(text: string) -> Result[Url, UrlError]` parses absolute and relative RFC 3986 URI references.
3. r[std-url.parsed-url.relative] A reference without a scheme or authority has `None` for the corresponding field.
4. r[std-url.parsed-url.invalid] Malformed syntax, non-ASCII hosts or invalid ports return `UrlError.Invalid` with the original text.
5. r[std-url.parsed-url.user-info] Parsing preserves authority user-info for Display; sending an HTTP request still rejects user-info.
6. r[std-url.parsed-url.controls] A literal ASCII control character, space or DEL in the input makes the URL invalid.
7. r[std-url.parsed-url.scheme-host-case] Parsing lowercases ASCII letters in the scheme and host.
8. r[std-url.parsed-url.port] A nonempty explicit port must be decimal text within the `u16` range; an absent or empty port becomes `None`.
9. r[std-url.parsed-url.path] Parsing percent-decodes the path as UTF-8 without interpreting encoded `/` or `?` as component separators.
10. r[std-url.parsed-url.query] Parsing splits nonempty query parts at `&` and their first `=`, retaining pair order and repeated names.
11. r[std-url.parsed-url.query-empty-value] A query part without `=` has an empty value.
12. r[std-url.parsed-url.query-decode] Query names and values percent-decode UTF-8 and interpret `+` as space.
13. r[std-url.parsed-url.fragment] Parsing percent-decodes the fragment as UTF-8, retaining an explicit empty fragment as `Some("")`.
14. r[std-url.parsed-url.invalid-escape] Invalid percent escapes or invalid decoded UTF-8 in the path, query or fragment return `UrlError.InvalidEncoding(text, offset)`, naming the original input byte offset.
15. r[std-url.parsed-url.raw-path] Display retains `raw_path` when it is a valid encoded path whose decoded value equals `path`.
16. r[std-url.parsed-url.changed-path] Otherwise Display percent-encodes the public path as UTF-8, preserving RFC 3986 path characters and escaping literal `%` and `?`.
17. r[std-url.parsed-url.raw-path-unicode] Literal non-ASCII path bytes are percent-encoded without changing existing valid escapes.
18. r[std-url.parsed-url.display-query] Display writes nonempty query pairs as encoded `name=value` parts joined by `&`, encoding each component's UTF-8 bytes separately.
19. r[std-url.parsed-url.display-fragment] Display writes a present fragment after `#`, percent-encoding its UTF-8 bytes while retaining permitted fragment characters.
20. r[std-url.parsed-url.empty-query] Parsing an explicit empty query retains a private presence bit, so an empty public list can still display a trailing `?`.
21. r[std-url.parsed-url.nonempty-query] A nonempty public query list overrides that presence bit in Display.
22. r[std-url.parsed-url.param] `param(&self, name: string) -> string?` returns the first value whose name equals `name`, or `None` when absent.
23. r[std-url.parsed-url.add-param] `add_param[T < Display](&mut self, name: string, value: T) -> void` appends the name and the value's Display text as decoded data.
24. r[std-url.parsed-url.add-param-empty-query] `add_param` clears the earlier empty-query presence bit.
25. r[std-url.parsed-url.resolve] `resolve(&self, reference: string) -> Result[Url, UrlError]` resolves a reference by RFC 3986 section 5, preserving encoded path separators and query presence.
26. r[std-url.parsed-url.traits] `Url` implements `Display`, structural `Eq` and `Debug`.

27. r[std-url.parsed-url.path-plus] A literal `+` in a path remains `+`.
28. r[std-url.parsed-url.no-default-scheme] Parsing does not supply a scheme or authority for a relative reference.
29. r[std-url.parsed-url.display-reference] Display emits a present scheme followed by `:`, a present authority preceded by `//`, then path, query and fragment.

> **Why.** URI references are independent of HTTP, and decoding must retain encoded separator identity through `raw_path`.

## Component Encoding

```hd complete
use std.url.{UrlComponent, UrlError, encode_component, decode_component}

fn route_segment(name: string) -> string:
    encode_component(name, .PathSegment)

fn read_component(text: string) -> Result[string, UrlError]:
    decode_component(text)
```

1. r[std-url.component.kind] `std.url` exports `UrlComponent` with variants `Path`, `PathSegment`, `Query`, and `Fragment`, implementing `Eq` and `Debug`.
2. r[std-url.component.encode] `std.url.encode_component(text: string, component: UrlComponent) -> string` percent-encodes the UTF-8 bytes of text for the required component.
3. r[std-url.component.unreserved] Every component retains ASCII letters, digits, `-`, `.`, `_`, and `~` unchanged.
4. r[std-url.component.segment-query] `PathSegment` and `Query` encode every other byte; `Query` represents one name or value, not a complete query string.
5. r[std-url.component.path-delimiters] `Path` also retains `!`, `$`, `&`, `'`, `(`, `)`, `*`, `+`, `,`, `;`, `=`, `/`, `:`, and `@`.
6. r[std-url.component.fragment-delimiters] `Fragment` retains the same bytes as `Path`, and also `?`.
7. r[std-url.component.escape] Each encoded byte becomes `%` followed by two uppercase hexadecimal digits; literal `%` is encoded even before valid hexadecimal digits.
8. r[std-url.component.decode] `std.url.decode_component(text: string) -> Result[string, UrlError]` strictly decodes percent escapes as UTF-8, returning the resulting text in `Ok`.
9. r[std-url.component.decode-plus] Decoding retains a literal `+` unchanged and decodes escaped delimiters and NUL as data.
10. r[std-url.component.error-offset] Invalid or incomplete escapes and invalid decoded UTF-8 return `UrlError.InvalidEncoding(text, offset)`, with the original input and its offending byte offset.
11. r[std-url.component.pure] Both functions are pure, need no requirement, and neither parse a URL nor normalize a path.
12. r[std-url.component.linear] Encoding and decoding take time linear in the input byte length and do no work when unused.

> **Why.** The required component prevents a path segment from introducing `/`, while strict decoding keeps data separate from form decoding's `+` rule.

## Typed Queries

Typed query values use the [shared query and form codec](http.md#typed-query-and-form-values) and its `std.http.FormError`.

```hd complete
use std.encoding.Deserialize
use std.url.Url

@derive(Deserialize)
struct Search:
    q: string

fn term() -> string:
    url := Url::parse("https://example.com/?q=tea").unwrap()
    url.query_as::[Search]().unwrap().q
```

1. r[std-url.form-codec.query-reader] `Url.query_as[T < Deserialize](&self) -> Result[T, FormError]` decodes its query pairs into `T`.
2. r[std-url.form-codec.query-writer] `Url.set_query_as[T < Serialize](&mut self, value: T) -> void` replaces the query using the same serde codec.
3. r[std-url.form-codec.query-write-order] Writing retains member declaration order and list or tuple item order as decoded query pairs.
4. r[std-url.form-codec.query-write-absence] Writing an absent optional value emits no pair.
5. r[std-url.form-codec.query-write-empty] Every query write clears the explicit empty-query presence bit.
6. r[std-url.form-codec.query-write-error] A failed query write retains a private `FormError`, which later `query_as` returns directly.
7. r[std-url.form-codec.query-replacement] A successful `set_query_as` replaces the query and clears its pending preparation error.
8. r[std-url.form-codec.query-append-error] `add_param` does not clear a pending query preparation error.
9. r[std-url.form-codec.query-resolve-inherit] Resolution retains a pending query error exactly when RFC 3986 inherits the base query, including empty and fragment-only references.
10. r[std-url.form-codec.query-resolve-replace] A reference replacing the query clears its pending error, including an explicit query, new path, authority or scheme.

## URL Errors

```hd complete
use std.url.Url

fn malformed_host() -> bool:
    Url::parse("http://[::1").is_err()
```

1. r[std-url.url-error.declaration] `UrlError` is an error enum with `Invalid(text: string)`, `RelativeWithoutBase(text: string)` and `InvalidEncoding(text: string, offset: usize)`.
2. r[std-url.url-error.display-invalid-text] `UrlError.Invalid(text)` normally displays `invalid URL: TEXT`.
3. r[std-url.url-error.display-relative] `UrlError.RelativeWithoutBase(text)` displays `relative URL without a base: TEXT`.
4. r[std-url.url-error.traits] `UrlError` implements structural `Eq` and `Debug`.
5. r[std-url.url-error.display-user-info] For user-info input, the Invalid error omits credentials from Display and recommends using the Authorization header.
6. r[std-url.url-error.encoding-display] `InvalidEncoding(text, offset)` displays `invalid URL encoding at byte OFFSET`.


## Path Segments

```hd complete
use std.url.Url

fn append(target: &mut Url, name: string) -> List[string]:
    target.push_segment(name)
    target.path_segments()
```

1. r[std-url.segment.push] `Url.push_segment(&mut self, text: string) -> void` appends one decoded segment, encoding it with `PathSegment`.
2. r[std-url.segment.dot-data] Dot-only segments `.` and `..` are written as `%2E` and `%2E%2E`, so resolution retains them as data.
3. r[std-url.segment.effective-path] Both segment helpers use the effective escaped path selected by Display, including its fallback after public field edits.
4. r[std-url.segment.separator] Appending adds one `/` before the segment unless the existing path is empty or exactly `/`.
5. r[std-url.segment.authority-root] Appending to an empty path with an authority first adds `/`.
6. r[std-url.segment.preserve-empty] Appending preserves existing trailing empty segments except the root `/`, so `/a/` plus `b` becomes `/a//b`.
7. r[std-url.segment.synchronize] Appending updates both `path` and `raw_path`, leaving scheme, authority, query and fragment unchanged.
8. r[std-url.segment.list] `Url.path_segments(&self) -> List[string]` splits the effective escaped path on literal `/` before decoding each segment.
9. r[std-url.segment.leading-root] Segment listing removes exactly one leading root separator, so `/a%2Fb/c` gives `["a/b", "c"]`.
10. r[std-url.segment.empty] An empty path gives `[]`, and the root `/` gives `[""]`.
11. r[std-url.segment.list-empty] Segment listing retains every other empty segment, including trailing empties.
12. r[std-url.segment.pure-linear] Both helpers are pure, need no requirement, and take time linear in the path and segment byte lengths.

> **Why.** Splitting before decoding retains encoded separator identity, while lossless empty segments and escaped dots prevent accidental navigation.
