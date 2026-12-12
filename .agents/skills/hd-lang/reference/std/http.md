# Module `std.http`

HTTP: the host capability `Http`, `get!`, `Request`, `Response`, and the test provider `ScriptedHttp`.

- [`HttpStatus`](#HttpStatus): A standard HTTP status or another numeric code.
- [`HeaderName`](#HeaderName): A header name; equality and hashing use its lowercase wire name.
- [`HeaderError`](#HeaderError)
- [`Body`](#Body): A shared read-once message body: whole bytes, or a stream read in chunks.
- [`BodySink`](#BodySink): The writing end of a pipe body.
- [`BodyReader`](#BodyReader): A body read chunk by chunk: an upload, or a pipe body read by a test or a client.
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
- [`ServerError`](#ServerError): Why `serve!` stopped, or why a provider could not answer.
- [`ServerLimits`](#ServerLimits): The server's bounds.
- [`RequestId`](#RequestId): One request's identity: the provider's generation and a sequence number, so a late answer never reaches a later request.
- [`Incoming`](#Incoming): An admitted request.
- [`CancelReason`](#CancelReason): Why the provider asks a request to stop.
- [`RequestEnd`](#RequestEnd): How a request ended: `Failed` tells the provider to cut a streamed body short, and `Abandoned` that a cleanup was cut short.
- [`RequestProviders`](#RequestProviders): The outgoing providers a host binds for one request.
- [`HttpServer`](#HttpServer): The server capability that `serve!` drives.
- [`RequestInfo`](#RequestInfo): The context of the request being handled, which `serve!` provides to each handler call.
- [`serve`](#serve): Serves requests with `handler` until the provider stops: at most `limits.concurrency` at once, each with its own `RequestInfo`.
- [`WireIncoming`](#WireIncoming): An admitted request in wire form.
- [`WireServer`](#WireServer): What a host implements so `serve!` runs on it.
- [`ScriptedServer`](#ScriptedServer): The deterministic `HttpServer`: it admits the queued requests in order, records each response with its whole body, and stops when the queue is empty and no request is in progress.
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

A shared read-once message body: whole bytes, or a stream read in chunks. Copying the value shares consumption.

<a id="Body.from_bytes"></a>
### `Body.from_bytes`

```hd
pub fn from_bytes(bytes: List[u8]) -> Body
```

<a id="Body.pipe"></a>
### `Body.pipe`

```hd
pub fn pipe(capacity: usize = 16) -> (BodySink, Body)
```

A body whose bytes are what the returned sink writes, sent as they are written; each `write!` waits while `capacity` chunks are unread.
See [std-http.body.pipe](spec/std/http.md#r-std-http.body.pipe).

<a id="Body.reader"></a>
### `Body.reader`

```hd
pub fn reader(&self) -> Result[BodyReader, BodyError]
```

Claims the body and reads it in chunks, with no size limit; any copy's later read returns `BodyError.Used`.
See [std-http.body.reader](spec/std/http.md#r-std-http.body.reader).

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
pub fn json[T < ?Copy & Deserialize](&self) -> Result[T, BodyError]
```

<a id="Body.form"></a>
### `Body.form`

```hd
pub fn form[T < ?Copy & Deserialize](&self) -> Result[T, BodyError]
```

<a id="BodySink"></a>
## `BodySink`

```hd
pub struct BodySink:
    # private fields omitted
```

The writing end of a pipe body. Each `write!` waits while `capacity` chunks are unread, so a slow client slows the writer.
See [std-http.body.sink](spec/std/http.md#r-std-http.body.sink).

<a id="BodySink.close"></a>
### `BodySink.close`

```hd
pub fn close(&mut self) -> void
```

Ends the body. A pipe body in a response also ends when every `wait_until` work of its request has ended.
See [std-http.body.sink-close](spec/std/http.md#r-std-http.body.sink-close).

<a id="BodyReader"></a>
## `BodyReader`

```hd
pub struct BodyReader:
    # private fields omitted
```

A body read chunk by chunk: an upload, or a pipe body read by a test or a client.
See [std-http.body.reader](spec/std/http.md#r-std-http.body.reader).

<a id="BodyError"></a>
## `BodyError`

```hd
pub enum BodyError:
    Used
    Json(error: JsonError)
    JsonWrite(error: JsonWriteError)
    Form(error: FormError)
    TooLarge(limit: usize)
    Streamed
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
pub fn set_json[T < ?Copy & Serialize](mut self, value: T) -> Request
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
pub fn set_form[T < ?Copy & Serialize](mut self, value: T) -> Request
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
pub fn set_query_as[T < ?Copy & Serialize](mut self, value: T) -> Request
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
pub fn json[T < ?Copy & Deserialize](&self) -> Result[T, BodyError]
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
pub fn form[T < ?Copy & Deserialize](&self) -> Result[T, BodyError]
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
pub fn query_as[T < ?Copy & Deserialize](&self) -> Result[T, FormError]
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
pub fn set_json[T < ?Copy & Serialize](mut self, value: T) -> Response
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
pub fn json[T < ?Copy & Deserialize](&self) -> Result[T, BodyError]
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
pub trait Http < ?Copy:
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
pub fn post![T < ?Copy & Serialize](url: string, value: T) -> Result[Response, HttpError] $ Http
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
pub trait WireHttp < ?Copy:
    fn send!(&mut self, request: WireRequest) -> Result[WireResponse, WireHttpError]
```

The host-supplied HTTP transport over wire request and response values.
See [std-http.wire.host](spec/std/http.md#r-std-http.wire.host).

<a id="ServerError"></a>
## `ServerError`

```hd
pub enum ServerError:
    Listen(address: string, message: string)
    NotGranted(address: string)
    Closed
    Expired
    Other(message: string)
```

Why `serve!` stopped, or why a provider could not answer.
See [std-http.server.error](spec/std/http.md#r-std-http.server.error).

<a id="ServerLimits"></a>
## `ServerLimits`

```hd
pub struct ServerLimits:
    pub concurrency: usize = 64
    pub deadline: Duration = 20s
    pub cleanup: Duration = 100ms
    pub after: Duration = 30s
    pub drain: Duration = 10s
    pub body: usize = 1048576
    pub headers: usize = 65536
```

The server's bounds. The provider enforces each before or around the handler; a deploy platform may lower them.
See [std-http.limits.decl](spec/std/http.md#r-std-http.limits.decl).

<a id="ServerLimits.concurrency"></a>
### `ServerLimits.concurrency`

```hd
pub concurrency: usize = 64
```

Requests in progress at once; one more gets 503 with `Retry-After: 1`.

<a id="ServerLimits.deadline"></a>
### `ServerLimits.deadline`

```hd
pub deadline: Duration = 20s
```

From admission to the response head; past it the handler is cancelled and the client gets 504.

<a id="ServerLimits.cleanup"></a>
### `ServerLimits.cleanup`

```hd
pub cleanup: Duration = 100ms
```

How long a cancelled handler's cleanup may run before it is abandoned.

<a id="ServerLimits.after"></a>
### `ServerLimits.after`

```hd
pub after: Duration = 30s
```

How long `wait_until` work may run after the response ends.

<a id="ServerLimits.drain"></a>
### `ServerLimits.drain`

```hd
pub drain: Duration = 10s
```

How long a graceful stop waits for admitted requests before cancelling them.

<a id="ServerLimits.body"></a>
### `ServerLimits.body`

```hd
pub body: usize = 1048576
```

The largest body `bytes`, `text`, `json` and `form` read; a larger one is `BodyError.TooLarge`.

<a id="ServerLimits.headers"></a>
### `ServerLimits.headers`

```hd
pub headers: usize = 65536
```

The largest request head; a larger one gets 431 before the handler.

<a id="RequestId"></a>
## `RequestId`

```hd
pub struct RequestId:
    pub generation: u64
    pub sequence: u64
```

One request's identity: the provider's generation and a sequence number, so a late answer never reaches a later request.
See [std-http.server.request-id](spec/std/http.md#r-std-http.server.request-id).

<a id="Incoming"></a>
## `Incoming`

```hd
pub struct Incoming:
    pub id: RequestId
    pub request: Request
    pub client_address: string? = .None
    pub budget: Duration
```

An admitted request. Its body holds what the provider has read, up to `limits.body`; the rest streams.
See [std-http.server.incoming](spec/std/http.md#r-std-http.server.incoming).

<a id="Incoming.budget"></a>
### `Incoming.budget`

```hd
pub budget: Duration
```

The time left of the request's deadline when it is accepted.

<a id="CancelReason"></a>
## `CancelReason`

```hd
pub enum CancelReason:
    Disconnected
    Deadline
    Stopping
```

Why the provider asks a request to stop.
See [std-http.server.cancel-reason](spec/std/http.md#r-std-http.server.cancel-reason).

<a id="RequestEnd"></a>
## `RequestEnd`

```hd
pub enum RequestEnd:
    Completed
    Failed
    Abandoned
```

How a request ended: `Failed` tells the provider to cut a streamed body short, and `Abandoned` that a cleanup was cut short.
See [std-http.server.request-end](spec/std/http.md#r-std-http.server.request-end).

<a id="RequestProviders"></a>
## `RequestProviders`

```hd
pub struct RequestProviders:
    pub http: *mut dyn Http
    pub clock: *mut dyn Clock
    pub console: *mut dyn Console
```

The outgoing providers a host binds for one request.
See [std-http.server.providers](spec/std/http.md#r-std-http.server.providers).

<a id="HttpServer"></a>
## `HttpServer`

```hd
pub trait HttpServer:
    fn start!(&mut self) -> Result[ServerLimits, ServerError]
    fn accept!(&mut self) -> Result[Incoming?, ServerError]
    fn respond!(&mut self, id: RequestId, response: Response) -> Result[void, ServerError]
    fn cancelled!(&mut self, id: RequestId) -> CancelReason
    fn finish(&mut self, id: RequestId, end: RequestEnd) -> void
    fn clock(&mut self, id: RequestId) -> *mut dyn Clock
    fn providers(&mut self, id: RequestId) -> RequestProviders?
    fn with_limits(&self, limits: ServerLimits) -> *mut dyn HttpServer
```

The server capability that `serve!` drives. Node and Wasmtime provide it; `ScriptedServer` is the fake.
See [std-http.server.trait](spec/std/http.md#r-std-http.server.trait).

<a id="HttpServer.start"></a>
### `HttpServer.start`

```hd
fn start!(&mut self) -> Result[ServerLimits, ServerError]
```

Starts listening and returns the limits in force.

<a id="HttpServer.accept"></a>
### `HttpServer.accept`

```hd
fn accept!(&mut self) -> Result[Incoming?, ServerError]
```

The next admitted request, or `.None` once a graceful stop has begun.

<a id="HttpServer.respond"></a>
### `HttpServer.respond`

```hd
fn respond!(&mut self, id: RequestId, response: Response) -> Result[void, ServerError]
```

Sends the response head, then its body; a pipe body is sent chunk by chunk as it is written.

<a id="HttpServer.cancelled"></a>
### `HttpServer.cancelled`

```hd
fn cancelled!(&mut self, id: RequestId) -> CancelReason
```

Completes when the request must stop: the client left, the deadline passed, or the server is stopping.

<a id="HttpServer.finish"></a>
### `HttpServer.finish`

```hd
fn finish(&mut self, id: RequestId, end: RequestEnd) -> void
```

Releases the request once its response and its cleanup have ended.

<a id="HttpServer.clock"></a>
### `HttpServer.clock`

```hd
fn clock(&mut self, id: RequestId) -> *mut dyn Clock
```

The clock that times the request's deadline, cleanup and `after` bounds.

<a id="HttpServer.providers"></a>
### `HttpServer.providers`

```hd
fn providers(&mut self, id: RequestId) -> RequestProviders?
```

Request-scoped outgoing providers on a host that needs them (Cloudflare), else `.None`.

<a id="HttpServer.with_limits"></a>
### `HttpServer.with_limits`

```hd
fn with_limits(&self, limits: ServerLimits) -> *mut dyn HttpServer
```

A provider that starts with `limits` instead of the host's defaults.

<a id="RequestInfo"></a>
## `RequestInfo`

```hd
pub trait RequestInfo < ?Copy:
    fn client_address(&self) -> string?
    fn deadline(&self) -> Instant
    fn wait_until(&mut self, work: Suspend[void]) -> void
```

The context of the request being handled, which `serve!` provides to each handler call.
See [std-http.request-info.decl](spec/std/http.md#r-std-http.request-info.decl).

<a id="RequestInfo.client_address"></a>
### `RequestInfo.client_address`

```hd
fn client_address(&self) -> string?
```

The peer's IP address as text, or `.None` when the host does not expose it.

<a id="RequestInfo.deadline"></a>
### `RequestInfo.deadline`

```hd
fn deadline(&self) -> Instant
```

When the provider answers 504 if the handler has not returned.

<a id="RequestInfo.wait_until"></a>
### `RequestInfo.wait_until`

```hd
fn wait_until(&mut self, work: Suspend[void]) -> void
```

Runs `work` beside the response; the request stays open until it ends, at most `limits.after` past the last byte sent (Cloudflare's `waitUntil`).

<a id="serve"></a>
## `serve`

```hd
pub fn serve![$ R](
    handler: fn!(Request) -> Response $ R + RequestInfo,
) -> Result[void, ServerError] $ R + HttpServer
```

Serves requests with `handler` until the provider stops: at most `limits.concurrency` at once, each with its own `RequestInfo`.
Returns `.Ok` after a graceful stop has drained every admitted request.
See [std-http.serve.decl](spec/std/http.md#r-std-http.serve.decl).

<a id="WireIncoming"></a>
## `WireIncoming`

```hd
pub struct WireIncoming:
    pub id: RequestId
    pub request: WireRequest
    pub more: bool = false
    pub client_address: string = ""
    pub budget: Duration
    pub scoped: bool = false
```

An admitted request in wire form. `request.body` holds the bytes read so far; `more` says further bytes wait behind `read!`.
See [std-http.wire-server.incoming](spec/std/http.md#r-std-http.wire-server.incoming).

<a id="WireIncoming.scoped"></a>
### `WireIncoming.scoped`

```hd
pub scoped: bool = false
```

The host binds request-scoped `client`, `clock` and `console` handles.

<a id="WireServer"></a>
## `WireServer`

```hd
pub trait WireServer < ?Copy:
    fn start!(&mut self, limits: ServerLimits) -> Result[ServerLimits, ServerError]
    fn accept!(&mut self) -> Result[WireIncoming?, ServerError]
    fn read!(&mut self, id: RequestId, max: usize) -> Result[List[u8], ServerError]
    fn respond!(
        &mut self,
        id: RequestId,
        head: WireResponse,
        more: bool,
    ) -> Result[void, ServerError]
    fn write!(&mut self, id: RequestId, chunk: List[u8]) -> Result[void, ServerError]
    fn cancelled!(&mut self, id: RequestId) -> CancelReason
    fn finish(&mut self, id: RequestId, end: RequestEnd) -> void
    fn client(&mut self, id: RequestId) -> *mut dyn Http
    fn clock(&mut self, id: RequestId) -> *mut dyn Clock
    fn console(&mut self, id: RequestId) -> *mut dyn Console
```

What a host implements so `serve!` runs on it. Node and Wasmtime implement it in hd's hosts; hd-server-sdk implements it for Vercel and Cloudflare.
See [std-http.wire-server.trait](spec/std/http.md#r-std-http.wire-server.trait).

<a id="ScriptedServer"></a>
## `ScriptedServer`

```hd
pub struct ScriptedServer:
    # private fields omitted
```

The deterministic `HttpServer`: it admits the queued requests in order, records each response with its whole body, and stops when the queue is empty and no request is in progress.
See [std-http.scripted-server.decl](spec/std/http.md#r-std-http.scripted-server.decl).

<a id="ScriptedServer.new"></a>
### `ScriptedServer.new`

```hd
pub fn new() -> *mut ScriptedServer
```

A fake server whose limits run on a new `ManualClock` that starts at the Unix epoch.
See [std-http.scripted-server.new](spec/std/http.md#r-std-http.scripted-server.new).

<a id="ScriptedServer.with_clock"></a>
### `ScriptedServer.with_clock`

```hd
pub fn with_clock(clock: *mut dyn Clock) -> *mut ScriptedServer
```

A fake server whose limits run on `clock`; a test shares the clock it gives its handlers.
See [std-http.scripted-server.new](spec/std/http.md#r-std-http.scripted-server.new).

<a id="ScriptedServer.send"></a>
### `ScriptedServer.send`

```hd
pub fn send(&mut self, request: Request, client_address: string? = .None) -> void
```

Sends one request, as if it came from `client_address`. Before `serve!` it waits in the queue; while serving, it gets 503 with `Retry-After: 1` when `concurrency` requests are admitted and unfinished, or a stop has begun.
See [std-http.scripted-server.send](spec/std/http.md#r-std-http.scripted-server.send).

<a id="ScriptedServer.stop"></a>
### `ScriptedServer.stop`

```hd
pub fn stop(&mut self) -> void
```

Begins a graceful stop, as SIGTERM does: `accept!` returns `.None`, queued requests get 503, and requests still in progress after `limits.drain` are cancelled with `Stopping`.
See [std-http.scripted-server.stop](spec/std/http.md#r-std-http.scripted-server.stop).

<a id="ScriptedServer.responses"></a>
### `ScriptedServer.responses`

```hd
pub fn responses(&self) -> List[Response]
```

The responses, in the order of the requests, each with a fresh body; a request with no response yet has none.
See [std-http.scripted-server.responses](spec/std/http.md#r-std-http.scripted-server.responses).

Reference: [std.http](spec/std/http.md)
