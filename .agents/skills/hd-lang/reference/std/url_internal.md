# Module `std.url_internal`

The URI and form implementation that `std.url` and `std.http` share.

<a id="ClientUrl"></a>
## `ClientUrl`

```hd
pub struct ClientUrl:
    pub scheme: string?
    pub authority: string?
    pub path: string
    pub query: string?
    pub fragment: string?
```

<a id="FormError"></a>
## `FormError`

```hd
@error
pub enum FormError:
    @error("field ${field} has no form encoding")
    Unsupported(field: string)
    @error("missing field ${field}")
    Missing(field: string)
    @error("field ${field}: cannot read ${text}")
    Invalid(field: string, text: string)
```

Why query or form data could not be turned into a typed value, or the reverse.

`Missing` names a field with no pair, `Invalid` gives the field and the text
that did not fit its type, and `Unsupported` means a field has a type that has
no form encoding, such as a nested list. It is returned by `Url.query_as`,
`Request.query_as` and `Request.form`.


<a id="UrlComponent"></a>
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

<a id="UrlWire"></a>
## `UrlWire`

```hd
pub trait UrlWire:
    fn escaped_path(&self) -> string
    fn form_error(&self) -> FormError?
    fn has_user_info(&self) -> bool
```

<h3 id="UrlWire.escaped_path"><code>fn escaped_path(&amp;self) -&gt; string</code></h3>

<h3 id="UrlWire.form_error"><code>fn form_error(&amp;self) -&gt; FormError?</code></h3>

<h3 id="UrlWire.has_user_info"><code>fn has_user_info(&amp;self) -&gt; bool</code></h3>

<a id="message_form_encode"></a>
## `message_form_encode`

```hd
pub fn message_form_encode[T < Serialize](value: T) -> Result[List[(string, string)], FormError]
```

<a id="message_form_decode"></a>
## `message_form_decode`

```hd
pub fn message_form_decode[T < Deserialize](pairs: &List[(string, string)]) -> Result[T, FormError]
```

<a id="message_form_parse"></a>
## `message_form_parse`

```hd
pub fn message_form_parse(text: &string) -> Result[List[(string, string)], FormError]
```

<a id="url_encode_component"></a>
## `url_encode_component`

```hd
pub fn url_encode_component(text: &string, component: UrlComponent) -> string
```

<a id="url_prepare_path"></a>
## `url_prepare_path`

```hd
pub fn url_prepare_path(text: &string) -> string?
```

<a id="url_decode_component"></a>
## `url_decode_component`

```hd
pub fn url_decode_component(text: &string, plus: bool) -> Result[string, usize]
```

<a id="url_host_valid"></a>
## `url_host_valid`

```hd
pub fn url_host_valid(host: &string) -> bool
```

<a id="url_ipv6"></a>
## `url_ipv6`

```hd
pub fn url_ipv6(address: &string) -> bool
```

<a id="url_ipv4"></a>
## `url_ipv4`

```hd
pub fn url_ipv4(text: &string) -> bool
```

<a id="client_url_parts"></a>
## `client_url_parts`

```hd
pub fn client_url_parts(url: string) -> ClientUrl
```

<a id="redirect_url"></a>
## `redirect_url`

```hd
pub fn redirect_url(base: string, location: string) -> string
```

<a id="url_invalid_message"></a>
## `url_invalid_message`

```hd
pub fn url_invalid_message(text: &string) -> string
```

