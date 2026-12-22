# Module `std.http`

Send HTTP requests, handle HTTP requests, and test both without a network.

## Choosing an API

- `get!` fetches a page, and treats a 4xx or 5xx answer as an error.
- `std.http.Request` with `std.http.Request.send` covers another method, a body, headers
  or cookies.
- A `std.http.Response` gives the status, the headers and the body, read once with
  `std.http.Response.text`, as bytes, or as typed JSON with `std.http.Response.json`.
- `serve!` runs a server: a handler that takes a `std.http.Request` and returns a
  `std.http.Response`.
- For sockets, or protocols other than HTTP, use `std.net`.

## Effects and tests

A function that sends a request declares `$ Http`.

- A program run by `hd` gets the real network, limited to the hosts it was
  granted.
- In a test, `std.http.ScriptedHttp` answers from replies you queue and records
  each request.
- For a server, `std.http.ScriptedServer` feeds requests to your handler.

## Examples

```hd
use std.http.{Http, HttpError, Response, ScriptedHttp, get}

fn page_title!(url: string) -> Result[string, HttpError] $ Http:
    response := get!(url)?
    .Ok(response.text()?.trim())

http := ScriptedHttp::new()
http.reply("https://example.com/title", .Ok(Response::status(.Ok).set_text("Hello\n")))
$.with(Http=http):
    assert_equal(page_title!("https://example.com/title"), .Ok("Hello"))
assert_equal(http.received().len(), 1)
```

## `Body`

```hd
pub struct Body:
    # private fields omitted
```

A message body: whole bytes, or a stream read in chunks.

A body is read once. After `bytes`, `text`, `json`, `form` or `std.http.Body.reader` has
taken it, a second read is `BodyError.Used`, and copies share that state. A
body larger than the limit must be read in pieces with `std.http.Body.reader`.

### Examples

```hd
use std.http.{Body, BodyError}

body := Body::from_bytes("hello".to_utf8())
assert_equal(body.text(), .Ok("hello"))
assert_equal(body.text(), .Err(BodyError.Used))
```

### `Body.from_bytes`

```hd
pub fn from_bytes(bytes: List[u8]) -> Body
```

Returns a body holding `bytes`.

#### Examples

```hd
use std.http.Body

assert_equal(Body::from_bytes([104, 105]).text(), .Ok("hi"))
```

### `Body.pipe`

```hd
pub fn pipe(capacity: usize = 16) -> (BodySink, Body)
```

A body whose bytes are what the returned sink writes, sent as they are written; each `std.http.WireServer.write` waits while `capacity` chunks are unread.

### `Body.reader`

```hd
pub fn reader(&self) -> Result[BodyReader, BodyError]
```

Claims the body and reads it in chunks, with no size limit; any copy's later read returns `BodyError.Used`.

### `Body.bytes`

```hd
pub fn bytes(&self) -> Result[List[u8], BodyError]
```

Reads the whole body as bytes and uses it up.

#### Errors

Returns `BodyError.Used` if it was already read, and
`BodyError.TooLarge` when it is longer than the limit; read that with
`std.http.Body.reader`.

#### Examples

```hd
use std.http.Body

assert_equal(Body::from_bytes([1, 2, 3]).bytes(), .Ok([1, 2, 3]))
```

### `Body.text`

```hd
pub fn text(&self) -> Result[string, BodyError]
```

Reads the whole body as UTF-8 text and uses it up.

#### Errors

#### Errors

Returns `BodyError.Used` if it was already read, and an error when the
bytes are not valid UTF-8 or the body is too large.

#### Examples

```hd
use std.http.Body

assert_equal(Body::from_bytes("caf\u{e9}".to_utf8()).text(), .Ok("caf\u{e9}"))
```

### `Body.json`

```hd
pub fn json[T < Deserialize](&self) -> Result[T, BodyError]
```

Reads the body as JSON into a `T` and uses it up.

Name the type: `body.json::[List[i32]]()`. For your own structs, derive
`std.encoding.Deserialize`.

#### Errors

Returns `BodyError.Json` when the text is not valid JSON for `T`.

#### Examples

```hd
use std.http.Body

body := Body::from_bytes("[1, 2, 3]".to_utf8())
assert_equal(body.json::[List[i32]](), .Ok([1, 2, 3]))
```

### `Body.form`

```hd
pub fn form[T < Deserialize](&self) -> Result[T, BodyError]
```

Reads the body as `application/x-www-form-urlencoded` data into a `T` and uses it up.

#### Errors

Returns `BodyError.Form` when the text does not fit `T`.

#### Examples

```hd
use std.encoding.Deserialize
use std.http.Body

@derive(Deserialize, Debug, Eq)
struct Login:
    user: string
    remember: bool

body := Body::from_bytes("user=ada&remember=true".to_utf8())
assert_equal(body.form::[Login](), .Ok(Login { user: "ada", remember: true }))
```

- `impl Eq for Body`
- `impl Debug for Body`

## `BodySink`

```hd
pub struct BodySink:
    # private fields omitted
```

The writing end of a pipe body. Each `std.http.WireServer.write` waits while `capacity` chunks are unread, so a slow client slows the writer.

### `BodySink.close`

```hd
pub fn close(&mut self) -> void
```

Ends the body. A pipe body in a response also ends when every `std.http.RequestInfo.wait_until` work of its request has ended.

- `impl Write for BodySink`

## `BodyReader`

```hd
pub struct BodyReader:
    # private fields omitted
```

A body read chunk by chunk: an upload, or a pipe body read by a test or a client.

- `impl Read for BodyReader`

## `Headers`

```hd
pub struct Headers:
    # private fields omitted
```

Ordered header pairs.

A repeated name keeps each of its values.

Use `std.http.Headers.set` to replace a header and `std.http.get` to read one. `std.http.get` joins repeated
values with a comma, except `Set-Cookie`, whose first line is returned.
Names compare without regard to letter case.

### Examples

```hd
use std.http.{HeaderName, Headers}

let mut headers = Headers::new()
headers.set(.ContentType, "text/plain")
assert_equal(headers.get(.ContentType), .Some("text/plain"))
headers.remove(.ContentType)
assert_equal(headers.get(.ContentType), .None)
```

### `Headers.new`

```hd
pub fn new() -> Headers
```

Returns an empty set of headers.

#### Examples

```hd
use std.http.Headers

assert(Headers::new().entries().is_empty())
```

### `Headers.get`

```hd
pub fn get(&self, name: HeaderName) -> string?
```

Joins repeated values, except Set-Cookie, whose first line is returned.

### `Headers.set`

```hd
pub fn set(&mut self, name: HeaderName, value: string) -> void
```

Replaces all values for this name. Wire validation happens at send.

### `Headers.remove`

```hd
pub fn remove(&mut self, name: HeaderName) -> void
```

Removes every value of `name`.

#### Examples

```hd
use std.http.Headers

let mut headers = Headers::new()
headers.set(.Accept, "*/*")
headers.remove(.Accept)
assert_equal(headers.get(.Accept), .None)
```

### `Headers.entries`

```hd
pub fn entries(&self) -> List[(HeaderName, string)]
```

Returns every name and value in order, with repeated names as separate
pairs.

#### Examples

```hd
use std.http.Headers

let mut headers = Headers::new()
headers.set(.Accept, "*/*")
assert_equal(headers.entries().len(), 1)
```

### `Headers.request_cookie`

```hd
pub fn request_cookie(&self, name: string) -> string?
```

The first value for this request cookie name.

### `Headers.request_cookies`

```hd
pub fn request_cookies(&self) -> List[(string, string)]
```

Cookie header pairs in received order, including repeated names.

### `Headers.set_request_cookie`

```hd
pub fn set_request_cookie(&mut self, name: string, value: string) -> void
```

Merges request cookies into one Cookie field, replacing this name.

### `Headers.response_cookies`

```hd
pub fn response_cookies(&self) -> List[Cookie]
```

Parses all Set-Cookie lines without combining them.

### `Headers.set_response_cookie`

```hd
pub fn set_response_cookie(&mut self, cookie: Cookie) -> void
```

Replaces earlier Set-Cookie lines for exactly this cookie name.

- `impl From[List[(string, string)]] for Headers`
- `impl From[Map[string, string]] for Headers`
- `impl Debug for Headers` (derived)
- `impl Eq for Headers` (derived)

## `MultipartPart`

```hd
pub struct MultipartPart:
    pub name: string
    pub filename: string? = .None
    pub headers: Headers = Headers::new()
    pub body: Body
```

One named part of a buffered multipart/form-data message.

- `impl Debug for MultipartPart` (derived)
- `impl Eq for MultipartPart` (derived)

## `Multipart`

```hd
pub struct Multipart:
    pub parts: List[MultipartPart]
```

Ordered buffered multipart/form-data parts.

### `Multipart.new`

```hd
pub fn new() -> Multipart
```

Returns an empty multipart form.

Add text fields with `std.http.Multipart.text` and files with `std.http.Multipart.file`, then attach it to a
request with `std.http.Request.set_multipart`.

#### Examples

```hd
use std.http.Multipart

form := Multipart::new().text("name", "Ada")
assert_equal(form.parts.len(), 1)
```

### `Multipart.add`

```hd
pub fn add(mut self, part: MultipartPart) -> Multipart
```

Adds an arbitrary part without changing its headers or body.

### `Multipart.text`

```hd
pub fn text(mut self, name: string, value: string) -> Multipart
```

Adds one UTF-8 text field.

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

- `impl Debug for Multipart` (derived)
- `impl Eq for Multipart` (derived)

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

### `Cookie.expired`

```hd
pub fn expired(name: string) -> Cookie
```

Returns a cookie that tells a client to delete the cookie called `name`.

Send it in a response to log a user out.

#### Examples

```hd
use std.http.{Cookie, Response}

response := Response::status(.Ok).set_cookie(Cookie::expired("session"))
assert_equal(response.cookies().len(), 1)
```

- `impl Debug for Cookie` (derived)
- `impl Eq for Cookie` (derived)

## `Request`

```hd
pub struct Request:
    pub method: Method = .Get
    pub url: Url
    pub headers: Headers = Headers::new()
    pub body: Body = Body::empty()
```

An HTTP request, both one you send and one a server receives.

Build one with `Request::get` or `Request::post`, then chain setters:
`set_header`, `set_json`, `set_text`, `std.http.Request.set_form`, `std.http.Request.set_query_as` and
`set_cookie`. Each takes the request and returns it, so calls chain. `send!`
sends it and returns the `std.http.Response` whatever its status. A server handler
reads a received one with `text`, `json`, `header`, `std.http.Request.cookie` and `std.http.Request.query_as`.
The body is read once.

### Examples

```hd
use std.http.{Http, HttpError, Request, Response, ScriptedHttp}
use std.url.Url

fn create_user!(name: string) -> Result[u16, HttpError] $ Http:
    url := Url::parse("https://example.com/users")?
    response := Request::post(url).set_json([name]).set_header(.Accept, "application/json").send!()?
    .Ok(response.status.code())

http := ScriptedHttp::new()
http.reply("https://example.com/users", .Ok(Response::status(.Created)))
$.with(Http=http):
    assert_equal(create_user!("ada"), .Ok(201))
sent := http.received()
assert_equal(sent[0].header(.Accept), .Some("application/json"))
```

### `Request.new`

```hd
pub fn new(method: Method, url: Url) -> Request
```

Returns a request with `method` and `url`, no headers and an empty body.

#### Examples

```hd
use std.http.{Method, Request}
use std.url.Url

request := Request::new(.Put, Url::parse("https://example.com/a").unwrap())
assert_equal(request.method, Method.Put)
```

### `Request.get`

```hd
pub fn get(url: Url) -> Request
```

Returns a GET request for `url`.

#### Examples

```hd
use std.http.{Method, Request}
use std.url.Url

request := Request::get(Url::parse("https://example.com/").unwrap())
assert_equal(request.method, Method.Get)
```

### `Request.post`

```hd
pub fn post(url: Url) -> Request
```

Returns a POST request for `url`.

Add a body with `std.http.Request.set_json`, `std.http.Request.set_text` or `std.http.Request.set_form`.

#### Examples

```hd
use std.http.{Method, Request}
use std.url.Url

request := Request::post(Url::parse("https://example.com/").unwrap())
assert_equal(request.method, Method.Post)
```

### `Request.set_json`

```hd
pub fn set_json[T < Serialize](mut self, value: T) -> Request
```

Sets the body to `value` as JSON and the content type to
`application/json`.

For your own structs, derive `std.encoding.Serialize`. Lists, maps and numbers work
as they are.

#### Examples

```hd
use std.encoding.{Deserialize, Serialize}
use std.http.Request
use std.url.Url

@derive(Serialize, Deserialize, Debug, Eq)
struct Login:
    user: string
    remember: bool

request := Request::post(Url::parse("https://example.com/login").unwrap())
    .set_json(Login { user: "ada", remember: true })
assert_equal(request.header(.ContentType), .Some("application/json"))
assert_equal(request.json::[Login](), .Ok(Login { user: "ada", remember: true }))
```

### `Request.set_text`

```hd
pub fn set_text(mut self, text: string) -> Request
```

Sets the body to `text`.

#### Examples

```hd
use std.http.Request
use std.url.Url

request := Request::post(Url::parse("https://example.com/").unwrap()).set_text("hello")
assert_equal(request.text(), .Ok("hello"))
```

### `Request.set_bytes`

```hd
pub fn set_bytes(mut self, bytes: List[u8]) -> Request
```

Sets the body to raw `bytes`.

#### Examples

```hd
use std.http.Request
use std.url.Url

request := Request::post(Url::parse("https://example.com/").unwrap()).set_bytes([1, 2, 3])
assert_equal(request.bytes(), .Ok([1, 2, 3]))
```

### `Request.set_form`

```hd
pub fn set_form[T < Serialize](mut self, value: T) -> Request
```

Sets the body to `value` as form data and the content type to `application/x-www-form-urlencoded`.

Use a struct that derives `std.encoding.Serialize`; its fields become the form pairs.

#### Examples

```hd
use std.encoding.Serialize
use std.http.Request
use std.url.Url

@derive(Serialize)
struct Login:
    user: string
    remember: bool

request := Request::post(Url::parse("https://example.com/login").unwrap())
    .set_form(Login { user: "ada", remember: false })
assert_equal(request.header(.ContentType), .Some("application/x-www-form-urlencoded"))
assert_equal(request.text(), .Ok("user=ada&remember=false"))
```

### `Request.set_multipart`

```hd
pub fn set_multipart(mut self, form: Multipart) -> Result[Request, MultipartError]
```

Encodes ordered multipart parts once, replacing this request's body and Content-Type.

### `Request.set_query_as`

```hd
pub fn set_query_as[T < Serialize](mut self, value: T) -> Request
```

Sets the query string of the URL from `value`, such as a map.

Use a struct that derives `std.encoding.Serialize`; its fields become the query pairs.

#### Examples

```hd
use std.encoding.Serialize
use std.http.Request
use std.url.Url

@derive(Serialize)
struct Search:
    q: string
    page: u32

request := Request::get(Url::parse("https://example.com/search").unwrap())
    .set_query_as(Search { q: "tea", page: 2 })
assert_equal(request.url.to_string(), "https://example.com/search?q=tea&page=2")
```

### `Request.set_header`

```hd
pub fn set_header(mut self, name: HeaderName, value: string) -> Request
```

Sets a header, replacing earlier values of the same name.

The name and value are checked when the request is sent.

#### Examples

```hd
use std.http.Request
use std.url.Url

request := Request::get(Url::parse("https://example.com/").unwrap()).set_header(.Accept, "text/html")
assert_equal(request.header(.Accept), .Some("text/html"))
```

### `Request.set_cookie`

```hd
pub fn set_cookie(mut self, name: string, value: string) -> Request
```

Adds a cookie to the request's `std.http.Cookie` header, replacing one with the
same name.

#### Examples

```hd
use std.http.Request
use std.url.Url

request := Request::get(Url::parse("https://example.com/").unwrap()).set_cookie("session", "abc")
assert_equal(request.cookie("session"), .Some("abc"))
```

### `Request.json`

```hd
pub fn json[T < Deserialize](&self) -> Result[T, BodyError]
```

Reads the request body as JSON into a `T`, using it up.

Use it in a server handler. See `std.http.Body.json`.

#### Errors

Returns a `std.http.BodyError` when the body is used, too large or not valid JSON
for `T`.

#### Examples

```hd
use std.http.Request
use std.url.Url

request := Request::post(Url::parse("https://example.com/").unwrap()).set_text("[1,2]")
assert_equal(request.json::[List[i32]](), .Ok([1, 2]))
```

### `Request.text`

```hd
pub fn text(&self) -> Result[string, BodyError]
```

Reads the request body as text, using it up.

#### Errors

Returns a `std.http.BodyError` when the body is used, too large or not UTF-8.

#### Examples

```hd
use std.http.Request
use std.url.Url

request := Request::post(Url::parse("https://example.com/").unwrap()).set_text("hi")
assert_equal(request.text(), .Ok("hi"))
```

### `Request.bytes`

```hd
pub fn bytes(&self) -> Result[List[u8], BodyError]
```

Reads the request body as bytes, using it up.

#### Errors

Returns a `std.http.BodyError` when the body is used or too large.

#### Examples

```hd
use std.http.Request
use std.url.Url

request := Request::post(Url::parse("https://example.com/").unwrap()).set_bytes([7])
assert_equal(request.bytes(), .Ok([7]))
```

### `Request.form`

```hd
pub fn form[T < Deserialize](&self) -> Result[T, BodyError]
```

Reads the request body as form data into a `T`, using it up.

#### Errors

Returns a `std.http.BodyError` when the body is used or does not fit `T`.

#### Examples

```hd
use std.encoding.{Deserialize, Serialize}
use std.http.Request
use std.url.Url

@derive(Serialize, Deserialize, Debug, Eq)
struct Login:
    user: string
    remember: bool

request := Request::post(Url::parse("https://example.com/login").unwrap())
    .set_form(Login { user: "ada", remember: true })
assert_equal(request.form::[Login](), .Ok(Login { user: "ada", remember: true }))
```

### `Request.multipart`

```hd
pub fn multipart(&self) -> Result[Multipart, MultipartError]
```

Claims this request body and parses its multipart/form-data parts.

### `Request.query_as`

```hd
pub fn query_as[T < Deserialize](&self) -> Result[T, FormError]
```

Reads the URL's query string into a `T`.

#### Errors

Returns a `std.http.FormError` when the query does not fit `T`.

Use a struct that derives `std.encoding.Deserialize`; its fields are read from the query pairs.

#### Examples

```hd
use std.encoding.Deserialize
use std.http.Request
use std.url.Url

@derive(Deserialize, Debug, Eq)
struct Search:
    q: string
    page: u32 = 1

request := Request::get(Url::parse("https://example.com/search?q=tea").unwrap())
assert_equal(request.query_as::[Search](), .Ok(Search { q: "tea", page: 1 }))
```

### `Request.header`

```hd
pub fn header(&self, name: HeaderName) -> string?
```

Returns the value of a header, or `.None` when it is not set.

#### Examples

```hd
use std.http.Request
use std.url.Url

request := Request::get(Url::parse("https://example.com/").unwrap()).set_header(.Accept, "*/*")
assert_equal(request.header(.Accept), .Some("*/*"))
assert_equal(request.header(.Authorization), .None)
```

### `Request.cookie`

```hd
pub fn cookie(&self, name: string) -> string?
```

Returns the value of the request cookie called `name`, or `.None`.

#### Examples

```hd
use std.http.Request
use std.url.Url

request := Request::get(Url::parse("https://example.com/").unwrap()).set_cookie("a", "1")
assert_equal(request.cookie("a"), .Some("1"))
assert_equal(request.cookie("b"), .None)
```

### `Request.send`

```hd
pub fn send!(&self, redirects: usize = 10) -> Result[Response, HttpError] $ Http
```

Sends the request and returns the response, whatever its status.

It follows up to `redirects` redirects, ten by default. A 404 or 500
answer is still `.Ok`: check `std.http.Response.status`, or call `std.http.Response.ok` to turn it
into an error. Use `get!` for the common case that wants that check.
To keep cookies between calls, send through a `std.http.Client`.

#### Errors

Returns an `std.http.HttpError` when the request cannot be made: a host that is
not granted, a name that does not resolve, a connection or TLS failure,
a timeout or too many redirects.

#### Examples

```hd
use std.http.{Http, HttpError, Request, Response, ScriptedHttp}
use std.url.Url

fn status_of!(url: string) -> Result[u16, HttpError] $ Http:
    response := Request::get(Url::parse(url)?).send!()?
    .Ok(response.status.code())

http := ScriptedHttp::new()
http.reply("https://example.com/missing", .Ok(Response::status(.NotFound)))
$.with(Http=http):
    assert_equal(status_of!("https://example.com/missing"), .Ok(404))
```

- `impl Debug for Request` (derived)
- `impl Eq for Request` (derived)

## `CookieJar`

```hd
pub struct CookieJar:
    # private fields omitted
```

Plain cookie data; time is supplied explicitly rather than read implicitly.

### `CookieJar.new`

```hd
pub fn new() -> CookieJar
```

Returns an empty cookie jar.

#### Examples

```hd
use std.http.CookieJar
use std.time.Timestamp
use std.url.Url

jar := CookieJar::new()
assert(jar.cookies_for(&Url::parse("https://example.com/").unwrap(), Timestamp::from_unix_milliseconds(0)).is_empty())
```

### `CookieJar.cookies_for`

```hd
pub fn cookies_for(&self, url: &Url, now: Timestamp) -> List[(string, string)]
```

Returns the name and value of each stored cookie that applies to `url`
at `now`.

Cookies past their expiry, and those for other hosts or paths, are left
out.

#### Examples

```hd
use std.http.{CookieJar, Cookie, Response}
use std.time.Timestamp
use std.url.Url

url := Url::parse("https://example.com/").unwrap()
now := Timestamp::from_unix_milliseconds(0)
let mut jar = CookieJar::new()
response := Response::status(.Ok).set_cookie(Cookie { name: "a", value: "1" })
jar.store(&url, &response, now)
assert_equal(jar.cookies_for(&url, now), [("a", "1")])
```

### `CookieJar.store`

```hd
pub fn store(&mut self, url: &Url, response: &Response, now: Timestamp) -> void
```

Stores the cookies a response sets, as seen from `url` at `now`.

A `std.http.Client` calls it for you. Call it yourself only when you manage the
jar.

#### Examples

```hd
use std.http.{CookieJar, Cookie, Response}
use std.time.Timestamp
use std.url.Url

url := Url::parse("https://example.com/").unwrap()
now := Timestamp::from_unix_milliseconds(0)
let mut jar = CookieJar::new()
jar.store(&url, &Response::status(.Ok).set_cookie(Cookie { name: "k", value: "v" }), now)
assert_equal(jar.cookies_for(&url, now).len(), 1)
```

### `CookieJar.clear_expired`

```hd
pub fn clear_expired(&mut self, now: Timestamp) -> void
```

Drops the cookies whose expiry is at or before `now`.

#### Examples

```hd
use std.http.CookieJar
use std.time.Timestamp
use std.url.Url

let mut jar = CookieJar::new()
jar.clear_expired(Timestamp::from_unix_milliseconds(0))
assert(jar.cookies_for(&Url::parse("https://example.com/").unwrap(), Timestamp::from_unix_milliseconds(0)).is_empty())
```

- `impl Debug for CookieJar` (derived)
- `impl Eq for CookieJar` (derived)
- `impl Serialize for CookieJar` (derived)
- `impl Deserialize for CookieJar` (derived)

## `Client`

```hd
pub struct Client:
    pub jar: CookieJar = CookieJar::new()
```

Sends requests and keeps the cookies the servers set.

Use it for a conversation that depends on cookies, such as logging in and
then fetching a page. `send!` adds the stored cookies to each request and
stores the ones in each response, including across redirects. Without
cookies, use `std.http.Request.send`. The jar can be saved and restored, since it is
plain data.

### Examples

```hd
use std.http.{Client, Cookie, Http, HttpError, Request, Response, ScriptedHttp}
use std.time.{Clock, ManualClock, Timestamp}
use std.url.Url

fn login_then_fetch!() -> Result[string, HttpError] $ Http + Clock:
    let mut client = Client::new()
    login := Request::post(Url::parse("https://example.com/login")?)
    client.send!(&login)?
    page := Request::get(Url::parse("https://example.com/me")?)
    .Ok(client.send!(&page)?.text()?)

http := ScriptedHttp::new()
http.reply("https://example.com/login", .Ok(Response::status(.Ok).set_cookie(Cookie { name: "sid", value: "7" })))
http.reply("https://example.com/me", .Ok(Response::status(.Ok).set_text("hi")))
clock := ManualClock::new(Timestamp::from_unix_milliseconds(0))
$.with(Http=http, Clock=clock):
    assert_equal(login_then_fetch!(), .Ok("hi"))
assert_equal(http.received()[1].cookie("sid"), .Some("7"))
```

### `Client.new`

```hd
pub fn new() -> Client
```

Returns a client with an empty cookie jar.

#### Examples

```hd
use std.http.Client
use std.time.Timestamp
use std.url.Url

client := Client::new()
assert(client.jar.cookies_for(&Url::parse("https://example.com/").unwrap(), Timestamp::from_unix_milliseconds(0)).is_empty())
```

### `Client.with_jar`

```hd
pub fn with_jar(jar: CookieJar) -> Client
```

Returns a client that starts with `jar`, such as one saved from an
earlier session.

#### Examples

```hd
use std.http.{Client, CookieJar}
use std.time.Timestamp
use std.url.Url

client := Client::with_jar(CookieJar::new())
assert(client.jar.cookies_for(&Url::parse("https://example.com/").unwrap(), Timestamp::from_unix_milliseconds(0)).is_empty())
```

### `Client.send`

```hd
pub fn send!(
    &mut self,
    request: &Request,
    redirects: usize = 10,
) -> Result[Response, HttpError] $ Http + Clock
```

Sends `request` with the jar's cookies and stores the cookies in the
response.

Redirects are followed, up to `redirects`, and cookies from each hop are
kept. Cookies and the `Authorization` header are not sent to a different
host after a redirect. The jar is read at the time the clock reports.

#### Errors

Returns an `std.http.HttpError` when the request cannot be made, as
`std.http.Request.send` does.

#### Examples

```hd
use std.http.{Client, Http, Request, Response, ScriptedHttp}
use std.time.{Clock, ManualClock, Timestamp}
use std.url.Url

http := ScriptedHttp::new()
http.reply("https://example.com/", .Ok(Response::status(.Ok).set_text("hi")))
clock := ManualClock::new(Timestamp::from_unix_milliseconds(0))
let mut client = Client::new()
$.with(Http=http, Clock=clock):
    request := Request::get(Url::parse("https://example.com/").unwrap())
    assert_equal(client.send!(&request).unwrap().text(), .Ok("hi"))
```

## `Response`

```hd
pub struct Response:
    pub status: HttpStatus = .Ok
    pub headers: Headers = Headers::new()
    pub body: Body = Body::empty()
    pub url: Url? = .None
```

An HTTP response, both one you receive and one a server handler returns.

Read one with `std.http.Response.status`, `header`, `text`, `json` and `bytes`; the body is
read once. Build one in a handler or a test with `Response::status`, then
chain `set_json`, `set_text`, `set_header` and `set_cookie`. `std.http.Response.ok` turns a
4xx or 5xx status into an error.

### Examples

```hd
use std.http.Response

response := Response::status(.Created).set_json(["a", "b"]).set_header(.Vary, "accept")
assert_equal(response.status.code(), 201)
assert_equal(response.header(.ContentType), .Some("application/json"))
assert_equal(response.json::[List[string]](), .Ok(["a", "b"]))
```

### `Response.status`

```hd
pub fn status(code: HttpStatus) -> Response
```

Returns a response with `code`, no headers and an empty body.

#### Examples

```hd
use std.http.Response

assert_equal(Response::status(.NotFound).status.code(), 404)
```

### `Response.set_json`

```hd
pub fn set_json[T < Serialize](mut self, value: T) -> Response
```

Sets the body to `value` as JSON and the content type to
`application/json`.

#### Examples

```hd
use std.encoding.{Deserialize, Serialize}
use std.http.{HttpServer, Request, Response, ScriptedServer, serve}
use std.url.Url

@derive(Serialize, Deserialize, Debug, Eq)
struct Greeting:
    message: string

# A handler that answers with a typed body.
fn handle!(request: Request) -> Response:
    name := request.text().unwrap()
    Response::status(.Ok).set_json(Greeting { message: "hello $name" })

server := ScriptedServer::new()
server.send(Request::post(Url::parse("http://localhost/hi").unwrap()).set_text("Ada"))
$.with(HttpServer=server):
    serve!(handle).unwrap()
responses := server.responses()
assert_equal(responses[0].header(.ContentType), .Some("application/json"))
assert_equal(responses[0].json::[Greeting](), .Ok(Greeting { message: "hello Ada" }))
```

### `Response.set_text`

```hd
pub fn set_text(mut self, text: string) -> Response
```

Sets the body to `text`.

#### Examples

```hd
use std.http.Response

assert_equal(Response::status(.Ok).set_text("hi").text(), .Ok("hi"))
```

### `Response.set_bytes`

```hd
pub fn set_bytes(mut self, bytes: List[u8]) -> Response
```

Sets the body to raw `bytes`.

#### Examples

```hd
use std.http.Response

assert_equal(Response::status(.Ok).set_bytes([1, 2]).bytes(), .Ok([1, 2]))
```

### `Response.set_header`

```hd
pub fn set_header(mut self, name: HeaderName, value: string) -> Response
```

Sets a header, replacing earlier values of the same name.

#### Examples

```hd
use std.http.Response

response := Response::status(.Ok).set_header(.CacheControl, "no-store")
assert_equal(response.header(.CacheControl), .Some("no-store"))
```

### `Response.set_cookie`

```hd
pub fn set_cookie(mut self, cookie: Cookie) -> Response
```

Adds a `Set-Cookie` header for `cookie`, replacing one with the same
name.

A `std.http.Cookie` is secure and `HttpOnly` by default.

#### Examples

```hd
use std.http.{Cookie, Response}

response := Response::status(.Ok).set_cookie(Cookie { name: "sid", value: "1" })
assert_equal(response.cookies()[0].name, "sid")
```

### `Response.json`

```hd
pub fn json[T < Deserialize](&self) -> Result[T, BodyError]
```

Reads the response body as JSON into a `T`, using it up.

Name the type: `response.json::[Repo]()`. For your own structs, derive
`std.encoding.Deserialize`.

#### Errors

Returns a `std.http.BodyError` when the body is used, too large or not valid JSON
for `T`.

#### Examples

```hd
use std.http.Response

response := Response::status(.Ok).set_text("[1, 2]")
assert_equal(response.json::[List[i32]](), .Ok([1, 2]))
```

### `Response.text`

```hd
pub fn text(&self) -> Result[string, BodyError]
```

Reads the response body as text, using it up.

#### Errors

Returns a `std.http.BodyError` when the body is used, too large or not UTF-8.

#### Examples

```hd
use std.http.{BodyError, Response}

response := Response::status(.Ok).set_text("hi")
assert_equal(response.text(), .Ok("hi"))
assert_equal(response.text(), .Err(BodyError.Used))
```

### `Response.bytes`

```hd
pub fn bytes(&self) -> Result[List[u8], BodyError]
```

Reads the response body as bytes, using it up.

#### Errors

Returns a `std.http.BodyError` when the body is used or too large.

#### Examples

```hd
use std.http.Response

assert_equal(Response::status(.Ok).set_bytes([9]).bytes(), .Ok([9]))
```

### `Response.header`

```hd
pub fn header(&self, name: HeaderName) -> string?
```

Returns the value of a header, or `.None` when it is not set.

#### Examples

```hd
use std.http.Response

response := Response::status(.Ok).set_header(.ETag, "\"v1\"")
assert_equal(response.header(.ETag), .Some("\"v1\""))
```

### `Response.cookies`

```hd
pub fn cookies(&self) -> List[Cookie]
```

Returns the cookies the response sets, one per `Set-Cookie` line.

#### Examples

```hd
use std.http.{Cookie, Response}

response := Response::status(.Ok).set_cookie(Cookie { name: "a", value: "1" })
assert_equal(response.cookies().len(), 1)
```

### `Response.ok`

```hd
pub fn ok(&self) -> Result[Response, HttpError]
```

Returns the response when its status is below 400, or an error that
holds it.

Use it after `std.http.Request.send` when a 4xx or 5xx answer should fail the
call. `get!` does this for you.

#### Errors

The response, with its body, is inside the error.

#### Errors

Returns `.Err(.Status(response))` for a 400 to 599 status.

#### Examples

```hd
use std.http.{HttpError, Response}

assert(Response::status(.Ok).ok().is_ok())
assert(match Response::status(.NotFound).ok():
    .Err(.Status(response)) => response.status.code() == 404
    _ => false)
```

- `impl Debug for Response` (derived)
- `impl Eq for Response` (derived)

## `DnsResolver`

```hd
pub struct DnsResolver:
    # private fields omitted
```

A validated list of literal DNS server addresses for a derived host provider.

- `impl Debug for DnsResolver` (derived)
- `impl Eq for DnsResolver` (derived)

## `Certificate`

```hd
pub struct Certificate:
    # private fields omitted
```

One PEM certificate that extends the host's trusted roots.

### `Certificate.from_pem`

```hd
pub fn from_pem(pem: string) -> Result[Certificate, HttpConfigError]
```

Checks that the text is exactly one PEM `CERTIFICATE` block.

- `impl Debug for Certificate` (derived)
- `impl Eq for Certificate` (derived)

## `Identity`

```hd
pub struct Identity:
    # private fields omitted
```

A PEM client certificate chain and its PEM private key, for mutual TLS.

### `Identity.from_pem`

```hd
pub fn from_pem(
    certificate_chain: string,
    private_key: string,
) -> Result[Identity, HttpConfigError]
```

Checks a PEM certificate chain and one PEM private key.

## `ScriptedHttp`

```hd
pub struct ScriptedHttp:
    # private fields omitted
```

The test `std.http.Http` provider: it answers from queued replies and records every
request.

Install it with `$.with(Http=http)`. Queue an answer for a URL with `std.http.ScriptedHttp.reply`;
each request for that URL takes the next one. A URL with no reply is an
error. Read back what your code sent with `std.http.ScriptedHttp.received`.

### Examples

```hd
use std.http.{Http, Response, ScriptedHttp, get}

fn fetch!() -> string $ Http:
    get!("https://example.com/a").unwrap().text().unwrap()

http := ScriptedHttp::new()
http.reply("https://example.com/a", .Ok(Response::status(.Ok).set_text("one")))
$.with(Http=http):
    assert_equal(fetch!(), "one")
assert_equal(http.received().len(), 1)
```

### `ScriptedHttp.new`

```hd
pub fn new() -> *mut ScriptedHttp
```

Returns a provider with no replies and no recorded requests.

#### Examples

```hd
use std.http.ScriptedHttp

http := ScriptedHttp::new()
assert(http.received().is_empty())
```

### `ScriptedHttp.reply`

```hd
pub fn reply(&mut self, url: string, result: Result[Response, HttpError]) -> void
```

Queues a result as the next answer for `url`.

Queue an `.Err(..)` to test how your code handles a failure.

#### Examples

```hd
use std.http.{HttpError, Response, ScriptedHttp, Http, get}

http := ScriptedHttp::new()
http.reply("https://example.com/a", .Ok(Response::status(.Ok).set_text("ok")))
http.reply("https://example.com/a", .Err(HttpError.Timeout))
$.with(Http=http):
    assert(get!("https://example.com/a").is_ok())
    assert(get!("https://example.com/a").is_err())
```

### `ScriptedHttp.received`

```hd
pub fn received(&self) -> List[Request]
```

Returns the requests received so far, in order, including ones that had
no reply.

#### Examples

```hd
use std.http.{Http, Response, ScriptedHttp, get}

http := ScriptedHttp::new()
http.reply("https://example.com/", .Ok(Response::status(.Ok)))
$.with(Http=http):
    _ := get!("https://example.com/")
seen := http.received()
assert_equal(seen[0].url.to_string(), "https://example.com/")
```

- `impl Http for ScriptedHttp`
- `impl Debug for ScriptedHttp` (derived)

## `WireIdentity`

```hd
pub struct WireIdentity:
    pub certificate_chain: string
    pub private_key: string
```

A wire request's PEM certificate chain and PEM private key.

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

## `WireResponse`

```hd
pub struct WireResponse:
    pub status: u16
    pub headers: List[(string, string)] = []
    pub body: List[u8] = []
    pub url: string = ""
```

The response bytes exchanged with a host.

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

### `ServerLimits.concurrency`

```hd
pub concurrency: usize = 64
```

Requests in progress at once; one more gets 503 with `Retry-After: 1`.

### `ServerLimits.deadline`

```hd
pub deadline: Duration = 20s
```

From admission to the response head; past it the handler is cancelled and the client gets 504.

### `ServerLimits.cleanup`

```hd
pub cleanup: Duration = 100ms
```

How long a cancelled handler's cleanup may run before it is abandoned.

### `ServerLimits.after`

```hd
pub after: Duration = 30s
```

How long `std.http.RequestInfo.wait_until` work may run after the response ends.

### `ServerLimits.drain`

```hd
pub drain: Duration = 10s
```

How long a graceful stop waits for admitted requests before cancelling them.

### `ServerLimits.body`

```hd
pub body: usize = 1048576
```

The largest body `bytes`, `text`, `json` and `form` read; a larger one is `BodyError.TooLarge`.

### `ServerLimits.headers`

```hd
pub headers: usize = 65536
```

The largest request head; a larger one gets 431 before the handler.

- `impl Debug for ServerLimits` (derived)
- `impl Eq for ServerLimits` (derived)

## `RequestId`

```hd
pub struct RequestId:
    pub generation: u64
    pub sequence: u64
```

One request's identity: the provider's generation and a sequence number, so a late answer never reaches a later request.

- `impl Debug for RequestId` (derived)
- `impl Eq for RequestId` (derived)

## `Incoming`

```hd
pub struct Incoming:
    pub id: RequestId
    pub request: Request
    pub client_address: string? = .None
    pub budget: Duration
```

An admitted request. Its body holds what the provider has read, up to `limits.body`; the rest streams.

### `Incoming.budget`

```hd
pub budget: Duration
```

The time left of the request's deadline when it is accepted.

## `RequestProviders`

```hd
pub struct RequestProviders:
    pub http: *mut dyn Http
    pub clock: *mut dyn Clock
    pub console: *mut dyn Console
```

The outgoing providers a host binds for one request.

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

An admitted request in wire form. `request.body` holds the bytes read so far; `more` says further bytes wait behind `std.http.WireServer.read`.

### `WireIncoming.scoped`

```hd
pub scoped: bool = false
```

The host binds request-scoped `std.http.WireServer.client`, `clock` and `std.http.WireServer.console` handles.

## `ScriptedServer`

```hd
pub struct ScriptedServer:
    # private fields omitted
```

The test `std.http.HttpServer`: it admits queued requests in order and records each
response.

Queue requests with `send`, run `serve!` with your handler under
`$.with(HttpServer=server)`, then read the answers with `std.http.ScriptedServer.responses`.
`serve!` returns once the queue is empty and no request is in progress. Use
`std.http.ScriptedServer.stop` to test a graceful shutdown.

### Examples

```hd
use std.http.{HttpServer, Request, Response, ScriptedServer, serve}
use std.url.Url

fn handle!(request: Request) -> Response:
    Response::status(.NotFound)

server := ScriptedServer::new()
server.send(Request::get(Url::parse("http://localhost/x").unwrap()))
$.with(HttpServer=server):
    serve!(handle).unwrap()
assert_equal(server.responses()[0].status.code(), 404)
```

### `ScriptedServer.new`

```hd
pub fn new() -> *mut ScriptedServer
```

Returns a server whose clock is a new `std.time.ManualClock` starting at the Unix
epoch.

#### Examples

```hd
use std.http.ScriptedServer

server := ScriptedServer::new()
assert(server.responses().is_empty())
```

### `ScriptedServer.with_clock`

```hd
pub fn with_clock(clock: *mut dyn Clock) -> *mut ScriptedServer
```

Returns a server that times deadlines with `clock`.

Pass the clock your handlers use, so a test controls both.

#### Examples

```hd
use std.http.ScriptedServer
use std.time.{ManualClock, Timestamp}

clock := ManualClock::new(Timestamp::from_unix_milliseconds(0))
server := ScriptedServer::with_clock(clock)
assert(server.responses().is_empty())
```

### `ScriptedServer.send`

```hd
pub fn send(&mut self, request: Request, client_address: string? = .None) -> void
```

Queues a request, as if it came from `client_address`.

Before `serve!` it waits in the queue. While serving, it gets a 503
answer when `concurrency` requests are already in progress or a stop has
begun.

#### Examples

```hd
use std.http.{HttpServer, Request, Response, ScriptedServer, serve}
use std.url.Url

fn handle!(request: Request) -> Response:
    Response::status(.Ok).set_text(request.url.path)

server := ScriptedServer::new()
server.send(Request::get(Url::parse("http://localhost/a").unwrap()))
server.send(Request::get(Url::parse("http://localhost/b").unwrap()))
$.with(HttpServer=server):
    serve!(handle).unwrap()
responses := server.responses()
assert_equal(responses[0].text(), .Ok("/a"))
assert_equal(responses[1].text(), .Ok("/b"))
```

### `ScriptedServer.stop`

```hd
pub fn stop(&mut self) -> void
```

Starts a graceful stop, as a termination signal would.

New requests get a 503 answer, and requests in progress get
`limits.drain` to finish before they are cancelled.

#### Examples

```hd
use std.http.{HttpServer, Request, Response, ScriptedServer, serve}
use std.url.Url

fn handle!(request: Request) -> Response:
    Response::status(.Ok)

server := ScriptedServer::new()
server.send(Request::get(Url::parse("http://localhost/").unwrap()))
server.stop()
$.with(HttpServer=server):
    serve!(handle).unwrap()
assert_equal(server.responses()[0].status.code(), 503)
```

### `ScriptedServer.responses`

```hd
pub fn responses(&self) -> List[Response]
```

Returns the responses in the order of the requests, each with its whole
body.

A request with no response yet has none.

#### Examples

```hd
use std.http.ScriptedServer

assert(ScriptedServer::new().responses().is_empty())
```

- `impl HttpServer for ScriptedServer`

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

An HTTP status: a standard one such as `Ok` or `NotFound`, or another
numeric code.

Compare it with a variant to branch on an answer, or call `std.http.HttpStatus.code` for the
number. `std.http.HttpStatus.from_code` goes the other way, and any code without a name keeps
its number. `std.http.HttpStatus.is_success` is true for 2xx.

### Examples

```hd
use std.http.HttpStatus

assert_equal(HttpStatus.NotFound.code(), 404)
assert_equal(HttpStatus::from_code(201), HttpStatus.Created)
assert(HttpStatus.Ok.is_success())
```

### `HttpStatus.code`

```hd
pub fn code(&self) -> u16
```

Returns the numeric status code, such as `404`.

#### Examples

```hd
use std.http.HttpStatus

assert_equal(HttpStatus.InternalServerError.code(), 500)
```

### `HttpStatus.from_code`

```hd
pub fn from_code(code: u16) -> HttpStatus
```

Returns the status for a numeric code.

A code with a standard name gives that variant. Any other code is kept
as it is, so nothing a server sends is lost.

#### Examples

```hd
use std.http.HttpStatus

assert_equal(HttpStatus::from_code(404), HttpStatus.NotFound)
assert_equal(HttpStatus::from_code(299).code(), 299)
```

### `HttpStatus.is_success`

```hd
pub fn is_success(&self) -> bool
```

Tells whether the status is in the 2xx range.

#### Examples

```hd
use std.http.HttpStatus

assert(HttpStatus.Created.is_success())
assert(!HttpStatus.NotFound.is_success())
```

- `impl Eq for HttpStatus`
- `impl Hash for HttpStatus`
- `impl Debug for HttpStatus` (derived)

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

The name of a header.

Common names are variants, such as `.ContentType` and `.Authorization`, and
any other name is `.Other("x-custom")`. Names compare without regard to
letter case, as HTTP requires. Use one with `set_header` and `header`.

### Examples

```hd
use std.http.HeaderName

assert_equal(HeaderName.ContentType.wire_name(), "content-type")
assert_equal(HeaderName.Other("X-Trace").wire_name(), "x-trace")
```

### `HeaderName.wire_name`

```hd
pub fn wire_name(&self) -> string
```

Returns the header name as sent on the wire, in lower case.

#### Examples

```hd
use std.http.HeaderName

assert_equal(HeaderName.Authorization.wire_name(), "authorization")
```

- `impl Parse for HeaderName`
- `impl Eq for HeaderName`
- `impl Hash for HeaderName`
- `impl Debug for HeaderName` (derived)

## `HeaderError`

```hd
@error
pub enum HeaderError:
    @error("invalid header name ${name}")
    InvalidName(name: string)
    @error("invalid value for header ${name}")
    InvalidValue(name: string)
```

Why a header name or value is not allowed.

A name must be a valid HTTP token and a value must not hold line breaks.
Invalid headers are reported when the message is sent, as an `std.http.HttpError`.


- `impl Display for HeaderError`
- `impl Error for HeaderError`
- `impl Debug for HeaderError` (derived)
- `impl Eq for HeaderError` (derived)

## `BodyError`

```hd
@error
pub enum BodyError:
    @error("the body was already read")
    Used
    @error("invalid JSON body: $error")
    Json(error: JsonError)
    @error("cannot write JSON body: $error")
    JsonWrite(error: JsonWriteError)
    @error("invalid form body: $error")
    Form(error: FormError)
    @error("the body is longer than $limit bytes; read it with reader()")
    TooLarge(limit: usize)
    @error("the body is still streaming; read it with reader()")
    Streamed
```

A typed message-body read failure.

- `impl Display for BodyError`
- `impl Error for BodyError`
- `impl Debug for BodyError` (derived)
- `impl Eq for BodyError` (derived)

## `MultipartError`

```hd
@error
pub enum MultipartError:
    @error("multipart body: $error")
    Body(error: BodyError)
    @error("missing multipart Content-Type")
    MissingContentType
    @error("expected multipart/form-data, got $value")
    WrongContentType(value: string)
    @error("missing multipart boundary")
    MissingBoundary
    @error("invalid multipart boundary $value")
    InvalidBoundary(value: string)
    @error("invalid multipart part name $name")
    InvalidName(name: string)
    @error("invalid multipart filename $filename")
    InvalidFilename(filename: string)
    @error("invalid multipart header: $error")
    Header(error: HeaderError)
    @error("malformed multipart body at byte $position")
    Malformed(position: usize)
    @error("multipart part $name was already read")
    UsedPart(name: string)
```

Why a buffered multipart message could not be built or read.

- `impl Display for MultipartError`
- `impl Error for MultipartError`
- `impl Debug for MultipartError` (derived)
- `impl Eq for MultipartError` (derived)

## `SameSite`

```hd
pub enum SameSite:
    Strict
    Lax
    None
```

The SameSite policy of a response cookie.

- `impl Debug for SameSite` (derived)
- `impl Eq for SameSite` (derived)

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

An HTTP method: a standard one such as `Get` or `Post`, or `Other(name)`.

### Examples

```hd
use std.http.Method

assert(Method.Get != Method.Post)
assert_equal(Method.Other("PURGE"), Method.Other("PURGE"))
```

- `impl Debug for Method` (derived)
- `impl Eq for Method` (derived)

## `HttpError`

```hd
@error
pub enum HttpError:
    @error("http access to ${host} is not granted")
    NotGranted(host: string)
    @error("${url_invalid_message(&url)}")
    InvalidUrl(url: string)
    @error("cannot resolve host ${host}")
    Dns(host: string)
    @error("$message")
    Connect(message: string)
    @error("TLS failed: ${message}")
    Tls(message: string)
    @error("the request timed out")
    Timeout
    @error("too many redirects; the last went to ${url}")
    TooManyRedirects(url: string)
    @error("$message")
    Other(message: string)
    @error(
        "HTTP status ${response.status.code()} for ${status_url(response.url.as_ref().map(fn(url): url.to_string()).unwrap_or(""))}"
    )
    Status(response: Response)
    @error("invalid header ${name}")
    InvalidHeader(name: string)
    @error("$error")
    Body(error: BodyError)
    @error("invalid HTTP content encoding ${encoding}")
    InvalidContentEncoding(encoding: string)
    @error("the decoded HTTP response exceeds 64 MiB")
    OutputTooLarge
    @error("HTTP setting is not supported by this host: ${name}")
    UnsupportedSetting(name: string)
```

Why a request failed: transport, redirects, timeouts, body or status.

`Status(response)` holds an answer with a 4xx or 5xx status, produced by
`get!` and `std.http.Response.ok`. Use `std.http.HttpError.is_transient` to decide whether a retry may
help, and convert body and URL errors into your own error with `@from`.

### Examples

```hd
use std.http.{HttpError, Response}

error := HttpError.Status(Response::status(.ServiceUnavailable))
assert(error.is_transient())
```

### `HttpError.is_transient`

```hd
pub fn is_transient(&self) -> bool
```

Tells whether trying again may succeed.

It is true for a timeout, a connection failure and a status such as 503
or 429, and false for a status like 404 or a malformed request. Use it
as the test in a retry policy.

#### Examples

```hd
use std.http.{HttpError, Response}

assert(HttpError.Status(Response::status(.TooManyRequests)).is_transient())
assert(!HttpError.Status(Response::status(.NotFound)).is_transient())
```

- `impl From[UrlError] for HttpError`
- `impl Display for HttpError`
- `impl Error for HttpError`
- `impl From[BodyError] for HttpError`
- `impl From[TimedOut] for HttpError`
- `impl Debug for HttpError` (derived)
- `impl Eq for HttpError` (derived)

## `HttpConfigError`

```hd
@error
pub enum HttpConfigError:
    @error("invalid DNS server: ${server}")
    InvalidDnsServer(server: string)
    @error("invalid PEM certificate")
    InvalidCertificate
    @error("invalid PEM client identity")
    InvalidIdentity
```

Why a transport setting could not be constructed.

- `impl Display for HttpConfigError`
- `impl Error for HttpConfigError`
- `impl Debug for HttpConfigError` (derived)
- `impl Eq for HttpConfigError` (derived)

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

## `ServerError`

```hd
@error
pub enum ServerError:
    @error("cannot listen on $address: $message")
    Listen(address: string, message: string)
    @error("listening on $address is not granted")
    NotGranted(address: string)
    @error("the server is closed")
    Closed
    @error("the request lease expired")
    Expired
    @error("$message")
    Other(message: string)
```

Why `serve!` stopped, or why a provider could not answer.

- `impl Display for ServerError`
- `impl Error for ServerError`
- `impl Debug for ServerError` (derived)
- `impl Eq for ServerError` (derived)

## `CancelReason`

```hd
pub enum CancelReason:
    Disconnected
    Deadline
    Stopping
```

Why the provider asks a request to stop.

- `impl Debug for CancelReason` (derived)
- `impl Eq for CancelReason` (derived)

## `RequestEnd`

```hd
pub enum RequestEnd:
    Completed
    Failed
    Abandoned
```

How a request ended: `Failed` tells the provider to cut a streamed body short, and `Abandoned` that a cleanup was cut short.

- `impl Debug for RequestEnd` (derived)
- `impl Eq for RequestEnd` (derived)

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


- `impl Display for FormError`
- `impl Error for FormError`
- `impl Debug for FormError` (derived)
- `impl Eq for FormError` (derived)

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

The capability to send an HTTP request and receive the whole response.

A function that makes requests declares `$ Http`. Most code uses `get!`,
`std.http.Request.send` and `std.http.Client`. Implement the trait only to provide a
different transport.

### Examples

```hd
use std.http.{Http, Response, ScriptedHttp, get}

fn ping!() -> bool $ Http:
    get!("https://example.com/ping").is_ok()

http := ScriptedHttp::new()
http.reply("https://example.com/ping", .Ok(Response::status(.Ok)))
$.with(Http=http):
    assert(ping!())
```

### `Http.resolver`

```hd
fn resolver(&self, _resolver: DnsResolver) -> *mut dyn Http
```

A new provider that resolves host names with these DNS servers.

### `Http.tls`

```hd
fn tls(&self, roots: List[Certificate] = [], identity: Identity? = .None) -> *mut dyn Http
```

A new provider whose TLS adds these trusted roots and presents this client identity.

### `Http.connect_timeout`

```hd
fn connect_timeout(&self, _limit: Duration) -> *mut dyn Http
```

A new provider that bounds DNS lookup and TCP connection on each redirect hop.

### `Http.tls_handshake_timeout`

```hd
fn tls_handshake_timeout(&self, _limit: Duration) -> *mut dyn Http
```

A new provider that bounds the TLS handshake on each HTTPS redirect hop.

### `Http.response_header_timeout`

```hd
fn response_header_timeout(&self, _limit: Duration) -> *mut dyn Http
```

A new provider that bounds the wait for complete response headers on each redirect hop.

### `Http.body_read_timeout`

```hd
fn body_read_timeout(&self, _limit: Duration) -> *mut dyn Http
```

A new provider that bounds reading the whole response body on each redirect hop.

## `WireHttp`

```hd
@host
pub trait WireHttp:
    fn send!(&mut self, request: WireRequest) -> Result[WireResponse, WireHttpError]
```

The host-supplied HTTP transport over wire request and response values.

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

The server capability that `serve!` drives. Node and Wasmtime provide it; `std.http.ScriptedServer` is the fake.

### `HttpServer.start`

```hd
fn start!(&mut self) -> Result[ServerLimits, ServerError]
```

Starts listening and returns the limits in force.

### `HttpServer.accept`

```hd
fn accept!(&mut self) -> Result[Incoming?, ServerError]
```

The next admitted request, or `.None` once a graceful stop has begun.

### `HttpServer.respond`

```hd
fn respond!(&mut self, id: RequestId, response: Response) -> Result[void, ServerError]
```

Sends the response head, then its body; a pipe body is sent chunk by chunk as it is written.

### `HttpServer.cancelled`

```hd
fn cancelled!(&mut self, id: RequestId) -> CancelReason
```

Completes when the request must stop: the client left, the deadline passed, or the server is stopping.

### `HttpServer.finish`

```hd
fn finish(&mut self, id: RequestId, end: RequestEnd) -> void
```

Releases the request once its response and its cleanup have ended.

### `HttpServer.clock`

```hd
fn clock(&mut self, id: RequestId) -> *mut dyn Clock
```

The clock that times the request's deadline, cleanup and `after` bounds.

### `HttpServer.providers`

```hd
fn providers(&mut self, id: RequestId) -> RequestProviders?
```

Request-scoped outgoing providers on a host that needs them (Cloudflare), else `.None`.

### `HttpServer.with_limits`

```hd
fn with_limits(&self, limits: ServerLimits) -> *mut dyn HttpServer
```

A provider that starts with `limits` instead of the host's defaults.

## `RequestInfo`

```hd
pub trait RequestInfo:
    fn client_address(&self) -> string?
    fn deadline(&self) -> Instant
    fn wait_until(&mut self, work: Suspend[void]) -> void
```

The context of the request being handled, which `serve!` provides to each handler call.

### `RequestInfo.client_address`

```hd
fn client_address(&self) -> string?
```

The peer's IP address as text, or `.None` when the host does not expose it.

### `RequestInfo.deadline`

```hd
fn deadline(&self) -> Instant
```

When the provider answers 504 if the handler has not returned.

### `RequestInfo.wait_until`

```hd
fn wait_until(&mut self, work: Suspend[void]) -> void
```

Runs `work` beside the response; the request stays open until it ends, at most `limits.after` past the last byte sent (Cloudflare's `waitUntil`).

## `WireServer`

```hd
@host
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

## `dns_servers`

```hd
pub fn dns_servers(servers: List[string]) -> Result[DnsResolver, HttpConfigError]
```

Validates each server as a literal IPv4 or IPv6 address.

## `request_from_wire`

```hd
pub fn request_from_wire(request: WireRequest) -> Result[Request, HttpError]
```

Host adapter: builds a public incoming message from its byte DTO.

## `response_to_wire`

```hd
pub fn response_to_wire(response: &Response) -> Result[WireResponse, HttpError]
```

Host adapter: validates fields, then claims the outgoing body once.

## `get`

```hd
pub fn get!(url: string) -> Result[Response, HttpError] $ Http
```

Fetches `url` with a GET and fails on a 4xx or 5xx status.

Use it for the common case of reading a page or an API. For other methods,
headers or a body, build a `Request`. The address is text and is parsed for
you.

### Errors

### Errors

Returns an `std.http.HttpError` when the URL is invalid or the request fails, and
`.Status(response)` for a 400 to 599 answer.

### Examples

```hd
use std.http.{Http, HttpError, Response, ScriptedHttp, get}

fn body!(url: string) -> Result[string, HttpError] $ Http:
    .Ok(get!(url)?.text()?)

http := ScriptedHttp::new()
http.reply("https://example.com/", .Ok(Response::status(.Ok).set_text("hello")))
http.reply("https://example.com/gone", .Ok(Response::status(.NotFound)))
$.with(Http=http):
    assert_equal(body!("https://example.com/"), .Ok("hello"))
    assert(body!("https://example.com/gone").is_err())
```

## `post`

```hd
pub fn post![T < Serialize](url: string, value: T) -> Result[Response, HttpError] $ Http
```

Sends `value` as a JSON POST to `url` and fails on a 4xx or 5xx status.

### Errors

### Errors

Returns an `std.http.HttpError` when the URL is invalid or the request fails, and
`.Status(response)` for a 400 to 599 answer.

### Examples

```hd
use std.http.{Http, HttpError, Response, ScriptedHttp, post}

fn submit!() -> Result[u16, HttpError] $ Http:
    .Ok(post!("https://example.com/items", ["a"])?.status.code())

http := ScriptedHttp::new()
http.reply("https://example.com/items", .Ok(Response::status(.Created)))
$.with(Http=http):
    assert_equal(submit!(), .Ok(201))
```

## `serve`

```hd
pub fn serve![$ R](
    handler: fn!(Request) -> Response $ R + RequestInfo,
) -> Result[void, ServerError] $ R + HttpServer
```

Runs `handler` for each incoming request until the server stops.

The handler takes a `std.http.Request` and returns a `std.http.Response`; it may suspend, so
it can call other services. Up to `limits.concurrency` requests run at once,
each in its own task, and a request past the deadline is cancelled and
answered 504. It returns `.Ok` after a graceful stop has finished every
admitted request. A program run by `hd` is given the real server; in a test
use `std.http.ScriptedServer`.

### Errors

Returns a `std.http.ServerError` when the server cannot listen or is not granted.

### Examples

```hd
use std.http.{HttpServer, Request, Response, ScriptedServer, serve}
use std.url.Url

fn handle!(request: Request) -> Response:
    name := request.text().unwrap()
    Response::status(.Ok).set_text("hello ${name}")

server := ScriptedServer::new()
server.send(Request::post(Url::parse("http://localhost/hi").unwrap()).set_text("Ada"))
$.with(HttpServer=server):
    serve!(handle).unwrap()
responses := server.responses()
assert_equal(responses[0].text(), .Ok("hello Ada"))
```
