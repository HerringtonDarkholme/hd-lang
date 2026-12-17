# Module `std.url_internal`

The URI and form implementation that `std.url` and `std.http` share.

## Structs

- [`ClientUrl`](#ClientUrl)

## Enums

- [`FormError`](#FormError): A typed query or form conversion failure.
- [`UrlComponent`](#UrlComponent): The URI context whose permitted delimiters the text encoder retains.

## Traits

- [`UrlWire`](#UrlWire)

## Functions

- [`message_form_encode`](#message_form_encode)
- [`message_form_decode`](#message_form_decode)
- [`message_form_parse`](#message_form_parse)
- [`url_encode_component`](#url_encode_component)
- [`url_prepare_path`](#url_prepare_path)
- [`url_decode_component`](#url_decode_component)
- [`url_host_valid`](#url_host_valid)
- [`url_ipv6`](#url_ipv6)
- [`url_ipv4`](#url_ipv4)
- [`client_url_parts`](#client_url_parts)
- [`redirect_url`](#redirect_url)
- [`url_invalid_message`](#url_invalid_message)

<a id="FormError"></a>
## `FormError`

```hd
pub enum FormError:
    Unsupported(field: string)
    Missing(field: string)
    Invalid(field: string, text: string)
```

A typed query or form conversion failure.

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

<a id="UrlComponent"></a>
## `UrlComponent`

```hd
pub enum UrlComponent:
    Path
    PathSegment
    Query
    Fragment
```

The URI context whose permitted delimiters the text encoder retains.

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

<a id="UrlWire"></a>
## `UrlWire`

```hd
pub trait UrlWire:
    fn escaped_path(&self) -> string
    fn form_error(&self) -> FormError?
    fn has_user_info(&self) -> bool
```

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

