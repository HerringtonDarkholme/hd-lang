# Module `std.http`

HTTP: the host capability `Http`, `get!`, `Request`, `Response`, and the test provider `ScriptedHttp`.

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

`impl HttpStatus`

<h3 id="HttpStatus.code"><code>pub fn code(&amp;self) -&gt; u16</code></h3>

<h3 id="HttpStatus.from_code"><code>pub fn from_code(code: u16) -&gt; HttpStatus</code></h3>

<h3 id="HttpStatus.is_success"><code>pub fn is_success(&amp;self) -&gt; bool</code></h3>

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

`impl HeaderName`

<h3 id="HeaderName.wire_name"><code>pub fn wire_name(&amp;self) -&gt; string</code></h3>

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

`impl Body`

<h3 id="Body.from_bytes"><code>pub fn from_bytes(bytes: List[u8]) -&gt; Body</code></h3>

<h3 id="Body.pipe"><code>pub fn pipe(capacity: usize = 16) -&gt; (BodySink, Body)</code></h3>

A body whose bytes are what the returned sink writes, sent as they are written; each `write!` waits while `capacity` chunks are unread.
See [std-http.body.pipe](spec/std/http.md#r-std-http.body.pipe).

<h3 id="Body.reader"><code>pub fn reader(&amp;self) -&gt; Result[BodyReader, BodyError]</code></h3>

Claims the body and reads it in chunks, with no size limit; any copy's later read returns `BodyError.Used`.
See [std-http.body.reader](spec/std/http.md#r-std-http.body.reader).

<h3 id="Body.bytes"><code>pub fn bytes(&amp;self) -&gt; Result[List[u8], BodyError]</code></h3>

<h3 id="Body.text"><code>pub fn text(&amp;self) -&gt; Result[string, BodyError]</code></h3>

<h3 id="Body.json"><code>pub fn json[T &lt; Deserialize](&amp;self) -&gt; Result[T, BodyError]</code></h3>

<h3 id="Body.form"><code>pub fn form[T &lt; Deserialize](&amp;self) -&gt; Result[T, BodyError]</code></h3>

<a id="BodySink"></a>
## `BodySink`

```hd
pub struct BodySink:
    # private fields omitted
```

The writing end of a pipe body. Each `write!` waits while `capacity` chunks are unread, so a slow client slows the writer.
See [std-http.body.sink](spec/std/http.md#r-std-http.body.sink).

`impl BodySink`

<h3 id="BodySink.close"><code>pub fn close(&amp;mut self) -&gt; void</code></h3>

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

`impl Headers`

<h3 id="Headers.new"><code>pub fn new() -&gt; Headers</code></h3>

<h3 id="Headers.get"><code>pub fn get(&amp;self, name: HeaderName) -&gt; string?</code></h3>

Joins repeated values, except Set-Cookie, whose first line is returned.

<h3 id="Headers.set"><code>pub fn set(&amp;mut self, name: HeaderName, value: string) -&gt; void</code></h3>

Replaces all values for this name. Wire validation happens at send.

<h3 id="Headers.remove"><code>pub fn remove(&amp;mut self, name: HeaderName) -&gt; void</code></h3>

<h3 id="Headers.entries"><code>pub fn entries(&amp;self) -&gt; List[(HeaderName, string)]</code></h3>

<h3 id="Headers.request_cookie"><code>pub fn request_cookie(&amp;self, name: string) -&gt; string?</code></h3>

The first value for this request cookie name.

<h3 id="Headers.request_cookies"><code>pub fn request_cookies(&amp;self) -&gt; List[(string, string)]</code></h3>

Cookie header pairs in received order, including repeated names.

<h3 id="Headers.set_request_cookie"><code>pub fn set_request_cookie(&amp;mut self, name: string, value: string) -&gt; void</code></h3>

Merges request cookies into one Cookie field, replacing this name.

<h3 id="Headers.response_cookies"><code>pub fn response_cookies(&amp;self) -&gt; List[Cookie]</code></h3>

Parses all Set-Cookie lines without combining them.

<h3 id="Headers.set_response_cookie"><code>pub fn set_response_cookie(&amp;mut self, cookie: Cookie) -&gt; void</code></h3>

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

`impl Multipart`

<h3 id="Multipart.new"><code>pub fn new() -&gt; Multipart</code></h3>

<h3 id="Multipart.add"><code>pub fn add(mut self, part: MultipartPart) -&gt; Multipart</code></h3>

Adds an arbitrary part without changing its headers or body.

<h3 id="Multipart.text"><code>pub fn text(mut self, name: string, value: string) -&gt; Multipart</code></h3>

Adds one UTF-8 text field.

<h3 id="Multipart.file"><code>pub fn file(
    mut self,
    name: string,
    filename: string,
    content_type: string,
    bytes: List[u8],
) -&gt; Multipart</code></h3>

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

`impl Cookie`

<h3 id="Cookie.expired"><code>pub fn expired(name: string) -&gt; Cookie</code></h3>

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

`impl Request`

<h3 id="Request.new"><code>pub fn new(method: Method, url: Url) -&gt; Request</code></h3>

<h3 id="Request.get"><code>pub fn get(url: Url) -&gt; Request</code></h3>

<h3 id="Request.post"><code>pub fn post(url: Url) -&gt; Request</code></h3>

<h3 id="Request.set_json"><code>pub fn set_json[T &lt; Serialize](mut self, value: T) -&gt; Request</code></h3>

<h3 id="Request.set_text"><code>pub fn set_text(mut self, text: string) -&gt; Request</code></h3>

<h3 id="Request.set_bytes"><code>pub fn set_bytes(mut self, bytes: List[u8]) -&gt; Request</code></h3>

<h3 id="Request.set_form"><code>pub fn set_form[T &lt; Serialize](mut self, value: T) -&gt; Request</code></h3>

<h3 id="Request.set_multipart"><code>pub fn set_multipart(mut self, form: Multipart) -&gt; Result[Request, MultipartError]</code></h3>

Encodes ordered multipart parts once, replacing this request's body and Content-Type.

<h3 id="Request.set_query_as"><code>pub fn set_query_as[T &lt; Serialize](mut self, value: T) -&gt; Request</code></h3>

<h3 id="Request.set_header"><code>pub fn set_header(mut self, name: HeaderName, value: string) -&gt; Request</code></h3>

<h3 id="Request.set_cookie"><code>pub fn set_cookie(mut self, name: string, value: string) -&gt; Request</code></h3>

<h3 id="Request.json"><code>pub fn json[T &lt; Deserialize](&amp;self) -&gt; Result[T, BodyError]</code></h3>

<h3 id="Request.text"><code>pub fn text(&amp;self) -&gt; Result[string, BodyError]</code></h3>

<h3 id="Request.bytes"><code>pub fn bytes(&amp;self) -&gt; Result[List[u8], BodyError]</code></h3>

<h3 id="Request.form"><code>pub fn form[T &lt; Deserialize](&amp;self) -&gt; Result[T, BodyError]</code></h3>

<h3 id="Request.multipart"><code>pub fn multipart(&amp;self) -&gt; Result[Multipart, MultipartError]</code></h3>

Claims this request body and parses its multipart/form-data parts.

<h3 id="Request.query_as"><code>pub fn query_as[T &lt; Deserialize](&amp;self) -&gt; Result[T, FormError]</code></h3>

<h3 id="Request.header"><code>pub fn header(&amp;self, name: HeaderName) -&gt; string?</code></h3>

<h3 id="Request.cookie"><code>pub fn cookie(&amp;self, name: string) -&gt; string?</code></h3>

<h3 id="Request.send"><code>pub fn send!(&amp;self, redirects: usize = 10) -&gt; Result[Response, HttpError] $ Http</code></h3>

<a id="CookieJar"></a>
## `CookieJar`

```hd
pub struct CookieJar:
    # private fields omitted
```

Plain cookie data; time is supplied explicitly rather than read implicitly.

`impl CookieJar`

<h3 id="CookieJar.new"><code>pub fn new() -&gt; CookieJar</code></h3>

<h3 id="CookieJar.cookies_for"><code>pub fn cookies_for(&amp;self, url: &amp;Url, now: Timestamp) -&gt; List[(string, string)]</code></h3>

<h3 id="CookieJar.store"><code>pub fn store(&amp;mut self, url: &amp;Url, response: &amp;Response, now: Timestamp) -&gt; void</code></h3>

<h3 id="CookieJar.clear_expired"><code>pub fn clear_expired(&amp;mut self, now: Timestamp) -&gt; void</code></h3>

<a id="Client"></a>
## `Client`

```hd
pub struct Client:
    pub jar: CookieJar = CookieJar::new()
```

Sends through Http with one serializable jar and one Clock read per send.

`impl Client`

<h3 id="Client.new"><code>pub fn new() -&gt; Client</code></h3>

<h3 id="Client.with_jar"><code>pub fn with_jar(jar: CookieJar) -&gt; Client</code></h3>

<h3 id="Client.send"><code>pub fn send!(
    &amp;mut self,
    request: &amp;Request,
    redirects: usize = 10,
) -&gt; Result[Response, HttpError] $ Http + Clock</code></h3>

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

`impl Response`

<h3 id="Response.status"><code>pub fn status(code: HttpStatus) -&gt; Response</code></h3>

<h3 id="Response.set_json"><code>pub fn set_json[T &lt; Serialize](mut self, value: T) -&gt; Response</code></h3>

<h3 id="Response.set_text"><code>pub fn set_text(mut self, text: string) -&gt; Response</code></h3>

<h3 id="Response.set_bytes"><code>pub fn set_bytes(mut self, bytes: List[u8]) -&gt; Response</code></h3>

<h3 id="Response.set_header"><code>pub fn set_header(mut self, name: HeaderName, value: string) -&gt; Response</code></h3>

<h3 id="Response.set_cookie"><code>pub fn set_cookie(mut self, cookie: Cookie) -&gt; Response</code></h3>

<h3 id="Response.json"><code>pub fn json[T &lt; Deserialize](&amp;self) -&gt; Result[T, BodyError]</code></h3>

<h3 id="Response.text"><code>pub fn text(&amp;self) -&gt; Result[string, BodyError]</code></h3>

<h3 id="Response.bytes"><code>pub fn bytes(&amp;self) -&gt; Result[List[u8], BodyError]</code></h3>

<h3 id="Response.header"><code>pub fn header(&amp;self, name: HeaderName) -&gt; string?</code></h3>

<h3 id="Response.cookies"><code>pub fn cookies(&amp;self) -&gt; List[Cookie]</code></h3>

<h3 id="Response.ok"><code>pub fn ok(&amp;self) -&gt; Result[Response, HttpError]</code></h3>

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

`impl HttpError`

<h3 id="HttpError.is_transient"><code>pub fn is_transient(&amp;self) -&gt; bool</code></h3>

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

`impl Certificate`

<h3 id="Certificate.from_pem"><code>pub fn from_pem(pem: string) -&gt; Result[Certificate, HttpConfigError]</code></h3>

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

`impl Identity`

<h3 id="Identity.from_pem"><code>pub fn from_pem(
    certificate_chain: string,
    private_key: string,
) -&gt; Result[Identity, HttpConfigError]</code></h3>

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

<h3 id="Http.resolver"><code>fn resolver(&amp;self, _resolver: DnsResolver) -&gt; *mut dyn Http</code></h3>

A new provider that resolves host names with these DNS servers.
See [std-http.settings.resolver](spec/std/http.md#r-std-http.settings.resolver).

<h3 id="Http.tls"><code>fn tls(&amp;self, roots: List[Certificate] = [], identity: Identity? = .None) -&gt; *mut dyn Http</code></h3>

A new provider whose TLS adds these trusted roots and presents this client identity.
See [std-http.settings.tls.extend](spec/std/http.md#r-std-http.settings.tls.extend).

<h3 id="Http.connect_timeout"><code>fn connect_timeout(&amp;self, _limit: Duration) -&gt; *mut dyn Http</code></h3>

A new provider that bounds DNS lookup and TCP connection on each redirect hop.
See [std-http.settings.phase-timeouts](spec/std/http.md#r-std-http.settings.phase-timeouts).

<h3 id="Http.tls_handshake_timeout"><code>fn tls_handshake_timeout(&amp;self, _limit: Duration) -&gt; *mut dyn Http</code></h3>

A new provider that bounds the TLS handshake on each HTTPS redirect hop.
See [std-http.settings.phase-timeouts](spec/std/http.md#r-std-http.settings.phase-timeouts).

<h3 id="Http.response_header_timeout"><code>fn response_header_timeout(&amp;self, _limit: Duration) -&gt; *mut dyn Http</code></h3>

A new provider that bounds the wait for complete response headers on each redirect hop.
See [std-http.settings.phase-timeouts](spec/std/http.md#r-std-http.settings.phase-timeouts).

<h3 id="Http.body_read_timeout"><code>fn body_read_timeout(&amp;self, _limit: Duration) -&gt; *mut dyn Http</code></h3>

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

`impl ScriptedHttp`

<h3 id="ScriptedHttp.new"><code>pub fn new() -&gt; *mut ScriptedHttp</code></h3>

Returns a new provider with no replies or received requests.
See [std-http.scripted.new-empty](spec/std/http.md#r-std-http.scripted.new-empty).

<h3 id="ScriptedHttp.reply"><code>pub fn reply(&amp;mut self, url: string, result: Result[Response, HttpError]) -&gt; void</code></h3>

Appends a result to this URL's reply queue.
See [std-http.scripted.reply-captured](spec/std/http.md#r-std-http.scripted.reply-captured).

<h3 id="ScriptedHttp.received"><code>pub fn received(&amp;self) -&gt; List[Request]</code></h3>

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

<h3 id="HttpServer.start"><code>fn start!(&amp;mut self) -&gt; Result[ServerLimits, ServerError]</code></h3>

Starts listening and returns the limits in force.

<h3 id="HttpServer.accept"><code>fn accept!(&amp;mut self) -&gt; Result[Incoming?, ServerError]</code></h3>

The next admitted request, or `.None` once a graceful stop has begun.

<h3 id="HttpServer.respond"><code>fn respond!(&amp;mut self, id: RequestId, response: Response) -&gt; Result[void, ServerError]</code></h3>

Sends the response head, then its body; a pipe body is sent chunk by chunk as it is written.

<h3 id="HttpServer.cancelled"><code>fn cancelled!(&amp;mut self, id: RequestId) -&gt; CancelReason</code></h3>

Completes when the request must stop: the client left, the deadline passed, or the server is stopping.

<h3 id="HttpServer.finish"><code>fn finish(&amp;mut self, id: RequestId, end: RequestEnd) -&gt; void</code></h3>

Releases the request once its response and its cleanup have ended.

<h3 id="HttpServer.clock"><code>fn clock(&amp;mut self, id: RequestId) -&gt; *mut dyn Clock</code></h3>

The clock that times the request's deadline, cleanup and `after` bounds.

<h3 id="HttpServer.providers"><code>fn providers(&amp;mut self, id: RequestId) -&gt; RequestProviders?</code></h3>

Request-scoped outgoing providers on a host that needs them (Cloudflare), else `.None`.

<h3 id="HttpServer.with_limits"><code>fn with_limits(&amp;self, limits: ServerLimits) -&gt; *mut dyn HttpServer</code></h3>

A provider that starts with `limits` instead of the host's defaults.

<a id="RequestInfo"></a>
## `RequestInfo`

```hd
pub trait RequestInfo:
    fn client_address(&self) -> string?
    fn deadline(&self) -> Instant
    fn wait_until(&mut self, work: Suspend[void]) -> void
```

The context of the request being handled, which `serve!` provides to each handler call.
See [std-http.request-info.decl](spec/std/http.md#r-std-http.request-info.decl).

<h3 id="RequestInfo.client_address"><code>fn client_address(&amp;self) -&gt; string?</code></h3>

The peer's IP address as text, or `.None` when the host does not expose it.

<h3 id="RequestInfo.deadline"><code>fn deadline(&amp;self) -&gt; Instant</code></h3>

When the provider answers 504 if the handler has not returned.

<h3 id="RequestInfo.wait_until"><code>fn wait_until(&amp;mut self, work: Suspend[void]) -&gt; void</code></h3>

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
pub trait WireServer:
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

`impl ScriptedServer`

<h3 id="ScriptedServer.new"><code>pub fn new() -&gt; *mut ScriptedServer</code></h3>

A fake server whose limits run on a new `ManualClock` that starts at the Unix epoch.
See [std-http.scripted-server.new](spec/std/http.md#r-std-http.scripted-server.new).

<h3 id="ScriptedServer.with_clock"><code>pub fn with_clock(clock: *mut dyn Clock) -&gt; *mut ScriptedServer</code></h3>

A fake server whose limits run on `clock`; a test shares the clock it gives its handlers.
See [std-http.scripted-server.new](spec/std/http.md#r-std-http.scripted-server.new).

<h3 id="ScriptedServer.send"><code>pub fn send(&amp;mut self, request: Request, client_address: string? = .None) -&gt; void</code></h3>

Sends one request, as if it came from `client_address`. Before `serve!` it waits in the queue; while serving, it gets 503 with `Retry-After: 1` when `concurrency` requests are admitted and unfinished, or a stop has begun.
See [std-http.scripted-server.send](spec/std/http.md#r-std-http.scripted-server.send).

<h3 id="ScriptedServer.stop"><code>pub fn stop(&amp;mut self) -&gt; void</code></h3>

Begins a graceful stop, as SIGTERM does: `accept!` returns `.None`, queued requests get 503, and requests still in progress after `limits.drain` are cancelled with `Stopping`.
See [std-http.scripted-server.stop](spec/std/http.md#r-std-http.scripted-server.stop).

<h3 id="ScriptedServer.responses"><code>pub fn responses(&amp;self) -&gt; List[Response]</code></h3>

The responses, in the order of the requests, each with a fresh body; a request with no response yet has none.
See [std-http.scripted-server.responses](spec/std/http.md#r-std-http.scripted-server.responses).

## Enums

- [`FormError`](spec/std/http.md): A typed query or form conversion failure.

Reference: [std.http](spec/std/http.md)
