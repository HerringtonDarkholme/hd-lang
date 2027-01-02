# Http

Status: standard library specification draft.

This chapter defines `std.http`, which `lib/std` writes in ordinary hd
over the language tier:

- the capability trait `Http`, and the free helpers `get!` and `post!`;
- the transport settings that derive a narrower `Http` provider;
- the struct values `Request` and `Response`, and the enums `Method` and
  `HttpError`;
- status checking, retained error responses, and the JSON calls;
- which request URLs are valid;
- `ScriptedHttp`, the deterministic provider of `Http`;
- `serve!`, its capability `HttpServer`, the request context `RequestInfo`,
  `ServerLimits`, and `ScriptedServer`, the deterministic server;
- what the playground binds for `Http`, and how a `block_on` call waits
  there.

Which provider a command binds, and which hosts its grant covers, is CLI
tier ([Host Capabilities](../cli/command-line.md#host-capabilities)).

## Read-Once Bodies

A `Body` is a value whose copies share private consumption state.

```hd complete
use std.http.Body

fn second_read() -> bool:
    body := Body::from_bytes([42u8])
    copy := body
    _ := body.bytes().unwrap()
    copy.bytes().is_err()  # Already consumed
```

1. r[std-http.body.declaration] `std.http` declares `Body` with private shared state.
2. r[std-http.body.from-bytes] `Body::from_bytes(bytes: List[u8]) -> Body` creates a fresh unread body holding those bytes.
3. r[std-http.body.shared-state] Copying a `Body` shares its bytes and read state with the original.
4. r[std-http.body.bytes] `bytes(&self) -> Result[List[u8], BodyError]` claims the body and returns its bytes.
5. r[std-http.body.used] Any later read through any copy returns `BodyError.Used`.
6. r[std-http.body.claim-before-decode] Every reader claims the body before decoding; a decoding failure leaves it used.
7. r[std-http.body.empty-claim] Reading an empty body also claims it.
8. r[std-http.body.text] `text(&self) -> Result[string, BodyError]` reads UTF-8, replacing malformed sequences with U+FFFD.
9. r[std-http.body.json] `json[T < Deserialize](&self) -> Result[T, BodyError]` decodes the body's text through `std.encoding.json`.
10. r[std-http.body.json-error] A JSON decoding failure returns `BodyError.Json` containing the decoder's error.
11. r[std-http.body.form] `form[T < Deserialize](&self) -> Result[T, BodyError]` decodes a URL-encoded form using [Typed Query And Form Values](#typed-query-and-form-values).
12. r[std-http.body.form-error] A form decoding failure returns `BodyError.Form` containing its `FormError`.
13. r[std-http.body.value-equality] `Body` implements `Eq` by comparing payload, read state and whether it streams, independently of allocation identity.
14. r[std-http.body.debug-private] `Body` implements `Debug`, showing its length, or that it streams, and its read state without its bytes.

## Streamed Bodies

A body streams when a pipe writes it or when an upload is longer than the
server's `body` limit. A handler streams a response by writing a pipe from
`wait_until` work:

```hd complete std/http/streamed-bodies/serve-streams.hd
use std.http.{Body, BodySink, Request, RequestInfo, Response}
use std.io.Write
use std.time.{Clock, s, sleep}

fn ticks!(sink: BodySink, count: usize) -> void $ Clock:
    let mut out = sink
    for index in 0..count:
        if out.write!("data: $index\n\n".to_utf8()).is_err():
            return
        sleep!(s(1))
    out.close()

fn events!(_request: Request) -> Response $ Clock + RequestInfo:
    let (sink, body) = Body::pipe(16)
    $.use(RequestInfo).wait_until(ticks(sink, 60))
    Response { status: .Ok, body: body }.set_header(.ContentType, "text/event-stream")
```

1. r[std-http.body.pipe] `Body::pipe(capacity: usize = 16) -> (BodySink, Body)` returns a sink and a fresh unread body whose bytes are what the sink writes.
2. r[std-http.body.pipe-capacity] A pipe holds at most `capacity` unread chunks; a `capacity` of 0 acts as 1.
3. r[std-http.body.sink] `BodySink` implements `Write`: `write!` adds its bytes as one chunk, after waiting while `capacity` chunks are unread.
4. r[std-http.body.sink-close] `close(&mut self) -> void` ends the body; a later `write!` returns `.Err(IoError.Closed)`.
5. r[std-http.body.reader] `reader(&self) -> Result[BodyReader, BodyError]` claims the body and returns a reader of all its bytes, with no size limit.
6. r[std-http.body.reader-used] After `reader()`, any read through any copy returns `BodyError.Used`, and so does `reader()` on a claimed body.
7. r[std-http.body.reader-read] `BodyReader` implements `Read`: `read!(max)` returns at most `max` bytes of one chunk, waiting while an open pipe is empty.
8. r[std-http.body.reader-end] `read!` returns an empty list once a pipe is closed and read, and the failure of a failed pipe.
9. r[std-http.body.streamed] `bytes`, `text`, `json` and `form` on a pipe not yet closed return `BodyError.Streamed` and leave the body unread.
10. r[std-http.body.closed-pipe] On a closed pipe they claim the body and read every unread byte.
11. r[std-http.body.too-large] `bytes`, `text`, `json` and `form` on a request body longer than `body` bytes return `BodyError.TooLarge(body)` and leave it unread.
12. r[std-http.body.pipe-end] A response's pipe ends when its sink closes, or when every `wait_until` work of its request has ended.
13. r[std-http.body.pipe-no-writer] A response's pipe with no `wait_until` work ends when the handler returns.
14. r[std-http.body.write-stall] In a response, a `write!` that has waited `deadline` for room returns `.Err(IoError.TimedOut(message))`, and the pipe fails.
15. r[std-http.body.write-stall-end] A failed pipe ends its request `Failed`, and is no error of `serve!`.
16. r[std-http.body.cancelled-pipe] When a request is cancelled during its response, its pipe fails, and a `write!` returns `.Err(IoError.Closed)`.

> **Why.** Go's `http.Flusher` and Node's `res.write` push bytes from the handler.
> Here a suspension binds providers at creation, so the producer runs as `wait_until` work.
> A stalled write reuses `deadline`, preventing a client that never reads from holding a request forever.

A named-event stream can be checked with the deterministic server:

```hd complete
use std.http.{
    Body,
    BodySink,
    HttpServer,
    Request,
    RequestInfo,
    Response,
    ScriptedServer,
    ServerError,
    serve,
}
use std.io.{Read, Write}
use std.time.{Clock, ManualClock, Timestamp, s, sleep}
use std.url.Url

fn ticks!(sink: BodySink, count: u32) -> void $ Clock:
    let mut out = sink
    for tick in 0..count:
        if out.write!("event: tick\ndata: $tick\n\n".to_utf8()).is_err():
            return # the client left
        sleep!(s(1))
    out.close()

fn events!(request: Request) -> Response $ Clock + RequestInfo:
    if request.url.path != "/events":
        return Response::status(.NotFound)
    let (sink, body) = Body::pipe(16)
    $.use(RequestInfo).wait_until(ticks(sink, 60))
    Response { status: .Ok, body: body }.set_header(.ContentType, "text/event-stream")

pub fn run_events!() -> Result[void, ServerError] $ HttpServer + Clock:
    serve!(events)

tests:
    use std.testing.assert_equal

    it("streams every event before the body ends"):
        server := ScriptedServer::new()
        server.send(Request::get(Url::parse("http://localhost/events").expect("fixture URL")))
        $.with(HttpServer=server, Clock=ManualClock::new(Timestamp::from_unix_milliseconds(0))):
            _ := serve!(fn!(_request: Request) -> Response $ Clock + RequestInfo:
                let (sink, body) = Body::pipe(4)
                $.use(RequestInfo).wait_until(ticks(sink, 3))
                Response { status: .Ok, body: body }
            )
        let mut reader = server.responses()[0].body.reader().expect("an unread pipe body")
        text := reader.read_to_string!().expect("the pipe ended")
        assert_equal(text.split("\n\n").count(), 4, reason="three events, then the end")
```

A large upload can be hashed as it arrives, while a download is a pipe fed
by file reads. The file stays inside the producer's `using!` scope:

```hd complete
use std.crypto.sha256.Sha256
use std.fs.{FsError, FsRead, open}
use std.http.{Body, BodySink, HttpServer, Request, RequestInfo, Response, ServerError, serve}
use std.io.{IoError, Read, Write, copy}
use std.path.Path

fn checksum!(request: Request) -> Response:
    let mut reader = match request.body.reader():
        .Ok(reader) => reader
        .Err(_) => return Response::status(.BadRequest)
    hasher := Sha256::new()
    let mut sink = hasher
    match copy!(&mut reader, &mut sink):
        .Ok(size) =>
            Response::status(.Ok).set_text("$size bytes, sha256 ${hasher.finish().to_hex()}")
        .Err(_) => Response::status(.BadRequest)

fn send_file!(path: Path, sink: BodySink) -> void $ FsRead:
    let mut out = sink
    _ := copy_file!(path, &mut out)
    out.close()

fn copy_file!(path: Path, out: &mut BodySink) -> Result[void, IoError] $ FsRead:
    using! file = open!(path).map_err(fn(error: FsError) -> IoError: .Other("$error"))?
    while true:
        chunk := file.read!(65536)?
        if chunk.is_empty():
            break
        out.write!(chunk)? # waits while the client is slow
    .Ok(())

fn download!(request: Request) -> Response $ FsRead + RequestInfo:
    let (sink, body) = Body::pipe(16)
    $.use(RequestInfo).wait_until(send_file(Path("exports/report.csv"), sink))
    Response { status: .Ok, body: body }.set_header(.ContentType, "text/csv")

pub fn run_files!() -> Result[void, ServerError] $ HttpServer + FsRead:
    serve!(fn!(request: Request) -> Response $ FsRead + RequestInfo:
        if request.method == .Post: checksum!(request) else: download!(request)
    )
```

## Typed Query And Form Values

Query pairs and URL-encoded bodies share one serde codec.

```hd complete
use std.encoding.Deserialize
use std.http.Request

@derive(Deserialize)
struct Query:
    page: u32

fn page(request: &Request) -> u32:
    request.query_as::[Query]().unwrap().page
```

2. r[std-http.form-codec.parameter-record] The root value is a struct whose fields are parameters named by their serde wire names.
3. r[std-http.form-codec.scalar] Scalar values use the existing serde textual conversions.
4. r[std-http.form-codec.deep-object] A struct-valued parameter uses one bracket level, `parameter[property]`, whose properties are scalars or optional scalars.
5. r[std-http.form-codec.repeated-scalars] A list or tuple of supported scalars uses repeated occurrences of its parameter name, in occurrence order.
6. r[std-http.form-codec.tuple-count] A tuple with the wrong number of values returns `Invalid(field, text)`.
7. r[std-http.form-codec.duplicate-scalar] Repeated scalar parameters return `Invalid(field, text)` with the first occurrence's text, even when the texts are equal.
8. r[std-http.form-codec.missing-list] An absent list parameter decodes to an empty list.
9. r[std-http.form-codec.optional] An absent optional value decodes to `None`; an explicit empty string remains present.
10. r[std-http.form-codec.defaults] An absent field with a declared serde default takes that default.
11. r[std-http.form-codec.unknown] Unknown keys are ignored after percent-encoding and UTF-8 validation.
12. r[std-http.form-codec.missing-scalar] A missing required scalar returns `Missing(field)` with its declared wire path.
13. r[std-http.form-codec.invalid-scalar] A failed scalar conversion returns `Invalid(field, text)` with its declared wire path and original text.
14. r[std-http.form-codec.unit-enum] A selected unit enum variant is a scalar whose text is its variant name.
15. r[std-http.form-codec.payload-enum] A visited enum variant with payload fields returns `Unsupported(field)`.
16. r[std-http.form-codec.unsupported-containers] A visited dynamic map, deeper record or nested list returns `Unsupported(field)`.
17. r[std-http.form-codec.unsupported-visits] Unsupported values are rejected when visited, without schema preflight.
18. r[std-http.form-codec.empty-unvisited] Empty record lists and absent optional records encode and decode as empty or absent without error.
19. r[std-http.form-codec.bracketed-rename] A member wire name containing `[` or `]` returns `Unsupported(field)`.
20. r[std-http.form-codec.body-pairs] Form decoding splits nonempty parts at `&` and each part's first `=`, retaining their order.
21. r[std-http.form-codec.body-empty-value] A form part without `=` has an empty value.
22. r[std-http.form-codec.body-decode] Form names and values percent-decode UTF-8 and interpret `+` as space.
23. r[std-http.form-codec.strict-input] Invalid percent-encoding or invalid UTF-8 returns `FormError`, including in unknown pairs.

## Named Status Codes

```hd complete
use std.http.HttpStatus

fn created() -> u16:
    HttpStatus.Created.code()  # 201
```

1. r[std-http.status.declaration] `std.http` declares `HttpStatus` with the variants and numeric codes below, and `Other(code: u16)`.

| Variant | Code |
| --- | --- |
| `Ok` | 200 |
| `Created` | 201 |
| `Accepted` | 202 |
| `NoContent` | 204 |
| `PartialContent` | 206 |
| `MovedPermanently` | 301 |
| `Found` | 302 |
| `SeeOther` | 303 |
| `NotModified` | 304 |
| `TemporaryRedirect` | 307 |
| `PermanentRedirect` | 308 |
| `BadRequest` | 400 |
| `Unauthorized` | 401 |
| `Forbidden` | 403 |
| `NotFound` | 404 |
| `MethodNotAllowed` | 405 |
| `RequestTimeout` | 408 |
| `Conflict` | 409 |
| `Gone` | 410 |
| `PreconditionFailed` | 412 |
| `ContentTooLarge` | 413 |
| `UnsupportedMediaType` | 415 |
| `UnprocessableContent` | 422 |
| `TooManyRequests` | 429 |
| `InternalServerError` | 500 |
| `NotImplemented` | 501 |
| `BadGateway` | 502 |
| `ServiceUnavailable` | 503 |
| `GatewayTimeout` | 504 |

2. r[std-http.status.code] `HttpStatus.code(&self) -> u16` returns the variant's numeric code.
3. r[std-http.status.from-code] `HttpStatus::from_code(code: u16) -> HttpStatus` returns the named variant for a listed code, and `Other(code)` otherwise.
4. r[std-http.status.is-success] `HttpStatus.is_success(&self) -> bool` is true exactly for codes from 200 through 299.
5. r[std-http.status.numeric-equality] Two `HttpStatus` values are equal exactly when their numeric codes are equal, including named variants and `Other`.
6. r[std-http.status.numeric-hash] `HttpStatus` implements `Hash` by hashing its `u16` code.
7. r[std-http.status.debug] `HttpStatus` implements structural `Debug`.

## Header Names

```hd complete
use std.http.HeaderName

fn content_type() -> string:
    HeaderName.ContentType.wire_name()  # content-type
```

1. r[std-http.header-name.declaration] `std.http` declares `HeaderName` with the variants and wire names below, and `Other(name: string)`.

| Variant | Wire name |
| --- | --- |
| `Accept` | `accept` |
| `AcceptEncoding` | `accept-encoding` |
| `AcceptLanguage` | `accept-language` |
| `ContentDisposition` | `content-disposition` |
| `ContentEncoding` | `content-encoding` |
| `ContentLength` | `content-length` |
| `ContentRange` | `content-range` |
| `ContentType` | `content-type` |
| `Range` | `range` |
| `CacheControl` | `cache-control` |
| `ETag` | `etag` |
| `Expires` | `expires` |
| `IfMatch` | `if-match` |
| `IfModifiedSince` | `if-modified-since` |
| `IfNoneMatch` | `if-none-match` |
| `LastModified` | `last-modified` |
| `Vary` | `vary` |
| `Authorization` | `authorization` |
| `Cookie` | `cookie` |
| `RetryAfter` | `retry-after` |
| `SetCookie` | `set-cookie` |
| `WwwAuthenticate` | `www-authenticate` |
| `AccessControlAllowCredentials` | `access-control-allow-credentials` |
| `AccessControlAllowHeaders` | `access-control-allow-headers` |
| `AccessControlAllowMethods` | `access-control-allow-methods` |
| `AccessControlAllowOrigin` | `access-control-allow-origin` |
| `AccessControlMaxAge` | `access-control-max-age` |
| `AccessControlRequestHeaders` | `access-control-request-headers` |
| `AccessControlRequestMethod` | `access-control-request-method` |
| `Origin` | `origin` |
| `ContentSecurityPolicy` | `content-security-policy` |
| `StrictTransportSecurity` | `strict-transport-security` |
| `XContentTypeOptions` | `x-content-type-options` |
| `XFrameOptions` | `x-frame-options` |
| `Allow` | `allow` |
| `Forwarded` | `forwarded` |
| `Host` | `host` |
| `Location` | `location` |
| `Referer` | `referer` |
| `XForwardedFor` | `x-forwarded-for` |
| `XForwardedHost` | `x-forwarded-host` |
| `XForwardedProto` | `x-forwarded-proto` |
| `Date` | `date` |
| `Server` | `server` |
| `UserAgent` | `user-agent` |
| `XRequestId` | `x-request-id` |

2. r[std-http.header-name.wire] `HeaderName.wire_name(&self) -> string` returns the listed wire name, or the `Other` name with ASCII uppercase letters lowercased.
3. r[std-http.header-name.parse] `HeaderName` implements `Parse[Error = HeaderError]`.
4. r[std-http.header-name.parse-known] Parsing a listed wire name, ignoring ASCII case, returns its named variant.
5. r[std-http.header-name.parse-other] Parsing another valid field name returns `Other` with its ASCII letters lowercased.
6. r[std-http.header-name.parse-token] A valid field name is a nonempty sequence of ASCII letters, digits, or a punctuation character from `` !#$%&'*+-.^_`|~ ``, as [RFC 9110 §5.6.2](https://www.rfc-editor.org/rfc/rfc9110.html#section-5.6.2) defines.
7. r[std-http.header-name.parse-invalid] Parsing any other text returns `HeaderError.InvalidName` holding the original text.
8. r[std-http.header-name.wire-equality] Two `HeaderName` values are equal exactly when their wire names are equal.
9. r[std-http.header-name.wire-hash] `HeaderName` implements `Hash` by hashing its wire name as a string.
10. r[std-http.header-name.debug] `HeaderName` implements structural `Debug`.
11. r[std-http.header-error.declaration] `HeaderError` is an error enum with `InvalidName(name: string)` and `InvalidValue(name: string)`.
12. r[std-http.header-error.display] Those variants display `invalid header name NAME` and `invalid value for header NAME`, respectively.
13. r[std-http.header-error.traits] `HeaderError` implements `Eq` and `Debug`.

## Header Collections

```hd complete
use std.http.Headers

fn accepted(headers: &Headers) -> string?:
    headers.get(.Accept)  # Joins multiple values in order
```

1. r[std-http.header-collection.declaration] `Headers` is an ordered collection of `(HeaderName, string)` pairs with private storage.
2. r[std-http.header-collection.new] `Headers::new() -> Headers` returns an empty collection.
3. r[std-http.header-collection.from-pairs] `From[List[(string, string)]]` retains every pair in input order, parsing valid names as `HeaderName` and retaining invalid names as `Other` for wire validation.
4. r[std-http.header-collection.from-map] `From[Map[string, string]]` converts each map entry to one header pair.
5. r[std-http.header-collection.get] `get(&self, name: HeaderName) -> string?` returns matching values joined by `", "` in their stored order, or `None` when absent, except for `SetCookie`.
6. r[std-http.header-collection.set-cookie-first] `get(SetCookie)` returns the first raw `Set-Cookie` value without joining lines; `response_cookies()` reads every line.
7. r[std-http.header-collection.set] `set(&mut self, name: HeaderName, value: string) -> void` replaces every matching pair with one pair holding `value`.
8. r[std-http.header-collection.remove] `remove(&mut self, name: HeaderName) -> void` removes every matching pair.
9. r[std-http.header-collection.entries] `entries(&self) -> List[(HeaderName, string)]` returns all stored pairs in order.
10. r[std-http.header-collection.traits] `Headers` implements structural `Eq` and `Debug`.
11. r[std-http.request-cookies.read] `request_cookies(&self) -> List[(string, string)]` returns name/value pairs from `Cookie` fields in received order, retaining duplicate names.
12. r[std-http.request-cookies.first] `request_cookie(&self, name: string) -> string?` returns the first value for that case-sensitive cookie name, or `None` when absent.
13. r[std-http.request-cookies.set] `set_request_cookie(&mut self, name: string, value: string) -> void` replaces that name's cookies while retaining other cookies in one `Cookie` header.

## Response Cookies

```hd complete
use std.http.Cookie

fn remove_theme() -> Cookie:
    Cookie::expired("theme")
```

1. r[std-http.cookie.same-site] `SameSite` has the variants `Strict`, `Lax` and `None`, and implements `Eq` and `Debug`.
2. r[std-http.cookie.declaration] `Cookie` has public fields `name: string`, `value: string`, `path: string?`, `domain: string?`, `max_age: Duration?`, `expires: Timestamp?`, `secure: bool`, `http_only: bool` and `same_site: SameSite`.
3. r[std-http.cookie.defaults] A constructed cookie defaults to `path = Some("/")`, absent domain, max-age and expires, `secure = true`, `http_only = true` and `same_site = Lax`.
4. r[std-http.cookie.traits] `Cookie` implements structural `Eq` and `Debug`.
5. r[std-http.cookie.expired] `Cookie::expired(name: string) -> Cookie` returns that name with an empty value, `max_age = Some(Duration::seconds(0))` and the other outgoing defaults.
6. r[std-http.response-cookies.read] `Headers.response_cookies(&self) -> List[Cookie]` parses every separate `Set-Cookie` line in stored order.
7. r[std-http.response-cookies.incoming-defaults] Absent Path, Domain, Max-Age and Expires parse as `None`, absent Secure and HttpOnly as `false`, and absent or unknown SameSite as `Lax`.
8. r[std-http.response-cookies.crlf] A `Set-Cookie` line containing CR or LF contributes no parsed cookie.
9. r[std-http.response-cookies.unknown-attributes] Parsing ignores unrecognized cookie attributes.
10. r[std-http.response-cookies.attributes] Recognized cookie attributes are parsed according to [RFC 6265 §5.2](https://www.rfc-editor.org/rfc/rfc6265.html#section-5.2), ignoring ASCII case in attribute names.
11. r[std-http.response-cookies.expires] Expires uses the cookie-date algorithm in [RFC 6265 §5.1.1](https://www.rfc-editor.org/rfc/rfc6265.html#section-5.1.1), with invalid dates ignored.
12. r[std-http.response-cookies.same-site] SameSite parses `Strict`, `Lax` and `None` ignoring ASCII case.
13. r[std-http.response-cookies.contextual-path] An empty or non-slash Path parses as `None`, clearing any earlier Path; CookieJar later applies the request's default path.

## Writing Response Cookies

```hd complete
use std.http.{Cookie, Headers}

fn expire_theme(headers: &mut Headers) -> void:
    headers.set_response_cookie(Cookie::expired("theme"))
```

1. r[std-http.response-cookies.set] `Headers.set_response_cookie(&mut self, cookie: Cookie) -> void` writes one `Set-Cookie` line, replacing earlier cookies with that case-sensitive name.
2. r[std-http.response-cookies.set-unrelated] Setting a response cookie retains unrelated headers and cookies in their order.
3. r[std-http.response-cookies.wire-pair] A written cookie begins with its name and value joined by `=`, without encoding them.
4. r[std-http.response-cookies.wire-optional] Present Path, Domain, Max-Age and Expires fields become corresponding attributes; absent ones are omitted.
5. r[std-http.response-cookies.max-age-ceiling] Max-Age is the duration's whole seconds rounded up; a positive fraction yields at least `1`, and only zero yields `0`.
6. r[std-http.response-cookies.expires-text] Expires uses an RFC 6265 HTTP date in UTC, with English weekday and month names and whole-second precision.
7. r[std-http.response-cookies.wire-flags] Secure and HttpOnly attributes are included exactly when their corresponding flags are true.
8. r[std-http.response-cookies.wire-same-site] Every written cookie includes SameSite with its `Strict`, `Lax` or `None` spelling.
9. r[std-http.request-cookies.set-components] Request cookie setters retain the supplied name and value without interpreting delimiters inside either component.

## Message Conversion Errors

```hd complete
use std.http.{Body, BodyError}

fn read(body: &Body) -> Result[List[u8], BodyError]:
    body.bytes()  # Propagate Used if another reader claimed the body
```

1. r[std-http.body-error.declaration.json-write] `BodyError` is an error enum with `Used`, `Json(error: JsonError)`, `JsonWrite(error: JsonWriteError)`, `Form(error: FormError)`, `TooLarge(limit: usize)` and `Streamed`.
2. r[std-http.body-error.display-used] `BodyError.Used` displays `the body was already read`.
3. r[std-http.body-error.display-json] `BodyError.Json(error)` displays `invalid JSON body: ERROR`, with the JSON error's Display text.
4. r[std-http.body-error.display-form] `BodyError.Form(error)` displays `invalid form body: ERROR`, with the form error's Display text.
5. r[std-http.body-error.display-too-large] `BodyError.TooLarge(limit)` displays `the body is longer than LIMIT bytes; read it with reader()`.
6. r[std-http.body-error.display-streamed] `BodyError.Streamed` displays `the body is still streaming; read it with reader()`.
7. r[std-http.body-error.display-json-write] `BodyError.JsonWrite(error)` displays `cannot write JSON body: ERROR`, with the write error's Display text.
8. r[std-http.body-error.traits] `BodyError` implements structural `Eq` and `Debug`.
9. r[std-http.form-error.declaration] `FormError` is an error enum with `Unsupported(field: string)`, `Missing(field: string)` and `Invalid(field: string, text: string)`.
10. r[std-http.form-error.display-unsupported] `FormError.Unsupported(field)` displays `field FIELD has no form encoding`.
11. r[std-http.form-error.display-missing] `FormError.Missing(field)` displays `missing field FIELD`.
12. r[std-http.form-error.display-invalid] `FormError.Invalid(field, text)` displays `field FIELD: cannot read TEXT`.
13. r[std-http.form-error.traits] `FormError` implements structural `Eq` and `Debug`.
14. r[std-http.url-error.into-http-encoding] `From[UrlError] for HttpError` maps every variant to `HttpError.InvalidUrl`, retaining its input text.

## Parsed URLs

Parsed URI references are specified in [std.url](url.md#parsed-urls).

```hd complete
use std.url.Url

fn target() -> Url:
    Url::parse("https://example.com/notes").unwrap()
```
1. r[std-http.url.absolute-target] HTTP requests require an absolute HTTP or HTTPS URI with a nonempty host and no user-info.

## Requests And Responses

Requests and responses use parsed fields and a shared read-once body:

```text type-fragment
pub enum Method:
    Get
    Head
    Post
    Put
    Patch
    Delete
    Options
    Other(name: string)

pub struct Request:
    pub method: Method = .Get
    pub url: Url
    pub headers: Headers = Headers::new()
    pub body: Body = Body::empty()

pub struct Response:
    pub status: HttpStatus = .Ok
    pub headers: Headers = Headers::new()
    pub body: Body = Body::empty()
    pub url: Url? = .None
```

1. r[std-http.types.parsed-messages] `std.http` declares `Method`, `Request`, and `Response` as above.
2. r[std-http.types.traits] `Method`, `Request`, and `Response` implement `Eq` and `Debug`.
3. r[std-http.request.message-defaults] A request supplying only `url` has method `Get`, empty headers, and a fresh unread empty body.
4. r[std-http.request.default-timeout] A provider that sends requests to a host has a default timeout of 30 seconds.
5. r[std-http.headers.typed-fields] Request and response headers are `Headers` values.
6. r[std-http.headers.case] Header names compare ignoring ASCII case, so a provider may change the case of a response header's name.
7. r[std-http.headers.combined] A provider may combine repeated non-cookie response fields according to [RFC 9110 §5.3](https://www.rfc-editor.org/rfc/rfc9110.html#section-5.3).
8. r[std-http.headers.cookies-separate] A provider must deliver each `Set-Cookie` value as a separate pair, in received order.
9. r[std-http.headers.values-order] Repeated values of one response field retain their received order.
10. r[std-http.headers.platform-order] Response headers of different names may follow the platform's exposed order.
11. r[std-http.response.header-typed] `Response.header(&self, name: HeaderName) -> string?` delegates to `headers.get(name)`.
12. r[std-http.response.text-read-once] `Response.text(&self) -> Result[string, BodyError]` delegates to `body.text()`.
13. r[std-http.response.optional-url] A received response has `url = Some(final_url)`, while a response constructed without a URL has `None`.
14. r[std-http.method.eq.variant-payload] Two `Method` values compare equal only when their variants and corresponding payloads are equal.
15. r[std-http.types.message-copy] Copying a request or response copies its fields, sharing only the body's private consumption state.
16. r[std-http.response.message-defaults] An omitted response status is `Ok`, with empty headers, a fresh unread empty body, and no URL.
17. r[std-http.request.read-body] Request `bytes`, `text`, `json[T]`, and `form[T]` borrow `&self` and delegate to the corresponding body reader.
18. r[std-http.request.read-query] `Request.query_as[T < Deserialize](&self) -> Result[T, FormError]` delegates to its URL's query reader.
19. r[std-http.request.read-header] `Request.header(&self, name: HeaderName) -> string?` delegates to `headers.get(name)`.
20. r[std-http.request.read-cookie] `Request.cookie(&self, name: string) -> string?` delegates to `headers.request_cookie(name)`.
21. r[std-http.response.read-bytes] `Response.bytes(&self) -> Result[List[u8], BodyError]` delegates to `body.bytes()`.
22. r[std-http.response.read-cookies] `Response.cookies(&self) -> List[Cookie]` delegates to `headers.response_cookies()`.

## Request Builder

Message writers return changed values for chaining. Readers borrow locally.

```hd complete
use std.http.Request
use std.url.Url

fn request(url: Url) -> Request:
    Request::get(url).set_header(.Accept, "application/json")
```

1. r[std-http.request.new-value] `Request::new(method: Method, url: Url) -> Request` returns a value with those fields and the other defaults.
2. r[std-http.request.get-value] `Request::get(url: Url) -> Request` returns `Request::new(.Get, url)`.
3. r[std-http.request.post-value] `Request::post(url: Url) -> Request` returns `Request::new(.Post, url)`.
4. r[std-http.message.writer-value] Every `set_*` message writer takes `mut self` and returns the changed message value.
5. r[std-http.message.writer-detach] Replacing a message's body creates a fresh unread body without changing copies of the earlier message.
6. r[std-http.message.set-json.fallible] Request and response `set_json[T < Serialize]` replace the body with the UTF-8 bytes or stored error from `std.encoding.json.encode(value)`.
7. r[std-http.message.json-write-error] Reading or sending a body prepared by a failed `set_json` returns `BodyError.JsonWrite(error)` through the corresponding result type.
8. r[std-http.message.json-once] `set_json` serializes its value once.
9. r[std-http.message.json-content-type] `set_json` replaces `Content-Type` with `application/json`.
10. r[std-http.message.set-text] Request and response `set_text(text: string)` replace the body with the text's UTF-8 bytes.
11. r[std-http.message.text-content-type] `set_text` replaces `Content-Type` with `text/plain; charset=utf-8`.
12. r[std-http.message.set-bytes] Request and response `set_bytes(bytes: List[u8])` replace the body without changing headers.
13. r[std-http.message.set-header] Request and response `set_header(name: HeaderName, value: string)` delegate to `headers.set`.
14. r[std-http.request.set-form] `Request.set_form[T < Serialize]` prepares the body using [Typed Query And Form Values](#typed-query-and-form-values).
15. r[std-http.request.form-escaping] Form names and values encode UTF-8 bytes, keeping only ASCII letters, digits, `*`, `-`, `.`, and `_` unchanged.
16. r[std-http.request.form-space] Form encoding writes a space as `+` and each remaining escaped byte as `%` followed by two uppercase hexadecimal digits.
17. r[std-http.request.form-pairs] Form encoding joins each name and value with `=` and each pair with `&`.
18. r[std-http.request.form-content-type-replace] `set_form` replaces `Content-Type` with `application/x-www-form-urlencoded`.
19. r[std-http.request.form-preparation-error] A failed `set_form` retains its `FormError` in the new body instead of panicking.
20. r[std-http.request.form-error-read] Reading or sending that body returns `BodyError.Form(error)` through the corresponding result type.
21. r[std-http.request.set-query] `Request.set_query_as[T < Serialize]` delegates to `url.set_query_as`.
22. r[std-http.request.set-cookie] `Request.set_cookie(name: string, value: string)` delegates to `headers.set_request_cookie`.
23. r[std-http.response.status-constructor] `Response::status(code: HttpStatus) -> Response` supplies that status and the other defaults.
24. r[std-http.response.set-cookie] `Response.set_cookie(cookie: Cookie)` delegates to `headers.set_response_cookie`.
25. r[std-http.request.send-borrowed] `Request.send!(&self, redirects: usize = 10) -> Result[Response, HttpError] $ Http` validates the request, then calls its covering provider.
26. r[std-http.request.send-query-error] A pending query encoding failure returns `HttpError.Body(BodyError.Form(error))` before calling the provider.
27. r[std-http.request.send-body-claim] Sending claims the body once, so another send or reader through any message copy returns `BodyError.Used`.
28. r[std-http.request.send-validation-first] Header and URL validation failures leave the body unread.
29. r[std-http.send.zero-redirects-supported] With `redirects` zero, Node and native providers return the first response without following or validating its `Location`.

> **Why.** Local borrows permit reading messages without copying fields.
> Copies share consumption, while a value writer detaches its replacement body.
> Typed query and form values use one codec and one error vocabulary.

The provider's default timeout still applies; `std.task.apply!` with `std.task.timeout` can impose a shorter bound around a send.

## Multipart Forms

`Multipart` builds and reads buffered `multipart/form-data` messages.
It reuses the read-once [`Body`](#read-once-bodies) and ordered [`Headers`](#header-collections) values.

### Multipart Values

1. r[std-http.multipart.part.declaration] `std.http` declares `pub struct MultipartPart` with public `name: string`, `filename: string? = .None`, `headers: Headers = Headers::new()`, and `body: Body` fields.
2. r[std-http.multipart.declaration] `std.http` declares `pub struct Multipart` with the public field `parts: List[MultipartPart]`.
3. r[std-http.multipart.traits] `MultipartPart`, `Multipart`, and `MultipartError` implement structural `Eq` and `Debug`.
4. r[std-http.multipart.new] `Multipart::new() -> Multipart` returns a value with no parts.
5. r[std-http.multipart.add] `add(self, part: MultipartPart) -> Multipart` appends `part` without changing its fields.
6. r[std-http.multipart.order] Parts retain insertion order, including parts whose names repeat.
7. r[std-http.multipart.text] `text(self, name: string, value: string) -> Multipart` appends one UTF-8 body with `Content-Type: text/plain; charset=utf-8`.
8. r[std-http.multipart.file] `file(self, name: string, filename: string, content_type: string, bytes: List[u8]) -> Multipart` appends one file part.
9. r[std-http.multipart.file-content] A file part keeps `filename`, writes `content_type` as `Content-Type`, and stores `bytes` in a fresh body.

```hd fragment std/http/multipart-forms/http-multipart.hd
form := Multipart::new()
    .text("caption", "launch day")
    .file("photo", "launch.png", "image/png", photo)
```

### Encoding

1. r[std-http.multipart.set] `Request.set_multipart(self, form: Multipart) -> Result[Request, MultipartError]` encodes `form` into a changed request.
2. r[std-http.multipart.set.claim] `set_multipart` claims each part body once, in part order.
3. r[std-http.multipart.set.used] An already claimed part body returns `MultipartError.UsedPart(name)`.
4. r[std-http.multipart.set.name] An empty name, or one containing carriage return, line feed, or NUL, returns `MultipartError.InvalidName(name)`.
5. r[std-http.multipart.set.filename] A filename containing carriage return, line feed, or NUL returns `MultipartError.InvalidFilename(filename)`.
6. r[std-http.multipart.set.disposition-owned] A supplied `Content-Disposition` part header returns `MultipartError.Header(HeaderError.InvalidValue("content-disposition"))`.
7. r[std-http.multipart.set.headers] Every other part header must be valid and is written unchanged in its original order.
8. r[std-http.multipart.set.disposition] The encoder writes one `Content-Disposition: form-data` header containing the part's name and optional filename.
9. r[std-http.multipart.set.quoted] A quotation mark or backslash in a disposition parameter is escaped with one backslash.
10. r[std-http.multipart.set.boundary] The encoder chooses the first 60 lowercase hex digits of SHA-256 over the parts' encoded headers and bodies. On collision, it appends a decimal counter to the hashed input and retries.
11. r[std-http.multipart.set.collision] The chosen boundary differs from every delimiter line in every part body.
12. r[std-http.multipart.set.framing] Encoding follows RFC 7578 framing, using carriage-return-line-feed line endings and one closing delimiter.
13. r[std-http.multipart.set.replace] Success replaces the request body and `Content-Type`, while retaining every other request header.
14. r[std-http.multipart.set.content-type] The replacement Content-Type is `multipart/form-data; boundary=BOUNDARY` with the chosen boundary.

```hd complete
use std.http.{Multipart, MultipartError, Request}
use std.url.{Url}

fn attach(url: Url, form: Multipart) -> Result[Request, MultipartError]:
    request := Request::post(url).set_multipart(form)?
    .Ok(request)
```

### Decoding

1. r[std-http.multipart.read] `Request.multipart(&self) -> Result[Multipart, MultipartError]` claims and decodes the request body.
2. r[std-http.multipart.read.claim] Every result claims the request body, so a later body reader through any copy returns `BodyError.Used`.
3. r[std-http.multipart.read.content-type] An absent Content-Type returns `MissingContentType`, while another media type returns `WrongContentType(value)`.
4. r[std-http.multipart.read.boundary-required] A multipart Content-Type without a boundary parameter returns `MissingBoundary`.
5. r[std-http.multipart.read.boundary-valid] A boundary must be valid RFC 2046 text from one through seventy ASCII bytes, without trailing space.
6. r[std-http.multipart.read.boundary-quoted] A boundary parameter may be a quoted string with quoted-pair escapes.
7. r[std-http.multipart.read.order] Decoding returns parts in wire order and preserves repeated names.
8. r[std-http.multipart.read.disposition] Every part requires exactly one `Content-Disposition: form-data` header and one nonempty `name` parameter.
9. r[std-http.multipart.read.filename] An optional filename is returned exactly as sent and is untrusted display metadata, not a filesystem path.
10. r[std-http.multipart.read.headers] Other valid part headers retain their wire order in the returned `Headers` value.
11. r[std-http.multipart.read.body] Each payload becomes a fresh unread `Body`; copied part bodies share that body's consumption state.
12. r[std-http.multipart.read.binary] A payload may contain any bytes, including malformed UTF-8.
13. r[std-http.multipart.read.single-level] A nested multipart Content-Type remains an opaque part body and is not decoded recursively.
14. r[std-http.multipart.read.framing] Missing delimiters, unfinished headers, invalid header UTF-8, and trailing malformed framing are errors.
15. r[std-http.multipart.read.part-limit] Decoding accepts at most 10,000 parts; the next part returns `MultipartError.Malformed(position)` with the start of its headers for `position`.
16. r[std-http.multipart.read.header-line-limit] Decoding accepts at most 10,000 header lines in total; the next line returns `MultipartError.Malformed(position)` with its start for `position`.

```hd fragment std/http/multipart-forms/http-multipart.hd
for part in request.multipart()?.parts:
    println("${part.name}: ${part.body.bytes()?.len()}")
```

### Multipart Errors

1. r[std-http.multipart.error.declaration] `std.http` declares the error enum `MultipartError` with the variants below.
2. r[std-http.multipart.error.body] `Body(error: BodyError)` displays `multipart body: ERROR` and retains the body error.
3. r[std-http.multipart.error.missing-content-type] `MissingContentType` displays `missing multipart Content-Type`.
4. r[std-http.multipart.error.wrong-content-type] `WrongContentType(value)` displays `expected multipart/form-data, got VALUE`.
5. r[std-http.multipart.error.missing-boundary] `MissingBoundary` displays `missing multipart boundary`.
6. r[std-http.multipart.error.invalid-boundary] `InvalidBoundary(value)` displays `invalid multipart boundary VALUE`.
7. r[std-http.multipart.error.invalid-name] `InvalidName(name)` displays `invalid multipart part name NAME`.
8. r[std-http.multipart.error.invalid-filename] `InvalidFilename(filename)` displays `invalid multipart filename FILENAME`.
9. r[std-http.multipart.error.header] `Header(error: HeaderError)` displays `invalid multipart header: ERROR` and retains the header error.
10. r[std-http.multipart.error.malformed] `Malformed(position: usize)` displays `malformed multipart body at byte POSITION`.
11. r[std-http.multipart.error.used-part] `UsedPart(name)` displays `multipart part NAME was already read`.

```hd fragment std/http/multipart-forms/http-multipart.hd
match request.multipart():
    .Err(.MissingBoundary) => println("multipart boundary required")
    _ => pass
```

> **Why.** Buffering matches `Request.body` today and avoids adding a streaming resource lifetime.
> Typed names own `Content-Disposition`, so a custom header cannot disagree with them.
> Filenames remain untrusted because sender text is not local path authority.

## Client

A client owns a serializable cookie jar and follows redirects through its covering provider.

```hd complete
use std.http.{Client, CookieJar}

fn resume(jar: CookieJar) -> Client:
    Client::with_jar(jar)
```
covering provider.

1. r[std-http.client.jar-value] `std.http` exports the value struct `Client`.
2. r[std-http.client.jar-field] `Client` has the public field `jar: CookieJar`, defaulting to `CookieJar::new()`.
3. r[std-http.client.new-value] `Client::new() -> Client` returns a value with an empty jar.
4. r[std-http.client.with-jar] `Client::with_jar(jar: CookieJar) -> Client` returns a value containing that jar.
5. r[std-http.client.send-borrowed-clock] `Client.send!(&mut self, request: &Request, redirects: usize = 10) -> Result[Response, HttpError] $ Http + Clock` sends through `Http`.
6. r[std-http.client.clock-once] A send passing validation reads `Clock.now()` once, using that timestamp for every cookie lookup and response store across redirects.
7. r[std-http.client.body-claim] Sending claims the supplied request's body once and prepares an independent body for each provider request.
8. r[std-http.client.fields-retained] Sending leaves request fields unchanged, while its shared body becomes used.
9. r[std-http.client.unchecked-final-response] Sending returns the final response without checking its status, or propagates a provider error unchanged.
10. r[std-http.client.policy-timeout] `Client` has no timeout setter; a caller applies `std.task.timeout` around its Result-returning send through `std.task.apply!`.
11. r[std-http.client.jar-fill] Before each request, sending fills an absent `Cookie` header with eligible jar pairs joined by `; ` in jar order.
12. r[std-http.client.jar-store] Every response updates the jar before following another redirect, including responses returned without following.
13. r[std-http.client.cookies.explicit] An explicit `Cookie` header takes precedence over the jar for that request without replacing stored cookies.
14. r[std-http.client.redirects.zero-provider] The client passes `redirects = 0` to each provider call and follows redirects itself.
15. r[std-http.client.redirects.status] Responses with status 301, 302, 303, 307 or 308 and a `Location` header are redirects.
16. r[std-http.client.redirects.zero-argument] A zero `redirects` argument returns the first response without following its `Location`.
17. r[std-http.client.redirects.method] A 303 changes the method to `Get`; a 301 or 302 changes `Post` to `Get` and preserves other methods.
18. r[std-http.client.redirects.body] Changing a method to `Get` removes its body and its `Content-Type`, `Content-Length` and `Transfer-Encoding` headers.
19. r[std-http.client.redirects.resolve] A redirect's `Location` resolves against the current request URL as an RFC 3986 reference.
20. r[std-http.client.redirects.cross-host] A redirect to another hostname removes the previous request's `Authorization` and `Cookie` headers before applying the target host's jar.
21. r[std-http.client.redirects.argument-limit] Exceeding a positive redirect argument returns `HttpError.TooManyRedirects(url)`, naming the next target without sending to it.
22. r[std-http.client.redirects.no-location] A response without `Location` is returned without following another request.
23. r[std-http.client.redirects.parsed-response-url] The returned response's `url` is `Some(final_request_url)`.
24. r[std-http.client.no-default-builders] `Client` has no base-URL, default-header, or cookie-lookup builder methods; callers use `Url`, message headers, and `jar` directly.

> **Why.** Reading every response retains cookies set during redirects.
> Plain `Request.send!` needs only `Http`; a cookie-aware client also declares clock authority.

### Cookie Jar

```hd complete
use std.http.CookieJar
use std.time.Timestamp
use std.url.Url

fn eligible(jar: &CookieJar, url: &Url, now: Timestamp) -> List[(string, string)]:
    jar.cookies_for(url, now)
```

`CookieJar` is plain data; each time-dependent operation takes its timestamp
explicitly, following [RFC 6265 sections 5.1–5.4](https://www.rfc-editor.org/rfc/rfc6265#section-5.1).

1. r[std-http.jar.declaration] `CookieJar` has private storage and implements `Debug`, `Eq`, `Serialize`, and `Deserialize`.
2. r[std-http.jar.new] `CookieJar::new() -> CookieJar` returns an empty jar.
3. r[std-http.jar.explicit-time] A jar retains no clock and reads no implicit time.
4. r[std-http.jar.cookies-for] `cookies_for(&self, url: &Url, now: Timestamp) -> List[(string, string)]` returns the name/value pairs eligible at that time.
5. r[std-http.jar.store] `store(&mut self, url: &Url, response: &Response, now: Timestamp) -> void` processes response cookies in header order.
6. r[std-http.jar.clear-expired] `clear_expired(&mut self, now: Timestamp) -> void` removes cookies whose expiry is at or before `now`.
7. r[std-http.jar.host-only] Without a Domain attribute, a cookie belongs only to the response request's ASCII-lowercase hostname, independently of its port.
8. r[std-http.jar.domain-match] A Domain attribute must match the response hostname exactly or as a suffix preceded by a dot.
9. r[std-http.jar.domain-ip] An IP address matches a Domain attribute only exactly.
10. r[std-http.jar.domain-reject] A cookie whose Domain does not match the response request's hostname is ignored.
11. r[std-http.jar.domain-send] A domain cookie is eligible for its domain and matching subdomains; a host-only cookie requires an exact hostname.
12. r[std-http.jar.default-path] An absent or invalid Path uses the escaped request URI's directory, or `/` when no directory exists.
13. r[std-http.jar.path-match] A request path matches exactly, or extends a cookie path ending with `/` or followed by `/`.
14. r[std-http.jar.escaped-path] Path matching uses escaped URI paths, so an encoded slash does not create a directory boundary.
15. r[std-http.jar.secure] A Secure cookie is eligible only for `https` requests.
16. r[std-http.jar.http-only] HttpOnly does not exclude cookies from these HTTP request operations.
17. r[std-http.jar.expiry-max-age] A valid Max-Age sets expiry relative to `now`, taking precedence over Expires.
18. r[std-http.jar.expiry-expires] Without Max-Age, a valid Expires sets absolute expiry; without either, the cookie has no expiry.
19. r[std-http.jar.expired-ineligible] A cookie expiring at or before `now` is ineligible and removes an existing cookie with the same name, domain, and path.
20. r[std-http.jar.identity] A cookie replaces the stored cookie with the same name, domain, and path, preserving its position among equally long paths.
21. r[std-http.jar.order] Eligible cookies are ordered by decreasing path length, then original creation order.
22. r[std-http.jar.duplicate-names] Different scopes may supply repeated cookie names in the outgoing pairs.
23. r[std-http.jar.serde-state] Serde retains cookie values, scopes, Secure and HttpOnly flags, and absolute expiry times without retaining a clock.
24. r[std-http.jar.serde-expiry-milliseconds] Private expiry storage serializes absolute Unix milliseconds as an optional `i64`, without a calendar-year cap.
25. r[std-http.jar.expiry-beyond-range] A positive Max-Age whose deadline exceeds every representable timestamp cannot expire at a representable timestamp.
26. r[std-http.jar.empty-request-path] An empty request URI path is treated as `/` for cookie matching.


## URLs

A request URL is an RFC 3986 URL, so its host is plain ASCII:

```hd complete
use std.http.{Http, HttpError, Response, get}

fn shop!() -> Result[Response, HttpError] $ Http:
    _ := get!("https://bücher.example/")         # .Err(HttpError.InvalidUrl(url))
    get!("https://xn--bcher-kva.example/")       # the same host in punycode
```

1. r[std-http.url.valid] A request URL is valid when it is an absolute `http` or `https` URL by RFC 3986, with an ASCII host.
2. r[std-http.url.non-ascii] A URL whose host holds a non-ASCII character is invalid, so `send!` returns `.Err(HttpError.InvalidUrl(url))` for it.
3. r[std-http.url.grant] A grant matches a request by its URL host, in lowercase ASCII.
4. r[std-http.url.no-normalize] A provider maps the host no other way: no IDNA mapping and no lookalike normalization.

> **Why.** An ASCII-only host leaves one spelling for each host, so a
> grant and the request it covers always compare the same text.

## Http Errors

Every failure of a request is one error enum:

```text type-fragment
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

1. r[std-http.error.decl-unsupported-setting] `std.http` declares `HttpError` as above. Code imports it, as in `use std.http.HttpError`.
2. r[std-http.error.traits] `HttpError` implements `Eq`, `Debug`, `Display`, and `std.error.Error`.

| Rule | Variant | Means |
| --- | --- | --- |
| r[std-http.error.not-granted] Not granted | `NotGranted(host)` | the program's capability grant does not cover the request's host, by [Partial Deny](../cli/command-line.md#partial-deny) |
| r[std-http.error.invalid-url-target] Invalid URL | `InvalidUrl(url)` | Invalid HTTP target, including a URL rejected by `Url::parse` |
| r[std-http.error.dns] DNS | `Dns(host)` | the host name did not resolve |
| r[std-http.error.connect] Connect | `Connect(message)` | no connection was made, or it failed before the whole response arrived |
| r[std-http.error.tls] TLS | `Tls(message)` | the TLS handshake or a certificate check failed |
| r[std-http.error.timeout] Timeout | `Timeout` | the request took longer than its timeout |
| r[std-http.error.redirect-argument-limit] Redirects | `TooManyRedirects(url)` | the response exceeded a positive `send!` redirect limit; `url` is the last target |
| r[std-http.error.other] Other | `Other(message)` | any other failure, with the provider's message |
| r[std-http.error.status-response-value] Status | `Status(response)` | `Response.ok` found a status from 400 to 599, retaining the whole response |
| r[std-http.error.invalid-content-encoding] Invalid content encoding | `InvalidContentEncoding(encoding)` | a response content coding was unsupported or malformed; `encoding` names the coding |
| r[std-http.error.output-too-large] Output too large | `OutputTooLarge` | a decoded response would exceed 64 MiB |
| r[std-http.error.unsupported-setting] Unsupported setting | `UnsupportedSetting(name)` | the provider cannot honour a [transport setting](#transport-settings); `name` is that setting's stable name |

3. r[std-http.error.not-granted.plain] The `Display` text of `NotGranted(host)` is `http access to HOST is not granted`, with the host for `HOST`.
4. r[std-http.error.status.safe-response-text] `Status(response)` displays `HTTP status STATUS for URL`, with the response status and its URL before any query or fragment.
5. r[std-http.error.status.no-response-secrets] The status error's `Display` text contains no response body or header values.
6. r[std-http.error.transient-borrowed] `HttpError.is_transient(&self) -> bool` returns true for `Timeout` and `Connect` errors.
7. r[std-http.error.transient-status-codes] A `Status` error is transient for 408, 429, 500, 502, 503, and 504.
8. r[std-http.error.permanent-kinds] `is_transient` returns false for every other error.
9. r[std-http.error.invalid-url-display] `InvalidUrl(url)` displays `invalid URL: URL` unless the input contains user-info.
10. r[std-http.error.invalid-url-user-info] User-info errors instead omit credentials from Display and recommend the Authorization header, including errors converted from `UrlError`.
11. r[std-http.error.invalid-header-display] `InvalidHeader(name)` displays `invalid header NAME`, using its header name.
12. r[std-http.error.body-display] `Body(error)` displays the body error's Display text.
13. r[std-http.error.from-body] `From[BodyError] for HttpError` wraps its input in `HttpError.Body`.
14. r[std-http.error.invalid-content-encoding-display] `InvalidContentEncoding(encoding)` displays `invalid HTTP content encoding ENCODING`, using `encoding` for `ENCODING`.
15. r[std-http.error.output-too-large-display] `OutputTooLarge` displays `the decoded HTTP response exceeds 64 MiB`.
16. r[std-http.error.unsupported-setting-display] `UnsupportedSetting(name)` displays `HTTP setting is not supported by this host: NAME`, using `name` for `NAME`.

## Sending

`Http` sends one request and completes with the whole response, with status and body available separately:

```text complete std/http/scripted-http/http-scripted-provider.hd
use std.http.{Http, HttpError, get}

fn latest_release!(repo: string) -> Result[string, HttpError] $ Http:
    response := get!("https://api.github.com/repos/${repo}/releases/latest")?
    if response.status != .Ok:
        return .Err(.Other("status ${response.status.code()}"))
    .Ok(response.text()?)
```

1. r[std-http.trait.decl-borrowed-request] `std.http` declares `Http` with `fn send!(&mut self, request: &Request, redirects: usize) -> Result[Response, HttpError]`. Code imports it, as in `use std.http.Http`.
2. r[std-http.send.borrowed-request] `send!(request, redirects)` sends the borrowed request and completes with the whole response.
3. r[std-http.send.status] Every status, 404 and 500 included, is an `.Ok` response, and the caller reads it from `status`.
4. r[std-http.send.redirect-argument] `send!` follows at most its `redirects` argument redirects.
5. r[std-http.send.redirect.cross-host] Before it follows a redirect to another hostname, `send!` removes the request's `Authorization` and `Cookie` headers.
6. r[std-http.send.redirect.body] A redirect that changes the method to `Get` removes the body and its `Content-Type`, `Content-Length` and `Transfer-Encoding` headers.
7. r[std-http.send.provider-timeout] A host request exceeding the provider's default timeout completes with `.Err(HttpError.Timeout)`.
8. r[std-http.send.timeout.whole] A timeout covers the whole request, every redirect included.
9. r[std-http.send.cancel] Cancelling the suspension of `send!` aborts the request, by [`req.cancel.external-abort`](../lang/11-requirements-and-suspension.md#r-req.cancel.external-abort).
10. r[std-http.send.cancel.close] Aborting a request closes its connection.
11. r[std-http.send.mut-ref.reference-values] `send!` takes `&mut self`, so `Http` is a mutable requirement trait, `$.use(Http)` is a `&mut dyn Http` by [`req.ref.use.reference-values`](../lang/11-requirements-and-suspension.md#r-req.ref.use.reference-values), and a provider may record what it sends.
12. r[std-http.bodies.read-once-buffer] A body holds a whole byte sequence or a stream behind read-once state; a sent request body is whole.
13. r[std-http.helper.get.parsed-response] `get!(url: string) -> Result[Response, HttpError] $ Http` parses the URL, sends a GET, and checks `ok()`.
14. r[std-http.helper.get-post] The free request helpers are `get!` and `post!`; free `send!`, `get_text!`, and `post_json!` are not exported.

15. r[std-http.helper.post-json-checked] `post![T < Serialize](url: string, value: T) -> Result[Response, HttpError] $ Http` parses the URL, sends JSON, and checks `ok()`.
15. r[std-http.send.header-validation] Sending rejects invalid header names and CR or LF in header values as `HttpError.InvalidHeader(name)` before transport.
15. r[std-http.send.cookie-validation] Sending rejects invalid typed cookie components as `HttpError.InvalidHeader(name)` before transport.
15. r[std-http.send.mutated-url] Sending revalidates a URL's public fields, rejecting invalid HTTP targets as `HttpError.InvalidUrl(url)`.

> **Why.** A status is data about a request that worked, as with `fetch`
> and Go, and as a non-zero exit status is for `Process`. Header pairs
> keep a repeated header, which a map would lose.

## Transport Settings

A transport setting derives a new `Http` provider that resolves, verifies
TLS, or times each phase of a request differently. The provider it came
from is unchanged:

```hd complete
use std.http.{Certificate, Http, HttpConfigError, HttpError, Request, Response}
use std.task.{apply, timeout}
use std.time.{Clock, s}

fn internal_transport(root_pem: string) -> Result[*mut dyn Http, HttpConfigError] $ Http:
    root := Certificate::from_pem(root_pem)?
    .Ok($.use(Http).tls(roots=[root]).connect_timeout(2s).response_header_timeout(5s))

fn fetch_internal!(request: Request, root_pem: string) -> Result[Response, HttpError] $ Http + Clock:
    transport := match internal_transport(root_pem):
        .Ok(transport) => transport
        .Err(error) => return .Err(.Other("$error"))
    $.with(Http=transport):
        apply!(timeout(10s)):
            $.use(Http).send!(&request, 10)
```

### Setting Values

A setting value is checked when it is made, before any provider uses it:

```text illustrative-pseudocode
dns_servers(["10.0.0.2", "fe80::1"])     # .Ok
dns_servers(["dns.internal"])            # .Err(.InvalidDnsServer("dns.internal"))
root := Certificate::from_pem(root_pem)?
id := Identity::from_pem(chain_pem, key_pem)?
```

1. r[std-http.settings.dns-servers] `dns_servers(servers: List[string]) -> Result[DnsResolver, HttpConfigError]` returns a `DnsResolver` holding `servers` when each entry is a literal IPv4 or IPv6 address.
2. r[std-http.settings.dns-servers.literal] A literal address has no brackets, port, or zone. An IPv4 address is four decimal octets without leading zeros.
3. r[std-http.settings.dns-servers.invalid] Otherwise `dns_servers` returns `.Err(HttpConfigError.InvalidDnsServer(server))` for the first entry that is not a literal address.
4. r[std-http.settings.certificate] `Certificate::from_pem(pem: string) -> Result[Certificate, HttpConfigError]` accepts text that is exactly one PEM `CERTIFICATE` block. Otherwise it returns `.Err(HttpConfigError.InvalidCertificate)`.
5. r[std-http.settings.identity] `Identity::from_pem(certificate_chain: string, private_key: string) -> Result[Identity, HttpConfigError]` accepts a chain of one or more PEM `CERTIFICATE` blocks and one private key block.
6. r[std-http.settings.identity.key-labels] The private key block is labeled `PRIVATE KEY`, `RSA PRIVATE KEY`, or `EC PRIVATE KEY`.
7. r[std-http.settings.identity.invalid] Any other chain or key text returns `.Err(HttpConfigError.InvalidIdentity)`.
8. r[std-http.settings.pem] PEM text is a sequence of RFC 7468 blocks and blank lines. Each block's body lines, joined, must be nonempty padded standard base64.
9. r[std-http.settings.pem.structure] The constructors check this structure only. A host reports a root or identity it cannot use, including a key that does not match its chain, as `HttpError.Tls(message)` when it sends.
10. r[std-http.settings.value-traits] `DnsResolver` and `Certificate` implement `Debug` and `Eq`. Their fields are private.
11. r[std-http.settings.identity.no-traits] `Identity` has private fields and implements none of `Debug`, `Eq`, `Serialize`, or `Deserialize`.

12. r[std-http.settings.config-error] `std.http` declares the enum `HttpConfigError` with the variants and Display texts below.

| Variant | Display text |
| --- | --- |
| `InvalidDnsServer(server: string)` | `invalid DNS server: SERVER` |
| `InvalidCertificate` | `invalid PEM certificate` |
| `InvalidIdentity` | `invalid PEM client identity` |

13. r[std-http.settings.config-error.traits] `HttpConfigError` implements `Eq`, `Debug`, `Display`, and `std.error.Error`.

### Deriving A Provider

`Http` declares six setting methods. Each takes `&self` and returns a new
`*mut dyn Http`:

```text illustrative-pseudocode
base := $.use(Http)
fast := base.connect_timeout(1s)
slow := base.connect_timeout(10s)          # base and fast are unchanged
both := fast.response_header_timeout(5s)   # keeps the 1s connect timeout
```

1. r[std-http.settings.methods] `Http` declares the setting methods below, each returning `*mut dyn Http`.

| Method | Setting | Stable name |
| --- | --- | --- |
| `resolver(&self, resolver: DnsResolver)` | DNS servers for every host name | `resolver` |
| `tls(&self, roots: List[Certificate] = [], identity: Identity? = .None)` | extra trusted roots and a client identity | `tls.roots`, `tls.identity` |
| `connect_timeout(&self, limit: Duration)` | the connect phase | `connect_timeout` |
| `tls_handshake_timeout(&self, limit: Duration)` | the TLS handshake phase | `tls_handshake_timeout` |
| `response_header_timeout(&self, limit: Duration)` | the response header phase | `response_header_timeout` |
| `body_read_timeout(&self, limit: Duration)` | the body read phase | `body_read_timeout` |

2. r[std-http.settings.immutable] A setting method never changes its receiver. Two providers derived from one receiver keep independent settings.
3. r[std-http.settings.compose] A derived provider keeps every setting of its receiver and replaces the one its method sets.
4. r[std-http.settings.replace] A later call for the same setting replaces the earlier value. A later `tls` replaces both the roots and the identity.
5. r[std-http.settings.host-derived] A provider derived from a host's `Http` sends through that host with the same grant. It never retains the receiver's local reference.
6. r[std-http.settings.carried] A derived host provider's settings travel with each request it sends, and never in the public `Request`.
7. r[std-http.settings.default-unsupported] Each setting method has a default body. The provider it returns answers every `send!` with `.Err(HttpError.UnsupportedSetting(name))`, and never calls the provider it was derived from.
8. r[std-http.settings.default-name] The default `resolver` and each default timeout method use their stable name. The default `tls` uses `tls.identity` when it has an identity and no roots, and `tls.roots` otherwise.
9. r[std-http.settings.no-client-setting] `Client` and `Request` have no setting methods. A client sends through whichever provider covers its `send!`.

### Phase Timeouts

A phase timeout bounds one phase of each redirect hop, as the host measures it:

```text illustrative-pseudocode
$.with(Http=$.use(Http).connect_timeout(2s).body_read_timeout(20s)):
    apply!(timeout(30s)):     # the whole send, every redirect included
        client.send!(&request)?
```

1. r[std-http.settings.phase-timeouts] Each timeout setting bounds the phase from its start to its end below.

| Setting | Starts | Ends |
| --- | --- | --- |
| `connect_timeout` | before the DNS lookup | when the TCP connection is made |
| `tls_handshake_timeout` | after the TCP connection of an HTTPS hop | when TLS is ready |
| `response_header_timeout` | after the request is written | when the response headers are complete |
| `body_read_timeout` | after the response headers | when the whole body is buffered |

2. r[std-http.settings.timeout-error] A phase that outlasts its timeout ends the request with `.Err(HttpError.Timeout)`.
3. r[std-http.settings.zero-timeout] A zero phase timeout expires as soon as its phase starts.
4. r[std-http.settings.per-hop] Each redirect hop restarts the timer of every phase it has.
5. r[std-http.settings.reused-connection] A hop on a reused connection has no connect or TLS handshake phase.
6. r[std-http.settings.whole-operation] A phase timeout never bounds a whole send. A caller bounds a whole send, every redirect included, with `std.task.timeout` through `std.task.apply!`.

### TLS And DNS

TLS settings and a resolver let one provider reach a private service:

```text illustrative-pseudocode
cluster := $.use(Http)
    .resolver(dns_servers([cluster_dns])?)
    .tls(roots=[cluster_ca], identity=.Some(workload_id))
```

1. r[std-http.settings.tls.extend] Extra roots extend the host's default trusted roots for each HTTPS hop. They never replace them.
2. r[std-http.settings.tls.identity] The identity is the client certificate chain and key that the host presents in each HTTPS hop's handshake.
3. r[std-http.settings.resolver] A provider derived with `resolver` resolves each hop's host name with its DNS servers instead of the host's resolver.
4. r[std-http.settings.resolver.no-grant] `dns_servers` grants no authority. A host sends a DNS query only to a resolver address that its grant allow-lists.

### Host Support

A host that cannot honour a setting refuses the request instead of
sending it without the setting:

```text illustrative-pseudocode
match transport.send!(&request, 10):
    .Err(.UnsupportedSetting(name)) => "this host cannot honour $name"
    .Err(error) => "$error"
    .Ok(response) => "status ${response.status.code()}"
```

1. r[std-http.settings.preflight] A host checks each setting a request changes before any DNS lookup or connection. A setting it cannot honour returns `.Err(HttpError.UnsupportedSetting(name))`.
2. r[std-http.settings.never-ignored] A host never sends a request while ignoring one of its settings.
3. r[std-http.settings.unsupported-name] With several unsupported settings, `name` is the first in this order: `resolver`, `tls.roots`, `tls.identity`, `connect_timeout`, `tls_handshake_timeout`, `response_header_timeout`, `body_read_timeout`.
4. r[std-http.settings.host-support] Each host honours the settings marked Support below, and rejects the others by `std-http.settings.preflight`.

| Host | DNS | Roots | Identity | Connect | TLS handshake | Headers | Body read |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Node | Reject | Support | Support | Support | Support | Support | Support |
| Native CLI | Reject | Support | Support | Support | Support | Support | Support |
| Browser | Reject | Reject | Reject | Reject | Reject | Reject | Reject |
| Cloudflare SDK | Reject | Reject | Reject | Reject | Reject | Reject | Reject |
| Vercel and Node server SDK | Reject | Reject | Reject | Reject | Reject | Reject | Reject |

5. r[std-http.scripted.settings-unsupported] `ScriptedHttp` keeps the default setting methods, so a provider derived from it answers with `UnsupportedSetting`.

> **Note.** Node and the native CLI reject `resolver` until a grant can
> allow-list resolver endpoints. Browser XHR and the Fetch adapters expose
> no resolver, TLS identity, or phase timer.

> **Why.** A security or timing setting that a host silently drops
> promises a guarantee it does not keep. Settings live on the provider,
> which owns the transport, not on `Client`, which owns only cookies and
> redirects.

See also: [Sending](#sending), [Timeout](task.md#timeout),
[Capability Grants](../cli/command-line.md#capability-grants).

## Decoded Responses

A successful host send exposes one bounded decoded representation to every
body reader. Compression is transport policy; no inflater is linked into the
program Wasm.

```hd complete
use std.http.{Http, HttpError, Request}
use std.url.{Url}

fn decoded_text!(url: string) -> Result[string, HttpError] $ Http:
    response := Request::get(Url::parse(url)?).send!()?
    .Ok(response.text()?)
```

1. r[std-http.decode.raw-transport-advertise-default] Before sending a request that has neither `Accept-Encoding` nor `Range`, the Node and native transports add `Accept-Encoding: gzip, deflate` to the wire request.
2. r[std-http.decode.explicit-accept-encoding] An explicit `Accept-Encoding` value is preserved and does not change the decoded-response contract.
3. r[std-http.decode.raw-transport-range-identity] Before sending a request with `Range` and without `Accept-Encoding`, the Node and native transports add `Accept-Encoding: identity` to the wire request.
4. r[std-http.decode.platform-advertise] A Fetch- or XHR-based provider adds no `Accept-Encoding` field because the platform controls compression negotiation.
5. r[std-http.decode.provider-request-headers] An `Http` provider, including `ScriptedHttp`, receives exactly the request headers the caller wrote.
6. r[std-http.decode.portable-codings] A raw-transport host recognizes the response content codings `gzip`, zlib-wrapped `deflate`, and `identity`; raw DEFLATE is not `deflate`.
7. r[std-http.decode.all-content-encoding-fields] A raw-transport host parses every comma-separated token of every `Content-Encoding` field.
8. r[std-http.decode.stacked-reverse] A raw-transport host validates the complete coding stack, then decodes supported stacked codings in reverse order.
9. r[std-http.decode.no-partial-stack] If any coding in a stack is unsupported, sending returns `HttpError.InvalidContentEncoding(encoding)` without applying a supported part of the stack or constructing a `Response`.
10. r[std-http.decode.corrupt] A malformed, truncated, or checksum-invalid supported stream returns `HttpError.InvalidContentEncoding(encoding)` without constructing a `Response`.
11. r[std-http.decode.gzip-members] A gzip response may contain concatenated members; their decoded bytes are concatenated and every member trailer is checked.
12. r[std-http.decode.normalize-headers] After decoding a response with `Content-Encoding`, the provider removes every `Content-Encoding` and `Content-Length` field because they described the encoded representation.
13. r[std-http.decode.cap] A provider eagerly buffers at most 64 MiB of decoded response bytes. Exactly 67,108,864 bytes succeeds; the next byte returns `HttpError.OutputTooLarge` without a `Response`.
14. r[std-http.decode.all-body-readers] `Response.bytes`, `text`, `json`, and `form` all read the same bounded decoded body.
15. r[std-http.decode.bodyless] A response to `HEAD`, or with status 1xx, 204, or 304, has no body to decode.
16. r[std-http.decode.platform-decoded] A Fetch- or XHR-based provider treats the platform's response bytes as decoded, enforces the 64 MiB cap, and removes stale `Content-Encoding` and `Content-Length` fields.
17. r[std-http.decode.scripted] `ScriptedHttp` treats each queued response as already decoded and performs no compression work.

> **Why.** Validating a whole stack before decoding prevents a partially
> transformed body whose remaining header no longer describes its bytes. The
> host owns buffering and decoding so programs that do not send HTTP link no
> decompressor.

## Status And JSON

`Response.ok()` checks 400–599 while preserving the whole response in the
error; the free `get!` calls it automatically:

```text complete std/http/status-and-json/http-json.hd
use std.error.Error
use std.http.{Http, HttpError, Request, get}
use std.url.{Url}
use std.encoding.{Deserialize, Serialize}

@derive(Serialize)
struct NewUser:
    name: string

@derive(Deserialize)
struct Created:
    id: i64

fn notes!() -> Result[string, HttpError] $ Http:
    .Ok(get!("https://example.com/notes.txt")?.text()?)   # a 404 is .Err(HttpError.Status(response))

fn create!(name: string) -> Result[Created, *dyn Error] $ Http:
    request := Request::post(Url::parse("https://example.com/users")?).set_json(NewUser { name: name })
    .Ok(request.send!()?.ok()?.json::[Created]()?)              # a bad body is a BodyError.Json
```

1. r[std-http.response.ok.borrowed-retained] `Response.ok(&self) -> Result[Response, HttpError]` copies the whole response into `Err(Status(response))` for codes 400–599, or `Ok(response)` otherwise.
2. r[std-http.response.json-read-once] `Response.json[T < Deserialize](&self) -> Result[T, BodyError]` delegates to `body.json[T]` without checking status.
3. r[std-http.response.body-errors-propagate] A function that sends and decodes propagates both errors with `?` into an error type covering both, such as `*dyn Error` ([`expr.try.convert`](../lang/05-expressions.md#r-expr.try.convert)).

> **Why.** Builder and provider `send!` calls keep every status available
> ([`std-http.send.status`](#r-std-http.send.status)). `Response.ok()` checks
> explicitly, as reqwest's `error_for_status` does; the free `get!` checks by default.
> Retaining the response lets a caller decode an API's error body.

## Scripted Http

`ScriptedHttp` is the deterministic `Http` provider. It consumes replies queued
for each URL, and records every request:

```text complete std/http/scripted-http/http-scripted-provider.hd
use std.http.{Http, Response, ScriptedHttp, get}
fn status!(url: string) -> u16 $ Http:
    match get!(url):
        .Ok(response) => response.status.code()
        .Err(_) => 0

tests:
    use std.testing.assert_equal

    it("reads the scripted status"):
        http := ScriptedHttp::new()
        http.reply("https://example.com/", .Ok(Response::status(.NoContent)))
        $.with(Http=http):
            assert_equal(status!("https://example.com/"), 204, reason="scripted")
        assert_equal(http.received().len(), 1, reason="one request")
```

1. r[std-http.scripted.decl] `std.http` declares `ScriptedHttp`, which implements `Http` and `Debug`, with private fields. Code imports it, as in `use std.http.ScriptedHttp`.
2. r[std-http.scripted.new-empty] `ScriptedHttp::new() -> *mut ScriptedHttp` returns a new provider with no replies and no received requests.
3. r[std-http.scripted.reply-captured] `reply(&mut self, url: string, result: Result[Response, HttpError]) -> void` appends a result for that URL.
4. r[std-http.scripted.key-url-display] Replies match the complete request URL Display text exactly, whatever the request method.
5. r[std-http.scripted.queue-order] Sends consume queued results in insertion order, independently for each URL.
6. r[std-http.scripted.repeat-last] After a URL's queued results have been consumed, further sends repeat its last result.
7. r[std-http.scripted.error-values] A queued error retains its value, except that `Status(response)` gets a fresh response body for each delivery.
8. r[std-http.scripted.raw-status] Every status of a queued successful response is returned as `.Ok`, without a status check.
9. r[std-http.scripted.missing-reply] A URL without a reply returns `.Err(HttpError.Connect("ScriptedHttp has no response for URL"))`, substituting its full URL.
10. r[std-http.scripted.received-bodies] `received(&self) -> List[Request]` returns validated requests in order with independent unread body snapshots, including unanswered requests.
11. r[std-http.scripted.no-host] A `ScriptedHttp` opens no connection.
12. r[std-http.scripted.reply-body-snapshot] Registering a response copies its body payload into the reply queue without marking the caller's body used.
13. r[std-http.scripted.delivery-body-fresh] Every scripted response delivery, including a repeated last reply, receives a fresh unread `Body`.
14. r[std-http.scripted.reply-used-panic] Registering a used body panics with `ScriptedHttp.reply: the response body was already read`. Panic: `explicit-panic`.
15. r[std-http.scripted.status-body-snapshot] Those registration and delivery rules also apply to the response held by a queued `HttpError.Status`.

> **Why.** An unknown URL is an error that names it, not a 404. So a
> route that a test forgot never hides behind a valid status.

## Playground

The playground runs a program in a browser. Its `Http` provider calls the
browser's HTTP facilities:

```text complete std/http/scripted-http/http-scripted-unknown-url.hd
use std.http.{Http, HttpError, get}

fn ping!(url: string) -> string $ Http:
    match get!(url):
        .Ok(response) => "status ${response.status.code()}"
        .Err(.NotGranted(host)) => "the playground grants no ${host}"  # another origin
        .Err(.Connect(_)) => "the browser refused the request"         # a network failure or CORS
        .Err(error) => "${error}"
```

1. r[std-http.playground.origin] The playground binds `Http` with a grant that covers only its own origin, as the browser's same-origin rule does.
2. r[std-http.playground.other-origin] A request to another origin returns `.Err(HttpError.NotGranted(host))`.
3. r[std-http.playground.refused] A request that the browser refuses, for a network failure or by CORS, returns `.Err(HttpError.Connect(message))`.
4. r[std-http.playground.unbound] The playground binds no `Process`, `Sys`, or `Net` provider.
5. r[std-http.playground.zero-redirects-error] A granted browser request with `redirects: 0` returns `.Err(HttpError.Other("the browser host cannot stop redirects"))` before sending.

> **Why.** A browser can't tell a CORS refusal from a network failure, so
> neither can the provider. The playground needs no grant table: the
> browser's own rule decides.

### Waiting In The Playground

A [`block_on`](../lang/11-requirements-and-suspension.md#r-req.drive.block-on.signature)
call in the playground may have to wait for the host, as for a response
to `get!`. How it waits depends on the browser:

| Browser | A `block_on` that waits on the host |
| --- | --- |
| has JavaScript Promise Integration | waits for the host operation, as on any other host |
| lacks it | completes an HTTP request as a synchronous same-origin request, and panics for any other host operation |

1. r[std-http.playground.block-on.jspi] In a browser with JavaScript Promise Integration, a `block_on` call in the playground waits for each host operation it needs.
2. r[std-http.playground.block-on.sync] In a browser without it, an `Http` request that a `block_on` call waits on is made as a synchronous same-origin request.
3. r[std-http.playground.block-on.other] In such a browser, a `block_on` call that must wait on any other host operation panics, with a message that names the operation. Panic: `host-contract`.

```hd complete
use std.http.{Http, get}
use std.task.block_on

fn status_of(url: string) -> string $ Http:
    match block_on(get(url)):   # without Promise Integration: a synchronous request
        .Completed(.Ok(response)) => "status ${response.status.code()}"
        .Completed(.Err(error)) => "${error}"
        .Cancelled => "cancelled"
        .Abandoned => "cut short"
```

> **Why.** A browser thread cannot block, so only Promise Integration
> lets Wasm wait for a Promise. Without it, a synchronous request is the
> one wait a browser still offers, and only for HTTP.

See also: [Capability Grants](../cli/command-line.md#capability-grants),
[Process](process.md), [Time](time.md#duration).


## Timeout Conversion

```hd complete
use std.convert.From
use std.http.HttpError
use std.task.TimedOut

fn deadline_error(error: TimedOut) -> HttpError:
    HttpError::from(error)  # .Timeout
```

1. r[std-http.error.from-timed-out] `HttpError` implements `std.convert.From[std.task.TimedOut]`, converting every deadline error to `.Timeout`.

## Wire Host Contract

The host supplies the raw transport through a public trait over wire
messages. The ordinary HTTP adapter translates its responses and errors.

```hd complete
use std.http.{WireHttp, WireHttpError, WireRequest, WireResponse}

struct ExampleHost:
    calls: usize

impl WireHttp for ExampleHost:
    fn send!(&mut self, request: WireRequest) -> Result[WireResponse, WireHttpError]:
        self.calls += 1
        .Ok(WireResponse { status: 200, headers: request.headers, body: request.body, url: request.url })
```

1. r[std-http.wire.host] `std.http.WireHttp` is a public `@host` trait whose host-supplied method exchanges wire messages with the signature below.

| Method | Parameter | Result |
| --- | --- | --- |
| `send!(&mut self, request)` | `request: WireRequest` | `Result[WireResponse, WireHttpError]` |

2. r[std-http.wire.error] `std.http.WireHttpError` carries the transport failures and payloads in the following table.

| Variant | Payload |
| --- | --- |
| `NotGranted` | `host: string` |
| `InvalidUrl` | `url: string` |
| `Dns` | `host: string` |
| `Connect` | `message: string` |
| `Tls` | `message: string` |
| `Timeout` | none |
| `TooManyRedirects` | `url: string` |
| `Other` | `message: string` |
| `Status` | `response: WireResponse` |
| `InvalidHeader` | `name: string` |
| `Body` | `error: BodyError` |
| `InvalidContentEncoding` | `encoding: string` |
| `OutputTooLarge` | none |
| `UnsupportedSetting` | `name: string` |

> **Why.** A host declaration must be public, and the ordinary HTTP adapter
> imports its transport trait and error from another std module.

See also: [Wire Messages And Conversion](#wire-messages-and-conversion),
[Package Host Declarations](../cli/command-line.md#package-host-declarations).

## Wire Messages And Conversion

`std.http` exchanges byte messages with its host in both directions.
The client sends a `WireRequest` and receives a `WireResponse`.
A server source receives a `WireRequest` and replies with a `WireResponse`.
Conversions use public `std.http` message types.

```hd complete
use std.http.{Response, request_from_wire, response_to_wire}
use std.http.WireRequest

pub fn main() -> void:
    wire := WireRequest { method: .Get, url: "https://example.test/" }
    request := request_from_wire(wire).expect("valid request URL")
    response := Response::status(.Ok).set_bytes(request.url.path.to_utf8())
    _ := response_to_wire(&response).expect("valid response with an unread body")
```

1. r[std-http.wire.identity] `std.http.WireIdentity` has public `certificate_chain: string` and `private_key: string` fields.
2. r[std-http.wire.request] `std.http.WireRequest` has the public fields in the following table, with the listed defaults.

| Field | Type | Default |
| --- | --- | --- |
| `method` | `std.http.Method` | required |
| `url` | `string` | required |
| `headers` | `List[(string, string)]` | `[]` |
| `body` | `List[u8]` | `[]` |
| `redirects` | `usize` | `0` |
| `dns_servers` | `List[string]?` | `.None` |
| `tls_roots` | `List[string]` | `[]` |
| `tls_identity` | `WireIdentity?` | `.None` |
| `connect_timeout` | `std.time.Duration?` | `.None` |
| `tls_handshake_timeout` | `std.time.Duration?` | `.None` |
| `response_header_timeout` | `std.time.Duration?` | `.None` |
| `body_read_timeout` | `std.time.Duration?` | `.None` |

3. r[std-http.wire.response] `std.http.WireResponse` has the public fields in the following table, with the listed defaults.

| Field | Type | Default |
| --- | --- | --- |
| `status` | `u16` | required |
| `headers` | `List[(string, string)]` | `[]` |
| `body` | `List[u8]` | `[]` |
| `url` | `string` | `""` |

The conversion functions are in `std.http`, with these signatures.

| Function | Parameter | Result |
| --- | --- | --- |
| `request_from_wire` | `request: std.http.WireRequest` | `Result[Request, HttpError]` |
| `response_to_wire` | `response: &Response` | `Result[std.http.WireResponse, HttpError]` |

4. r[std-http.wire.request-from] `request_from_wire` parses the wire URL with `Url::parse` and preserves the method, header pairs, and body bytes.
5. r[std-http.wire.response-to] `response_to_wire` validates headers before reading the shared body once, returning any header or body error.
6. r[std-http.wire.response-to.values] A successful conversion preserves the status code, header pairs, and body bytes, with the response URL's text or `""` when absent.

> **Why.** A server package outside std follows the same module visibility rules as an application.
> These public values and conversions let packages such as [hd-server-sdk](https://github.com/HerringtonDarkholme/hd-server-sdk) implement servers.

## Serving

`serve!` runs a handler for every request a server provider admits, until
the provider stops. The handler is an ordinary function from `Request` to
`Response`; shared state is an effect the caller provides.

```hd complete std/http/serving/scripted-server.hd
use std.http.{HttpServer, Request, Response, ServerError, serve}

fn hello!(_request: Request) -> Response:
    Response::status(.Ok).set_text("hello")

pub fn run!() -> Result[void, ServerError] $ HttpServer:
    serve!(hello)
```

1. r[std-http.serve.decl] `std.http` declares `serve![$ R](handler: fn!(Request) -> Response $ R + RequestInfo) -> Result[void, ServerError] $ R + HttpServer`.
2. r[std-http.serve.start] `serve!` calls the provider's `start!` once, before any other call; a `start!` error is returned and no request is accepted.
3. r[std-http.serve.workers] `serve!` runs one worker loop per request of `concurrency` in the limits `start!` returns, and at least one.
4. r[std-http.serve.worker-loop] A worker accepts a request, handles it, and calls `finish` for it before it accepts the next.
5. r[std-http.serve.release-order] `finish` runs once per accepted request, after its response is sent and every cleanup of its handler and its `wait_until` work has ended.
6. r[std-http.serve.stop] A worker ends when `accept!` returns `.None`; `serve!` returns `.Ok(())` once every worker has ended without an error.
7. r[std-http.serve.accept-error] An `accept!` error ends its worker; after every worker has ended, `serve!` returns the error of the first worker that failed.
8. r[std-http.serve.caller-providers] The handler call is made when the request is accepted, so it binds the providers of the `serve!` call, and `RequestInfo` for its request.
9. r[std-http.serve.scoped-providers] When `providers(id)` returns `.Some`, its `Http`, `Clock` and `Console` replace the caller's for that handler call and its cleanup.
10. r[std-http.serve.deadline] A handler that has not returned the request's `budget` after it was accepted is cancelled, and the response is 504 with the text body `request timed out`.
11. r[std-http.serve.cleanup] A cancelled handler's cleanup that has not ended `cleanup` after the cancel is abandoned.
12. r[std-http.serve.cancelled] When `cancelled!(id)` completes before the handler returns, the handler is cancelled with the same cleanup bound, and `serve!` sends no response.
13. r[std-http.serve.respond-error] A `respond!` error other than `Expired` ends the request `Failed`, ends its worker, and is returned by `serve!` as an `accept!` error is.
14. r[std-http.serve.expired] A `respond!` error `Expired` is not an error of `serve!`: its worker accepts the next request.
15. r[std-http.serve.request-end] Pass `Failed` to `finish` if a response began but was not sent whole. Otherwise pass `Abandoned` for interrupted cleanup or `Completed` for every remaining case.
16. r[std-http.serve.clock] The deadline, cleanup and `after` bounds run on the clock `clock(id)` returns for the request.
17. r[std-http.serve.provider-calls] `serve!` calls the provider through its installed `HttpServer`, so calls from several workers wait at once without a borrow conflict.

> **Why.** Under hd-server-sdk's lease, the timeout owns the handler.
> Racing `cancelled!` can stop the handler early. The lease releases the request last.
> The provider answers cancelled requests because only it knows whether the client remains connected.

A server entry point can report a listen failure separately from other
errors:

```hd complete
use std.console.Console
use std.http.{HttpServer, Request, Response, ServerError, serve}

fn hello!(_request: Request) -> Response:
    Response::status(.Ok).set_text("hello")

## The whole program is `pub fn main!() -> void $ HttpServer` with this body.
pub fn run_hello!() -> void $ HttpServer:
    serve!(hello).expect("server")

## The same, telling a port clash apart from other failures.
pub fn run_hello_verbose!() -> void $ HttpServer + Console:
    match serve!(hello):
        .Ok(()) => println("stopped")
        .Err(.Listen(address, message)) => println("cannot listen on $address: $message")
        .Err(error) => println("$error")
```

### State as an Effect

The caller installs one store for every request. The same handler runs
against a fake server in tests, including its work after the response:

```hd complete
use std.console.Console
use std.encoding.{Deserialize, Serialize}
use std.http.{
    HttpServer,
    Request,
    RequestInfo,
    Response,
    ScriptedServer,
    ServerError,
    ServerLimits,
    serve,
}
use std.url.Url

@derive(Debug, Eq, Serialize, Deserialize)
pub struct Todo:
    pub id: string
    pub title: string
    pub done: bool = false

@derive(Deserialize)
struct NewTodo:
    title: string

## Where todos live: a map in memory locally, a KV store or database when deployed, a fake in tests.
pub trait Store:
    fn get!(&mut self, id: string) -> Todo?
    fn put!(&mut self, todo: Todo) -> void
    fn next_id!(&mut self) -> string

pub struct MemoryStore:
    todos: Map[string, Todo] = {}
    count: u64 = 0

impl Store for MemoryStore:
    fn get!(&mut self, id: string) -> Todo?:
        self.todos.get(&id).copied()

    fn put!(&mut self, todo: Todo) -> void:
        self.todos[todo.id] = todo

    fn next_id!(&mut self) -> string:
        self.count += 1
        "${self.count}"

# Routing is a `match` on the method and the path's segments.
fn todos!(request: Request) -> Response $ Store + Console + RequestInfo:
    let segments: List[string] = request.url.path.split("/").collect()
    match (request.method, segments.get(1), segments.get(2)):
        (.Get, .Some("todos"), .Some(id)) =>
            match $.use(Store).get!(id):
                .Some(todo) => Response::status(.Ok).set_json(todo)
                .None => Response::status(.NotFound)
        (.Post, .Some("todos"), .None) =>
            input := match request.json::[NewTodo]():
                .Ok(input) => input
                .Err(_) => return Response::status(.BadRequest) # TooLarge would be 413
            todo := Todo { id: $.use(Store).next_id!(), title: input.title }
            $.use(Store).put!(todo)
            who := $.use(RequestInfo).client_address().unwrap_or("unknown")
            $.use(RequestInfo).wait_until(audit(who, todo.id)) # after the response
            Response::status(.Created).set_json(todo)
        _ => Response::status(.NotFound)

fn audit!(who: string, id: string) -> void $ Console:
    println("created $id for $who")

## `main!` picks the real providers; each request reaches the same store.
pub fn run_todos!() -> Result[void, ServerError] $ HttpServer + Console:
    server := $.use(HttpServer).with_limits(ServerLimits { concurrency: 16 })
    $.with(Store=box(MemoryStore {}), HttpServer=server):
        serve!(todos)

tests:
    use std.console.MemoryConsole
    use std.testing.{assert, assert_equal}

    fn post(path: string, json: string) -> Request:
        url := Url::parse("http://localhost$path").expect("fixture URL")
        Request::post(url).set_header(.ContentType, "application/json").set_bytes(json.to_utf8())

    it("creates a todo, then reads it back"):
        server := ScriptedServer::new()
        server.send(post("/todos", "{\"title\":\"milk\"}"), client_address=.Some("203.0.113.7"))
        server.send(Request::get(Url::parse("http://localhost/todos/1").expect("fixture URL")))
        console := MemoryConsole::new()
        $.with(HttpServer=server, Store=box(MemoryStore {}), Console=console):
            assert(serve!(todos).is_ok(), reason="the queue ends, so the server stops")
        answers := server.responses()
        assert_equal(answers[0].status.code(), 201, reason="created")
        assert_equal(
            answers[1].json::[Todo]().ok(),
            .Some(Todo { id: "1", title: "milk" }),
            reason="the same store served both requests",
        )
        assert_equal(
            console.output(),
            ["created 1 for 203.0.113.7\n"],
            reason="the audit ran after the response",
        )
```

### Request Context

`RequestInfo` is the context of the request being handled. `serve!`
provides it to each handler call, so `main` provides only `R`.

```hd complete std/http/serving/request-info.hd
use std.console.Console
use std.http.{Request, RequestInfo, Response}

fn audit!(who: string) -> void $ Console:
    println("visit from $who")

fn visit!(_request: Request) -> Response $ Console + RequestInfo:
    who := $.use(RequestInfo).client_address().unwrap_or("unknown")
    $.use(RequestInfo).wait_until(audit(who))
    Response::status(.NoContent)
```

1. r[std-http.request-info.decl] `std.http` declares the trait `RequestInfo` with the methods in the following table.

| Method | Result |
| --- | --- |
| `client_address(&self)` | `string?`, the peer's IP address, `.None` when the provider does not expose it |
| `deadline(&self)` | `Instant`, when the handler is cancelled and the client gets 504 |
| `wait_until(&mut self, work: Suspend[void])` | `void` |

2. r[std-http.request-info.client-address] `client_address()` returns the `client_address` of the request's `Incoming`.
3. r[std-http.request-info.deadline] `deadline()` returns the request clock's monotonic reading when the request was accepted, plus its `budget`.
4. r[std-http.request-info.wait-until] `wait_until(work)` adds `work` to the request: it starts when the handler has returned and runs beside the response.
5. r[std-http.request-info.added-work] Work that a running work adds starts at once, beside the work that added it.
6. r[std-http.request-info.open] A request with `wait_until` work is released once every work has ended.
7. r[std-http.request-info.after] Work still running `after` past the end of the response is cancelled; its cleanup has the `cleanup` bound.
8. r[std-http.request-info.cancelled] When `cancelled!(id)` completes while the response or its work runs, both are cancelled with the `cleanup` bound.

> **Why.** A suspension binds its providers when it is made, so work made
> in the handler keeps the handler's providers. This is the Workers
> idiom of `ctx.waitUntil`.

### A Request Deadline

A handler can bound an upstream operation by the time left in its request:

```hd complete
use std.http.{HttpServer, Request, RequestInfo, Response, ServerError, serve}
use std.task.{TimedOut, apply, timeout}
use std.time.{Clock, monotonic, s, sleep}

fn quote!(_request: Request) -> Response $ Clock + RequestInfo:
    left := $.use(RequestInfo).deadline().since(monotonic())
    result := apply!(
        timeout(left),
        work=fn!() -> Result[string, TimedOut] $ Clock: .Ok(slow_price!())
    )
    match result:
        .Ok(price) => Response::status(.Ok).set_text(price)
        .Err(_) => Response::status(.ServiceUnavailable)

fn slow_price!() -> string $ Clock:
    sleep!(s(2))
    "42.00"

pub fn run_quotes!() -> Result[void, ServerError] $ HttpServer + Clock:
    serve!(quote)
```

### Server Limits

```hd complete
use std.http.ServerLimits

fn serial() -> ServerLimits:
    ServerLimits { concurrency: 1 }
```

`ServerLimits` holds the bounds a provider enforces before or around the
handler. A provider's `with_limits` derives a provider with other limits.

1. r[std-http.limits.decl] `std.http` declares `ServerLimits`, which derives `Debug` and `Eq`, with the public fields and defaults in the following table.

| Field | Type | Default | When it bites |
| --- | --- | --- | --- |
| `concurrency` | `usize` | `64` | one more request gets 503 with `Retry-After: 1` |
| `deadline` | `Duration` | `20s` | the handler is cancelled and the client gets 504 |
| `cleanup` | `Duration` | `100ms` | a cancelled handler's cleanup is abandoned |
| `after` | `Duration` | `30s` | `wait_until` work still running is cancelled |
| `drain` | `Duration` | `10s` | a stop cancels admitted requests still running |
| `body` | `usize` | `1048576` | whole-body readers return `TooLarge` |
| `headers` | `usize` | `65536` | the client gets 431 before the handler |

2. r[std-http.limits.admission] A request that arrives while `concurrency` admitted requests are unfinished gets 503 with `Retry-After: 1`, and no handler runs.
3. r[std-http.limits.budget] A request's `budget` is what is left of `deadline` when it is accepted, measured from its arrival.
4. r[std-http.limits.drain] Once a graceful stop begins, `accept!` returns `.None`; `cancelled!` returns `Stopping` for a request still unfinished `drain` later.
5. r[std-http.limits.stopping-answer] A provider answers 503 to a request that `Stopping` cancelled before its response, and to a request that arrives during a stop.
6. r[std-http.limits.headers] A request whose head is longer than `headers` bytes gets 431, and no handler runs.

### The Server Capability

```hd complete
use std.http.{HttpServer, ServerError, ServerLimits}

fn start!() -> Result[ServerLimits, ServerError] $ HttpServer:
    $.use(HttpServer).start!()
```

`HttpServer` is the capability `serve!` drives. The Node and native hosts provide
it; `ScriptedServer` is its deterministic fake, and any hd value that
implements it is a provider too. Where these hosts listen, and when
they refuse, is CLI tier ([Server Address](../cli/command-line.md#server-address)).

1. r[std-http.server.trait] `std.http` declares the trait `HttpServer` with the methods in the following table.

| Method | Result |
| --- | --- |
| `start!(&mut self)` | `Result[ServerLimits, ServerError]`, the limits in force |
| `accept!(&mut self)` | `Result[Incoming?, ServerError]`, `.None` once a stop has begun |
| `respond!(&mut self, id: RequestId, response: Response)` | `Result[void, ServerError]`, once the whole response is sent |
| `cancelled!(&mut self, id: RequestId)` | `CancelReason`, when the request must stop |
| `finish(&mut self, id: RequestId, end: RequestEnd)` | `void` |
| `clock(&mut self, id: RequestId)` | `*mut dyn Clock`, the request's clock |
| `providers(&mut self, id: RequestId)` | `RequestProviders?`, request-scoped providers |
| `with_limits(&self, limits: ServerLimits)` | `*mut dyn HttpServer` |

2. r[std-http.server.request-id] `RequestId` has the public fields `generation: u64` and `sequence: u64`, and derives `Debug` and `Eq`.
3. r[std-http.server.incoming] `Incoming` has the public fields `id: RequestId`, `request: Request`, `client_address: string?` with default `.None`, and `budget: Duration`.
4. r[std-http.server.cancel-reason] `CancelReason` is an enum with the unit variants `Disconnected`, `Deadline` and `Stopping`, and derives `Debug` and `Eq`.
5. r[std-http.server.request-end] `RequestEnd` is an enum with the unit variants `Completed`, `Failed` and `Abandoned`, and derives `Debug` and `Eq`.
6. r[std-http.server.providers] `RequestProviders` has the public fields `http: *mut dyn Http`, `clock: *mut dyn Clock` and `console: *mut dyn Console`.
7. r[std-http.server.error] `ServerError` is an `@error` enum with the variants in the following table, and derives `Debug` and `Eq`.

| Variant | Payload | Message |
| --- | --- | --- |
| `Listen` | `address: string`, `message: string` | `cannot listen on ADDRESS: MESSAGE` |
| `NotGranted` | `address: string` | `listening on ADDRESS is not granted` |
| `Closed` | none | `the server is closed` |
| `Expired` | none | `the request lease expired` |
| `Other` | `message: string` | the message |

### Wrapping a Provider

An ordinary hd provider can add an access log and forward the request
clock, scoped providers and derived limits to its inner server:

```hd complete
use std.http.{
    CancelReason,
    HttpServer,
    Incoming,
    Request,
    RequestEnd,
    RequestId,
    RequestProviders,
    Response,
    ScriptedServer,
    ServerError,
    ServerLimits,
    serve,
}
use std.time.Clock
use std.url.Url

fn hello!(_request: Request) -> Response:
    Response::status(.Ok).set_text("hello")

pub struct Logged:
    inner: *mut dyn HttpServer
    lines: *mut List[string]

impl HttpServer for Logged:
    fn start!(&mut self) -> Result[ServerLimits, ServerError]:
        limits := self.inner.start!()?
        self.lines.push("start concurrency=${limits.concurrency}")
        .Ok(limits)

    fn accept!(&mut self) -> Result[Incoming?, ServerError]:
        incoming := self.inner.accept!()?
        match &incoming:
            .Some(next) => self.lines.push("${next.id.sequence} ${next.request.url}")
            .None => self.lines.push("stopping")
        .Ok(incoming)

    fn respond!(&mut self, id: RequestId, response: Response) -> Result[void, ServerError]:
        self.lines.push("${id.sequence} ${response.status.code()}")
        self.inner.respond!(id, response)

    fn cancelled!(&mut self, id: RequestId) -> CancelReason:
        reason := self.inner.cancelled!(id)
        self.lines.push("${id.sequence} cancelled ${debug(reason)}")
        reason

    fn finish(&mut self, id: RequestId, end: RequestEnd) -> void:
        if end != .Completed:
            self.lines.push("${id.sequence} ended ${debug(end)}")
        self.inner.finish(id, end)

    fn clock(&mut self, id: RequestId) -> *mut dyn Clock:
        self.inner.clock(id)

    fn providers(&mut self, id: RequestId) -> RequestProviders?:
        self.inner.providers(id)

    fn with_limits(&self, limits: ServerLimits) -> *mut dyn HttpServer:
        box(Logged { inner: self.inner.with_limits(limits), lines: self.lines })

tests:
    use std.testing.assert_equal

    it("logs each served request once"):
        lines := box::[List[string]]([])
        server := ScriptedServer::new()
        server.send(Request::get(Url::parse("http://localhost/").expect("fixture URL")))
        $.with(
            HttpServer=box(
                Logged { inner: server.with_limits(ServerLimits { concurrency: 1 }), lines: lines },
            ),
        ):
            _ := serve!(hello)
        assert_equal(lines.len(), 4, reason="start, accept, respond, and the stop")
```

### Wire Server Contract

A host serves through `WireServer`, a public `@host` trait over wire
messages, as `WireHttp` is for the client. A private hd adapter makes it an
`HttpServer`, so every host runs the same `serve!`.

```hd complete std/http/wire-server/wire-server-host.hd
use std.console.{Console, MemoryConsole}
use std.http.{
    CancelReason,
    Http,
    RequestEnd,
    RequestId,
    ScriptedHttp,
    ServerError,
    ServerLimits,
    WireIncoming,
    WireResponse,
    WireServer,
}
use std.time.{Clock, ManualClock, Timestamp}

struct Closed:
    clock: *mut ManualClock

impl WireServer for Closed:
    fn start!(&mut self, limits: ServerLimits) -> Result[ServerLimits, ServerError]:
        .Ok(limits)
    fn accept!(&mut self) -> Result[WireIncoming?, ServerError]:
        .Ok(.None)
    fn read!(&mut self, _id: RequestId, _max: usize) -> Result[List[u8], ServerError]:
        .Ok([])
    fn respond!(&mut self, _id: RequestId, _head: WireResponse, _more: bool) -> Result[void, ServerError]:
        .Ok(())
    fn write!(&mut self, _id: RequestId, _chunk: List[u8]) -> Result[void, ServerError]:
        .Ok(())
    fn cancelled!(&mut self, _id: RequestId) -> CancelReason:
        .Stopping
    fn finish(&mut self, _id: RequestId, _end: RequestEnd) -> void:
        pass
    fn client(&mut self, _id: RequestId) -> *mut dyn Http:
        ScriptedHttp::new()
    fn clock(&mut self, _id: RequestId) -> *mut dyn Clock:
        self.clock
    fn console(&mut self, _id: RequestId) -> *mut dyn Console:
        MemoryConsole::new()

## One hello round trip against a `WireServer`, as hd-server-sdk's Vercel and Cloudflare adapter tests run it.
pub fn check_host!(host: *mut dyn WireServer) -> Result[void, string]:
    limits := host.start!(ServerLimits {}).map_err(fn(error): "start: $error")?
    if limits.concurrency == 0:
        return .Err("a host admits at least one request")
    let .Some(incoming) = host.accept!().map_err(fn(error): "accept: $error")? else:
        return .Err("no request")
    let mut body = incoming.request.body
    while incoming.more:
        chunk := host.read!(incoming.id, 65536).map_err(fn(error): "read: $error")?
        if chunk.is_empty():
            break
        body.extend(chunk)
    if incoming.scoped:
        _ := host.client(incoming.id)
        _ := host.console(incoming.id)
        _ := host.clock(incoming.id).monotonic()
    head := WireResponse { status: 200, headers: [("content-type", "text/plain")] }
    host.respond!(incoming.id, head, true).map_err(fn(error): "respond: $error")?
    host.write!(incoming.id, "${body.len()} bytes".to_utf8()).map_err(fn(error): "write: $error")?
    host.finish(incoming.id, .Completed)
    .Ok(())

## A client that leaves before the answer: the host reports it, and the request is released once.
pub fn check_disconnect!(host: *mut dyn WireServer) -> Result[void, string]:
    _ := host.start!(ServerLimits {}).map_err(fn(error): "start: $error")?
    let .Some(incoming) = host.accept!().map_err(fn(error): "accept: $error")? else:
        return .Err("no request")
    match host.cancelled!(incoming.id):
        .Disconnected => host.finish(incoming.id, .Abandoned)
        reason => return .Err("expected a disconnect, got ${debug(reason)}")
    match host.accept!():
        .Err(.Closed) => .Ok(())
        .Ok(.None) => .Ok(())
        _ => .Err("the host must stop after its scripted client")
```

1. r[std-http.wire-server.trait] `std.http.WireServer` is a public `@host` trait with the methods in the following table.

| Method | Result |
| --- | --- |
| `start!(&mut self, limits: ServerLimits)` | `Result[ServerLimits, ServerError]`, the limits in force, lowered by the platform |
| `accept!(&mut self)` | `Result[WireIncoming?, ServerError]`, `.None` once a stop has begun |
| `read!(&mut self, id: RequestId, max: usize)` | `Result[List[u8], ServerError]`, at most `max` further body bytes, empty at the end |
| `respond!(&mut self, id: RequestId, head: WireResponse, more: bool)` | `Result[void, ServerError]`, the status, headers and first bytes |
| `write!(&mut self, id: RequestId, chunk: List[u8])` | `Result[void, ServerError]`, once the host has room for `chunk` |
| `cancelled!(&mut self, id: RequestId)` | `CancelReason`, when the request must stop |
| `finish(&mut self, id: RequestId, end: RequestEnd)` | `void`, releasing the request |
| `client(&mut self, id: RequestId)` | `*mut dyn Http` |
| `clock(&mut self, id: RequestId)` | `*mut dyn Clock` |
| `console(&mut self, id: RequestId)` | `*mut dyn Console` |

2. r[std-http.wire-server.incoming] `WireIncoming` has the public fields `id: RequestId`, `request: WireRequest`, `more: bool = false`, `client_address: string = ""`, `budget: Duration` and `scoped: bool = false`.
3. r[std-http.wire-server.more] When `more` is set, `request.body` holds the first `body` bytes of the limits in force, and `read!` returns the rest.
4. r[std-http.wire-server.respond-more] `respond!` with `more` set promises further chunks through `write!`; the body ends at `finish`.
5. r[std-http.wire-server.finish-failed] `finish` with `Failed` cuts a streamed body short, as an HTTP/1.1 connection close or an HTTP/2 reset does.
6. r[std-http.wire-server.adapter] A host that provides `WireServer` provides `HttpServer` through the hd adapter, whose behaviour is the rules of this section.
7. r[std-http.wire-server.adapter-start] The adapter's `start!` passes its limits to the host's `start!`, and keeps the limits the host returns.
8. r[std-http.wire-server.adapter-incoming] The adapter converts each request with `request_from_wire`; an empty `client_address` is `.None`.
9. r[std-http.wire-server.adapter-upload] A request with `more` set gets an upload body whose further bytes `reader()` reads through `read!`.
10. r[std-http.wire-server.adapter-invalid] A request that `request_from_wire` refuses is answered 400 and finished `Completed`, and no handler runs.
11. r[std-http.wire-server.adapter-host-headers] The adapter drops `Content-Length`, `Transfer-Encoding`, `Connection` and `Date` from a response: the host frames and dates it.
12. r[std-http.wire-server.adapter-whole] A whole body, or a stream that has ended, is sent by one `respond!` with `more` unset.
13. r[std-http.wire-server.adapter-stream] An open stream is sent by `respond!` with what it holds and `more` set, then one `write!` per chunk read.
14. r[std-http.wire-server.adapter-clock] The adapter's `clock(id)` is the host's `clock(id)`.
15. r[std-http.wire-server.adapter-scoped] The adapter's `providers(id)` returns the host's `client`, `clock` and `console` for a `scoped` request, and `.None` otherwise.
16. r[std-http.wire-server.adapter-with-limits] The adapter's `with_limits` returns an adapter over the same host that starts it with other limits.
17. r[std-http.wire-server.whole-length] Node and `native` send a response that `respond!` gives with `more` unset with a `Content-Length` of its body, except where HTTP forbids a body. So an HTTP/1.0 keep-alive client keeps its connection.

> **Why.** hd-server-sdk's Vercel and Cloudflare adapters implement the same trait.
> Every host therefore shares the hd request loop, limits and pipes.

### Scripted Server

`ScriptedServer` is the deterministic `HttpServer`. A test sends requests,
runs `serve!`, and reads the responses:

```hd complete std/http/serving/scripted-server.hd
use std.http.{HttpServer, Request, Response, ScriptedServer, serve}
use std.url.Url

fn hello!(_request: Request) -> Response:
    Response::status(.Ok).set_text("hello")

tests:
    use std.testing.assert_equal

    it("answers hello"):
        server := ScriptedServer::new()
        server.send(Request::get(Url::parse("http://localhost/").expect("fixture URL")))
        $.with(HttpServer=server):
            serve!(hello).expect("the queue ends, so the server stops")
        assert_equal(server.responses()[0].text(), .Ok("hello"), reason="one answer")
```

1. r[std-http.scripted-server.decl] `std.http` declares `ScriptedServer`, which implements `HttpServer`, with private fields.
2. r[std-http.scripted-server.new] `ScriptedServer::new() -> *mut ScriptedServer` runs its limits on a new `ManualClock` at the Unix epoch; `with_clock(clock: *mut dyn Clock)` runs them on `clock`.
3. r[std-http.scripted-server.limits] Its limits are the `ServerLimits` defaults; `with_limits` returns a provider with other limits that shares its requests and responses.
4. r[std-http.scripted-server.send] `send(&mut self, request: Request, client_address: string? = .None) -> void` queues a request, as if it came from `client_address`.
5. r[std-http.scripted-server.send-serving] While `serve!` runs, a sent request gets 503 with `Retry-After: 1` when `concurrency` requests are queued or unfinished, or a stop has begun.
6. r[std-http.scripted-server.accept] `accept!` admits queued requests in the order they were sent, each with `budget` equal to `deadline`.
7. r[std-http.scripted-server.upload] `accept!` hands over a body longer than `body` bytes as an upload, which whole-body readers refuse with `TooLarge`.
8. r[std-http.scripted-server.end] When no request is queued or unfinished, a graceful stop begins, so `serve!` returns.
9. r[std-http.scripted-server.stop] `stop(&mut self) -> void` begins a graceful stop: every queued request gets 503 with `Retry-After: 1`.
10. r[std-http.scripted-server.respond] `respond!` reads the response's body to its end through `reader()`; a read error returns `ServerError.Other` with its message, and records nothing.
11. r[std-http.scripted-server.cancelled] `cancelled!` returns `Stopping` once a stop has lasted `drain`, and never returns `Disconnected` or `Deadline`.
12. r[std-http.scripted-server.responses] `responses(&self) -> List[Response]` returns the recorded responses in the order their requests were sent, each with a fresh unread body.
13. r[std-http.scripted-server.providers] `providers` returns `.None`, so handlers keep the caller's providers.

> **Why.** A handler test shares one `ManualClock` with the fake through
> `with_clock`, so a deadline and a handler's sleep run on one virtual
> time line.

See also: [Wire Messages And Conversion](#wire-messages-and-conversion),
[Timeout](task.md#timeout), [Manual Clock](time.md#manual-clock).
