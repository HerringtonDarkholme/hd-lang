# Module `std.http`

HTTP: the host capability `Http`, `get!`, `Request`, `Response`, and the test provider `ScriptedHttp`.

- [`HttpStatus`](#HttpStatus): A standard HTTP status or another numeric code.
- [`HeaderName`](#HeaderName): A header name; equality and hashing use its lowercase wire name.
- [`HeaderError`](#HeaderError)
- [`Body`](#Body): A shared read-once message body.
- [`BodyError`](#BodyError): A typed message-body read failure.
- [`Headers`](#Headers): Ordered header pairs.
- [`MultipartPart`](#MultipartPart): One named part of a buffered multipart/form-data message.
- [`Multipart`](#Multipart): Ordered buffered multipart/form-data parts.
- [`MultipartError`](#MultipartError): Why a buffered multipart message could not be built or read.
- [`SameSite`](#SameSite): The SameSite policy of a response cookie.
- [`Cookie`](#Cookie): A response cookie.
- [`Method`](#Method): An HTTP method: a standard one, or `Other(name)`.
- [`Request`](#Request): A request used for both incoming and outgoing messages.
- [`CookieJar`](#CookieJar): Plain cookie data; time is supplied explicitly rather than read implicitly.
- [`Client`](#Client): Sends through Http with one serializable jar and one Clock read per send.
- [`Response`](#Response): A response used for both incoming and outgoing messages.
- [`HttpError`](#HttpError): Why a request failed, including transport, content-decoding and response-size failures.
- [`DnsResolver`](#DnsResolver): A validated list of literal DNS server addresses for a derived host provider.
- [`dns_servers`](#dns_servers): Validates each server as a literal IPv4 or IPv6 address.
- [`Certificate`](#Certificate): One PEM certificate that extends the host's trusted roots.
- [`Identity`](#Identity): A PEM client certificate chain and its PEM private key, for mutual TLS.
- [`HttpConfigError`](#HttpConfigError): Why a transport setting could not be constructed.
- [`Http`](#Http): The host capability to send an HTTP request and complete with the whole response.
- [`request_from_wire`](#request_from_wire): Host adapter: builds a public incoming message from its byte DTO.
- [`response_to_wire`](#response_to_wire): Host adapter: validates fields, then claims the outgoing body once.
- [`get`](#get): Sends a GET and checks its response for a 400–599 failure.
- [`post`](#post)
- [`ScriptedHttp`](#ScriptedHttp): A deterministic Http provider with queued replies and a log of received requests.
- [`WireIdentity`](#WireIdentity): A wire request's PEM certificate chain and PEM private key.
- [`WireRequest`](#WireRequest): The request bytes and transport settings exchanged with a host.
- [`WireResponse`](#WireResponse): The response bytes exchanged with a host.
- [`WireHttpError`](#WireHttpError): A host transport failure, including its typed payload.
- [`WireHttp`](#WireHttp): The host-supplied HTTP transport over wire request and response values.
- [`FormError`](spec/std/http.md): re-export of `std.url_internal.FormError`

<a id="HttpStatus"></a>
## `HttpStatus`

```hd
pub enum HttpStatus:
    Ok
    Created
    Accepted
    NoContent
    PartialContent
    MovedPermanently
    Found
    SeeOther
    NotModified
    TemporaryRedirect
    PermanentRedirect
    BadRequest
    Unauthorized
    Forbidden
    NotFound
    MethodNotAllowed
    RequestTimeout
    Conflict
    Gone
    PreconditionFailed
    ContentTooLarge
    UnsupportedMediaType
    UnprocessableContent
    TooManyRequests
    InternalServerError
    NotImplemented
    BadGateway
    ServiceUnavailable
    GatewayTimeout
    Other(code: u16)
```

A standard HTTP status or another numeric code.

<a id="HttpStatus.code"></a>
### `HttpStatus.code`

```hd
pub fn code(&self) -> u16
```

<a id="HttpStatus.from_code"></a>
### `HttpStatus.from_code`

```hd
pub fn from_code(code: u16) -> HttpStatus
```

<a id="HttpStatus.is_success"></a>
### `HttpStatus.is_success`

```hd
pub fn is_success(&self) -> bool
```

<a id="HeaderName"></a>
## `HeaderName`

```hd
pub enum HeaderName:
    Accept
    AcceptEncoding
    AcceptLanguage
    ContentDisposition
    ContentEncoding
    ContentLength
    ContentRange
    ContentType
    Range
    CacheControl
    ETag
    Expires
    IfMatch
    IfModifiedSince
    IfNoneMatch
    LastModified
    Vary
    Authorization
    Cookie
    RetryAfter
    SetCookie
    WwwAuthenticate
    AccessControlAllowCredentials
    AccessControlAllowHeaders
    AccessControlAllowMethods
    AccessControlAllowOrigin
    AccessControlMaxAge
    AccessControlRequestHeaders
    AccessControlRequestMethod
    Origin
    ContentSecurityPolicy
    StrictTransportSecurity
    XContentTypeOptions
    XFrameOptions
    Allow
    Forwarded
    Host
    Location
    Referer
    XForwardedFor
    XForwardedHost
    XForwardedProto
    Date
    Server
    UserAgent
    XRequestId
    Other(name: string)
```

A header name; equality and hashing use its lowercase wire name.

<a id="HeaderName.wire_name"></a>
### `HeaderName.wire_name`

```hd
pub fn wire_name(&self) -> string
```

<a id="HeaderError"></a>
## `HeaderError`

```hd
pub enum HeaderError:
    InvalidName(name: string)
    InvalidValue(name: string)
```

<a id="Body"></a>
## `Body`

```hd
pub struct Body:
    # private fields omitted
```

A shared read-once message body. Copying the value shares consumption.

<a id="Body.from_bytes"></a>
### `Body.from_bytes`

```hd
pub fn from_bytes(bytes: List[u8]) -> Body
```

<a id="Body.bytes"></a>
### `Body.bytes`

```hd
pub fn bytes(&self) -> Result[List[u8], BodyError]
```

<a id="Body.text"></a>
### `Body.text`

```hd
pub fn text(&self) -> Result[string, BodyError]
```

<a id="Body.json"></a>
### `Body.json`

```hd
pub fn json[T < Deserialize](&self) -> Result[T, BodyError]
```

<a id="Body.form"></a>
### `Body.form`

```hd
pub fn form[T < Deserialize](&self) -> Result[T, BodyError]
```

<a id="BodyError"></a>
## `BodyError`

```hd
pub enum BodyError:
    Used
    Json(error: JsonError)
    Form(error: FormError)
```

A typed message-body read failure.

<a id="Headers"></a>
## `Headers`

```hd
pub struct Headers:
    # private fields omitted
```

Ordered header pairs. Repeated names retain their individual values.

<a id="Headers.new"></a>
### `Headers.new`

```hd
pub fn new() -> Headers
```

<a id="Headers.get"></a>
### `Headers.get`

```hd
pub fn get(&self, name: HeaderName) -> string?
```

Joins repeated values, except Set-Cookie, whose first line is returned.

<a id="Headers.set"></a>
### `Headers.set`

```hd
pub fn set(&mut self, name: HeaderName, value: string) -> void
```

Replaces all values for this name. Wire validation happens at send.

<a id="Headers.remove"></a>
### `Headers.remove`

```hd
pub fn remove(&mut self, name: HeaderName) -> void
```

<a id="Headers.entries"></a>
### `Headers.entries`

```hd
pub fn entries(&self) -> List[(HeaderName, string)]
```

<a id="Headers.request_cookie"></a>
### `Headers.request_cookie`

```hd
pub fn request_cookie(&self, name: string) -> string?
```

The first value for this request cookie name.

<a id="Headers.request_cookies"></a>
### `Headers.request_cookies`

```hd
pub fn request_cookies(&self) -> List[(string, string)]
```

Cookie header pairs in received order, including repeated names.

<a id="Headers.set_request_cookie"></a>
### `Headers.set_request_cookie`

```hd
pub fn set_request_cookie(&mut self, name: string, value: string) -> void
```

Merges request cookies into one Cookie field, replacing this name.

<a id="Headers.response_cookies"></a>
### `Headers.response_cookies`

```hd
pub fn response_cookies(&self) -> List[Cookie]
```

Parses all Set-Cookie lines without combining them.

<a id="Headers.set_response_cookie"></a>
### `Headers.set_response_cookie`

```hd
pub fn set_response_cookie(&mut self, cookie: Cookie) -> void
```

Replaces earlier Set-Cookie lines for exactly this cookie name.

<a id="MultipartPart"></a>
## `MultipartPart`

```hd
pub struct MultipartPart:
    pub name: string
    pub filename: string? = .None
    pub headers: Headers = Headers::new()
    pub body: Body
```

One named part of a buffered multipart/form-data message.

<a id="Multipart"></a>
## `Multipart`

```hd
pub struct Multipart:
    pub parts: List[MultipartPart]
```

Ordered buffered multipart/form-data parts.

<a id="Multipart.new"></a>
### `Multipart.new`

```hd
pub fn new() -> Multipart
```

<a id="Multipart.add"></a>
### `Multipart.add`

```hd
pub fn add(mut self, part: MultipartPart) -> Multipart
```

Adds an arbitrary part without changing its headers or body.

<a id="Multipart.text"></a>
### `Multipart.text`

```hd
pub fn text(mut self, name: string, value: string) -> Multipart
```

Adds one UTF-8 text field.

<a id="Multipart.file"></a>
### `Multipart.file`

```hd
pub fn file(
    mut self,
    name: string,
    filename: string,
    content_type: string,
    bytes: List[u8],
) -> Multipart
```

Adds one in-memory file field. The caller supplies its media type.

<a id="MultipartError"></a>
## `MultipartError`

```hd
pub enum MultipartError:
    Body(error: BodyError)
    MissingContentType
    WrongContentType(value: string)
    MissingBoundary
    InvalidBoundary(value: string)
    InvalidName(name: string)
    InvalidFilename(filename: string)
    Header(error: HeaderError)
    Malformed(position: usize)
    UsedPart(name: string)
```

Why a buffered multipart message could not be built or read.

<a id="SameSite"></a>
## `SameSite`

```hd
pub enum SameSite:
    Strict
    Lax
    None
```

The SameSite policy of a response cookie.

<a id="Cookie"></a>
## `Cookie`

```hd
pub struct Cookie:
    pub name: string
    pub value: string
    pub path: string? = .Some("/")
    pub domain: string? = .None
    pub max_age: Duration? = .None
    pub expires: Timestamp? = .None
    pub secure: bool = true
    pub http_only: bool = true
    pub same_site: SameSite = .Lax
```

A response cookie. Outgoing defaults are secure; parsed defaults reflect the wire.

<a id="Cookie.expired"></a>
### `Cookie.expired`

```hd
pub fn expired(name: string) -> Cookie
```

<a id="Method"></a>
## `Method`

```hd
pub enum Method:
    Get
    Head
    Post
    Put
    Patch
    Delete
    Options
    Other(name: string)
```

An HTTP method: a standard one, or `Other(name)`.
See [std-http.types.parsed-messages](spec/std/http.md#r-std-http.types.parsed-messages).

<a id="Request"></a>
## `Request`

```hd
pub struct Request:
    pub method: Method = .Get
    pub url: Url
    pub headers: Headers = Headers::new()
    pub body: Body = Body::empty()
```

A request used for both incoming and outgoing messages.

<a id="Request.new"></a>
### `Request.new`

```hd
pub fn new(method: Method, url: Url) -> Request
```

<a id="Request.get"></a>
### `Request.get`

```hd
pub fn get(url: Url) -> Request
```

<a id="Request.post"></a>
### `Request.post`

```hd
pub fn post(url: Url) -> Request
```

<a id="Request.set_json"></a>
### `Request.set_json`

```hd
pub fn set_json[T < Serialize](mut self, value: T) -> Request
```

<a id="Request.set_text"></a>
### `Request.set_text`

```hd
pub fn set_text(mut self, text: string) -> Request
```

<a id="Request.set_bytes"></a>
### `Request.set_bytes`

```hd
pub fn set_bytes(mut self, bytes: List[u8]) -> Request
```

<a id="Request.set_form"></a>
### `Request.set_form`

```hd
pub fn set_form[T < Serialize](mut self, value: T) -> Request
```

<a id="Request.set_multipart"></a>
### `Request.set_multipart`

```hd
pub fn set_multipart(mut self, form: Multipart) -> Result[Request, MultipartError]
```

Encodes ordered multipart parts once, replacing this request's body and Content-Type.

<a id="Request.set_query_as"></a>
### `Request.set_query_as`

```hd
pub fn set_query_as[T < Serialize](mut self, value: T) -> Request
```

<a id="Request.set_header"></a>
### `Request.set_header`

```hd
pub fn set_header(mut self, name: HeaderName, value: string) -> Request
```

<a id="Request.set_cookie"></a>
### `Request.set_cookie`

```hd
pub fn set_cookie(mut self, name: string, value: string) -> Request
```

<a id="Request.json"></a>
### `Request.json`

```hd
pub fn json[T < Deserialize](&self) -> Result[T, BodyError]
```

<a id="Request.text"></a>
### `Request.text`

```hd
pub fn text(&self) -> Result[string, BodyError]
```

<a id="Request.bytes"></a>
### `Request.bytes`

```hd
pub fn bytes(&self) -> Result[List[u8], BodyError]
```

<a id="Request.form"></a>
### `Request.form`

```hd
pub fn form[T < Deserialize](&self) -> Result[T, BodyError]
```

<a id="Request.multipart"></a>
### `Request.multipart`

```hd
pub fn multipart(&self) -> Result[Multipart, MultipartError]
```

Claims this request body and parses its multipart/form-data parts.

<a id="Request.query_as"></a>
### `Request.query_as`

```hd
pub fn query_as[T < Deserialize](&self) -> Result[T, FormError]
```

<a id="Request.header"></a>
### `Request.header`

```hd
pub fn header(&self, name: HeaderName) -> string?
```

<a id="Request.cookie"></a>
### `Request.cookie`

```hd
pub fn cookie(&self, name: string) -> string?
```

<a id="Request.send"></a>
### `Request.send`

```hd
pub fn send!(&self, redirects: usize = 10) -> Result[Response, HttpError] $ Http
```

<a id="CookieJar"></a>
## `CookieJar`

```hd
pub struct CookieJar:
    # private fields omitted
```

Plain cookie data; time is supplied explicitly rather than read implicitly.

<a id="CookieJar.new"></a>
### `CookieJar.new`

```hd
pub fn new() -> CookieJar
```

<a id="CookieJar.cookies_for"></a>
### `CookieJar.cookies_for`

```hd
pub fn cookies_for(&self, url: &Url, now: Timestamp) -> List[(string, string)]
```

<a id="CookieJar.store"></a>
### `CookieJar.store`

```hd
pub fn store(&mut self, url: &Url, response: &Response, now: Timestamp) -> void
```

<a id="CookieJar.clear_expired"></a>
### `CookieJar.clear_expired`

```hd
pub fn clear_expired(&mut self, now: Timestamp) -> void
```

<a id="Client"></a>
## `Client`

```hd
pub struct Client:
    pub jar: CookieJar = CookieJar::new()
```

Sends through Http with one serializable jar and one Clock read per send.

<a id="Client.new"></a>
### `Client.new`

```hd
pub fn new() -> Client
```

<a id="Client.with_jar"></a>
### `Client.with_jar`

```hd
pub fn with_jar(jar: CookieJar) -> Client
```

<a id="Client.send"></a>
### `Client.send`

```hd
pub fn send!(
    &mut self,
    request: &Request,
    redirects: usize = 10,
) -> Result[Response, HttpError] $ Http + Clock
```

<a id="Response"></a>
## `Response`

```hd
pub struct Response:
    pub status: HttpStatus = .Ok
    pub headers: Headers = Headers::new()
    pub body: Body = Body::empty()
    pub url: Url? = .None
```

A response used for both incoming and outgoing messages.

<a id="Response.status"></a>
### `Response.status`

```hd
pub fn status(code: HttpStatus) -> Response
```

<a id="Response.set_json"></a>
### `Response.set_json`

```hd
pub fn set_json[T < Serialize](mut self, value: T) -> Response
```

<a id="Response.set_text"></a>
### `Response.set_text`

```hd
pub fn set_text(mut self, text: string) -> Response
```

<a id="Response.set_bytes"></a>
### `Response.set_bytes`

```hd
pub fn set_bytes(mut self, bytes: List[u8]) -> Response
```

<a id="Response.set_header"></a>
### `Response.set_header`

```hd
pub fn set_header(mut self, name: HeaderName, value: string) -> Response
```

<a id="Response.set_cookie"></a>
### `Response.set_cookie`

```hd
pub fn set_cookie(mut self, cookie: Cookie) -> Response
```

<a id="Response.json"></a>
### `Response.json`

```hd
pub fn json[T < Deserialize](&self) -> Result[T, BodyError]
```

<a id="Response.text"></a>
### `Response.text`

```hd
pub fn text(&self) -> Result[string, BodyError]
```

<a id="Response.bytes"></a>
### `Response.bytes`

```hd
pub fn bytes(&self) -> Result[List[u8], BodyError]
```

<a id="Response.header"></a>
### `Response.header`

```hd
pub fn header(&self, name: HeaderName) -> string?
```

<a id="Response.cookies"></a>
### `Response.cookies`

```hd
pub fn cookies(&self) -> List[Cookie]
```

<a id="Response.ok"></a>
### `Response.ok`

```hd
pub fn ok(&self) -> Result[Response, HttpError]
```

<a id="HttpError"></a>
## `HttpError`

```hd
pub enum HttpError:
    NotGranted(host: string)
    InvalidUrl(url: string)
    Dns(host: string)
    Connect(message: string)
    Tls(message: string)
    Timeout
    TooManyRedirects(url: string)
    Other(message: string)
    Status(response: Response)
    InvalidHeader(name: string)
    Body(error: BodyError)
    InvalidContentEncoding(encoding: string)
    OutputTooLarge
    UnsupportedSetting(name: string)
```

Why a request failed, including transport, content-decoding and response-size failures.
See [std-http.error.decl-unsupported-setting](spec/std/http.md#r-std-http.error.decl-unsupported-setting).

<a id="HttpError.is_transient"></a>
### `HttpError.is_transient`

```hd
pub fn is_transient(&self) -> bool
```

Whether a timeout, connection failure or retryable status may succeed on retry.
See [std-http.error.transient-borrowed](spec/std/http.md#r-std-http.error.transient-borrowed).

<a id="DnsResolver"></a>
## `DnsResolver`

```hd
pub struct DnsResolver:
    # private fields omitted
```

A validated list of literal DNS server addresses for a derived host provider.
See [std-http.settings.dns-servers](spec/std/http.md#r-std-http.settings.dns-servers).

<a id="dns_servers"></a>
## `dns_servers`

```hd
pub fn dns_servers(servers: List[string]) -> Result[DnsResolver, HttpConfigError]
```

Validates each server as a literal IPv4 or IPv6 address.
See [std-http.settings.dns-servers](spec/std/http.md#r-std-http.settings.dns-servers).

<a id="Certificate"></a>
## `Certificate`

```hd
pub struct Certificate:
    # private fields omitted
```

One PEM certificate that extends the host's trusted roots.
See [std-http.settings.certificate](spec/std/http.md#r-std-http.settings.certificate).

<a id="Certificate.from_pem"></a>
### `Certificate.from_pem`

```hd
pub fn from_pem(pem: string) -> Result[Certificate, HttpConfigError]
```

Checks that the text is exactly one PEM `CERTIFICATE` block.
See [std-http.settings.certificate](spec/std/http.md#r-std-http.settings.certificate).

<a id="Identity"></a>
## `Identity`

```hd
pub struct Identity:
    # private fields omitted
```

A PEM client certificate chain and its PEM private key, for mutual TLS.
See [std-http.settings.identity](spec/std/http.md#r-std-http.settings.identity).

<a id="Identity.from_pem"></a>
### `Identity.from_pem`

```hd
pub fn from_pem(
    certificate_chain: string,
    private_key: string,
) -> Result[Identity, HttpConfigError]
```

Checks a PEM certificate chain and one PEM private key.
See [std-http.settings.identity](spec/std/http.md#r-std-http.settings.identity).

<a id="HttpConfigError"></a>
## `HttpConfigError`

```hd
pub enum HttpConfigError:
    InvalidDnsServer(server: string)
    InvalidCertificate
    InvalidIdentity
```

Why a transport setting could not be constructed.
See [std-http.settings.config-error](spec/std/http.md#r-std-http.settings.config-error).

<a id="Http"></a>
## `Http`

```hd
pub trait Http:
    fn send!(&mut self, request: &Request, redirects: usize) -> Result[Response, HttpError]
    fn resolver(&self, _resolver: DnsResolver) -> *mut dyn Http
    fn tls(&self, roots: List[Certificate] = [], identity: Identity? = .None) -> *mut dyn Http
    fn connect_timeout(&self, _limit: Duration) -> *mut dyn Http
    fn tls_handshake_timeout(&self, _limit: Duration) -> *mut dyn Http
    fn response_header_timeout(&self, _limit: Duration) -> *mut dyn Http
    fn body_read_timeout(&self, _limit: Duration) -> *mut dyn Http
```

The host capability to send an HTTP request and complete with the whole response.
See [std-http.trait.decl-borrowed-request](spec/std/http.md#r-std-http.trait.decl-borrowed-request).

<a id="Http.resolver"></a>
### `Http.resolver`

```hd
fn resolver(&self, _resolver: DnsResolver) -> *mut dyn Http
```

A new provider that resolves host names with these DNS servers.
See [std-http.settings.resolver](spec/std/http.md#r-std-http.settings.resolver).

<a id="Http.tls"></a>
### `Http.tls`

```hd
fn tls(&self, roots: List[Certificate] = [], identity: Identity? = .None) -> *mut dyn Http
```

A new provider whose TLS adds these trusted roots and presents this client identity.
See [std-http.settings.tls.extend](spec/std/http.md#r-std-http.settings.tls.extend).

<a id="Http.connect_timeout"></a>
### `Http.connect_timeout`

```hd
fn connect_timeout(&self, _limit: Duration) -> *mut dyn Http
```

A new provider that bounds DNS lookup and TCP connection on each redirect hop.
See [std-http.settings.phase-timeouts](spec/std/http.md#r-std-http.settings.phase-timeouts).

<a id="Http.tls_handshake_timeout"></a>
### `Http.tls_handshake_timeout`

```hd
fn tls_handshake_timeout(&self, _limit: Duration) -> *mut dyn Http
```

A new provider that bounds the TLS handshake on each HTTPS redirect hop.
See [std-http.settings.phase-timeouts](spec/std/http.md#r-std-http.settings.phase-timeouts).

<a id="Http.response_header_timeout"></a>
### `Http.response_header_timeout`

```hd
fn response_header_timeout(&self, _limit: Duration) -> *mut dyn Http
```

A new provider that bounds the wait for complete response headers on each redirect hop.
See [std-http.settings.phase-timeouts](spec/std/http.md#r-std-http.settings.phase-timeouts).

<a id="Http.body_read_timeout"></a>
### `Http.body_read_timeout`

```hd
fn body_read_timeout(&self, _limit: Duration) -> *mut dyn Http
```

A new provider that bounds reading the whole response body on each redirect hop.
See [std-http.settings.phase-timeouts](spec/std/http.md#r-std-http.settings.phase-timeouts).

<a id="request_from_wire"></a>
## `request_from_wire`

```hd
pub fn request_from_wire(request: WireRequest) -> Result[Request, HttpError]
```

Host adapter: builds a public incoming message from its byte DTO.
See [std-http.wire.request-from](spec/std/http.md#r-std-http.wire.request-from).

<a id="response_to_wire"></a>
## `response_to_wire`

```hd
pub fn response_to_wire(response: &Response) -> Result[WireResponse, HttpError]
```

Host adapter: validates fields, then claims the outgoing body once.
See [std-http.wire.response-to](spec/std/http.md#r-std-http.wire.response-to).

<a id="get"></a>
## `get`

```hd
pub fn get!(url: string) -> Result[Response, HttpError] $ Http
```

Sends a GET and checks its response for a 400–599 failure.
See [std-http.helper.get.parsed-response](spec/std/http.md#r-std-http.helper.get.parsed-response).

<a id="post"></a>
## `post`

```hd
pub fn post![T < Serialize](url: string, value: T) -> Result[Response, HttpError] $ Http
```

<a id="ScriptedHttp"></a>
## `ScriptedHttp`

```hd
pub struct ScriptedHttp:
    # private fields omitted
```

A deterministic Http provider with queued replies and a log of received requests.
See [std-http.scripted.decl](spec/std/http.md#r-std-http.scripted.decl).

<a id="ScriptedHttp.new"></a>
### `ScriptedHttp.new`

```hd
pub fn new() -> *mut ScriptedHttp
```

Returns a new provider with no replies or received requests.
See [std-http.scripted.new-empty](spec/std/http.md#r-std-http.scripted.new-empty).

<a id="ScriptedHttp.reply"></a>
### `ScriptedHttp.reply`

```hd
pub fn reply(&mut self, url: string, result: Result[Response, HttpError]) -> void
```

Appends a result to this URL's reply queue.
See [std-http.scripted.reply-captured](spec/std/http.md#r-std-http.scripted.reply-captured).

<a id="ScriptedHttp.received"></a>
### `ScriptedHttp.received`

```hd
pub fn received(&self) -> List[Request]
```

The received requests in order, including requests without a reply.
See [std-http.scripted.received-bodies](spec/std/http.md#r-std-http.scripted.received-bodies).

<a id="WireIdentity"></a>
## `WireIdentity`

```hd
pub struct WireIdentity:
    pub certificate_chain: string
    pub private_key: string
```

A wire request's PEM certificate chain and PEM private key.
See [std-http.wire.identity](spec/std/http.md#r-std-http.wire.identity).

<a id="WireRequest"></a>
## `WireRequest`

```hd
pub struct WireRequest:
    pub method: Method
    pub url: string
    pub headers: List[(string, string)] = []
    pub body: List[u8] = []
    pub redirects: usize = 0
    pub dns_servers: List[string]? = .None
    pub tls_roots: List[string] = []
    pub tls_identity: WireIdentity? = .None
    pub connect_timeout: Duration? = .None
    pub tls_handshake_timeout: Duration? = .None
    pub response_header_timeout: Duration? = .None
    pub body_read_timeout: Duration? = .None
```

The request bytes and transport settings exchanged with a host.
See [std-http.wire.request](spec/std/http.md#r-std-http.wire.request).

<a id="WireResponse"></a>
## `WireResponse`

```hd
pub struct WireResponse:
    pub status: u16
    pub headers: List[(string, string)] = []
    pub body: List[u8] = []
    pub url: string = ""
```

The response bytes exchanged with a host.
See [std-http.wire.response](spec/std/http.md#r-std-http.wire.response).

<a id="WireHttpError"></a>
## `WireHttpError`

```hd
pub enum WireHttpError:
    NotGranted(host: string)
    InvalidUrl(url: string)
    Dns(host: string)
    Connect(message: string)
    Tls(message: string)
    Timeout
    TooManyRedirects(url: string)
    Other(message: string)
    Status(response: WireResponse)
    InvalidHeader(name: string)
    Body(error: BodyError)
    InvalidContentEncoding(encoding: string)
    OutputTooLarge
    UnsupportedSetting(name: string)
```

A host transport failure, including its typed payload.
See [std-http.wire.error](spec/std/http.md#r-std-http.wire.error).

<a id="WireHttp"></a>
## `WireHttp`

```hd
pub trait WireHttp:
    fn send!(&mut self, request: WireRequest) -> Result[WireResponse, WireHttpError]
```

The host-supplied HTTP transport over wire request and response values.
See [std-http.wire.host](spec/std/http.md#r-std-http.wire.host).

Reference: [std.http](spec/std/http.md)
