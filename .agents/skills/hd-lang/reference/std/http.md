# Module `std.http`

Send HTTP requests, handle HTTP requests, and test both without a network.

## Choosing an API

- [`get!`] fetches a page, and treats a 4xx or 5xx answer as an error.
- [`Request`] with [`Request.send`] covers another method, a body, headers
  or cookies.
- A [`Response`] gives the status, the headers and the body, read once with
  [`Response.text`], as bytes, or as typed JSON with [`Response.json`].
- [`serve!`] runs a server: a handler that takes a [`Request`] and returns a
  [`Response`].
- For sockets, or protocols other than HTTP, use `std.net`.

## Effects and tests

A function that sends a request declares `$ Http`.

- A program run by `hd` gets the real network, limited to the hosts it was
  granted.
- In a test, [`ScriptedHttp`] answers from replies you queue and records
  each request.
- For a server, [`ScriptedServer`] feeds requests to your handler.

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

<a id="Body"></a>
## `Body`

```hd
pub struct Body:
    # private fields omitted
```

A message body: whole bytes, or a stream read in chunks.

A body is read once. After `bytes`, `text`, `json`, `form` or [`Body.reader`] has
taken it, a second read is `BodyError.Used`, and copies share that state. A
body larger than the limit must be read in pieces with [`Body.reader`].

### Examples

```hd
use std.http.{Body, BodyError}

body := Body::from_bytes("hello".to_utf8())
assert_equal(body.text(), .Ok("hello"))
assert_equal(body.text(), .Err(BodyError.Used))
```

`impl Body`

<h3 id="Body.from_bytes"><code>pub fn from_bytes(bytes: List[u8]) -&gt; Body</code></h3>

Returns a body holding `bytes`.

#### Examples

```hd
use std.http.Body

assert_equal(Body::from_bytes([104, 105]).text(), .Ok("hi"))
```

<h3 id="Body.pipe"><code>pub fn pipe(capacity: usize = 16) -&gt; (BodySink, Body)</code></h3>

A body whose bytes are what the returned sink writes, sent as they are written; each [`WireServer.write`] waits while `capacity` chunks are unread.

<h3 id="Body.reader"><code>pub fn reader(&amp;self) -&gt; Result[BodyReader, BodyError]</code></h3>

Claims the body and reads it in chunks, with no size limit; any copy's later read returns `BodyError.Used`.

<h3 id="Body.bytes"><code>pub fn bytes(&amp;self) -&gt; Result[List[u8], BodyError]</code></h3>

Reads the whole body as bytes and uses it up.

#### Errors

Returns `BodyError.Used` if it was already read, and
`BodyError.TooLarge` when it is longer than the limit; read that with
[`Body.reader`].

#### Examples

```hd
use std.http.Body

assert_equal(Body::from_bytes([1, 2, 3]).bytes(), .Ok([1, 2, 3]))
```

<h3 id="Body.text"><code>pub fn text(&amp;self) -&gt; Result[string, BodyError]</code></h3>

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

<h3 id="Body.json"><code>pub fn json[T &lt; Deserialize](&amp;self) -&gt; Result[T, BodyError]</code></h3>

Reads the body as JSON into a `T` and uses it up.

Name the type: `body.json::[List[i32]]()`. For your own structs, derive
[`Deserialize`].

#### Errors

Returns `BodyError.Json` when the text is not valid JSON for `T`.

#### Examples

```hd
use std.http.Body

body := Body::from_bytes("[1, 2, 3]".to_utf8())
assert_equal(body.json::[List[i32]](), .Ok([1, 2, 3]))
```

<h3 id="Body.form"><code>pub fn form[T &lt; Deserialize](&amp;self) -&gt; Result[T, BodyError]</code></h3>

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

<a id="BodySink"></a>
## `BodySink`

```hd
pub struct BodySink:
    # private fields omitted
```

The writing end of a pipe body. Each [`WireServer.write`] waits while `capacity` chunks are unread, so a slow client slows the writer.

`impl BodySink`

<h3 id="BodySink.close"><code>pub fn close(&amp;mut self) -&gt; void</code></h3>

Ends the body. A pipe body in a response also ends when every [`RequestInfo.wait_until`] work of its request has ended.

<a id="BodyReader"></a>
## `BodyReader`

```hd
pub struct BodyReader:
    # private fields omitted
```

A body read chunk by chunk: an upload, or a pipe body read by a test or a client.

<a id="Headers"></a>
## `Headers`

```hd
pub struct Headers:
    # private fields omitted
```

Ordered header pairs.

A repeated name keeps each of its values.

Use [`Headers.set`] to replace a header and [`get`] to read one. [`get`] joins repeated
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

`impl Headers`

<h3 id="Headers.new"><code>pub fn new() -&gt; Headers</code></h3>

Returns an empty set of headers.

#### Examples

```hd
use std.http.Headers

assert(Headers::new().entries().is_empty())
```

<h3 id="Headers.get"><code>pub fn get(&amp;self, name: HeaderName) -&gt; string?</code></h3>

Joins repeated values, except Set-Cookie, whose first line is returned.

<h3 id="Headers.set"><code>pub fn set(&amp;mut self, name: HeaderName, value: string) -&gt; void</code></h3>

Replaces all values for this name. Wire validation happens at send.

<h3 id="Headers.remove"><code>pub fn remove(&amp;mut self, name: HeaderName) -&gt; void</code></h3>

Removes every value of `name`.

#### Examples

```hd
use std.http.Headers

let mut headers = Headers::new()
headers.set(.Accept, "*/*")
headers.remove(.Accept)
assert_equal(headers.get(.Accept), .None)
```

<h3 id="Headers.entries"><code>pub fn entries(&amp;self) -&gt; List[(HeaderName, string)]</code></h3>

Returns every name and value in order, with repeated names as separate
pairs.

#### Examples

```hd
use std.http.Headers

let mut headers = Headers::new()
headers.set(.Accept, "*/*")
assert_equal(headers.entries().len(), 1)
```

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

Returns an empty multipart form.

Add text fields with [`Multipart.text`] and files with [`Multipart.file`], then attach it to a
request with [`Request.set_multipart`].

#### Examples

```hd
use std.http.Multipart

form := Multipart::new().text("name", "Ada")
assert_equal(form.parts.len(), 1)
```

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

Returns a cookie that tells a client to delete the cookie called `name`.

Send it in a response to log a user out.

#### Examples

```hd
use std.http.{Cookie, Response}

response := Response::status(.Ok).set_cookie(Cookie::expired("session"))
assert_equal(response.cookies().len(), 1)
```

<a id="Request"></a>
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
`set_header`, `set_json`, `set_text`, [`Request.set_form`], [`Request.set_query_as`] and
`set_cookie`. Each takes the request and returns it, so calls chain. `send!`
sends it and returns the [`Response`] whatever its status. A server handler
reads a received one with `text`, `json`, `header`, [`Request.cookie`] and [`Request.query_as`].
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

`impl Request`

<h3 id="Request.new"><code>pub fn new(method: Method, url: Url) -&gt; Request</code></h3>

Returns a request with `method` and `url`, no headers and an empty body.

#### Examples

```hd
use std.http.{Method, Request}
use std.url.Url

request := Request::new(.Put, Url::parse("https://example.com/a").unwrap())
assert_equal(request.method, Method.Put)
```

<h3 id="Request.get"><code>pub fn get(url: Url) -&gt; Request</code></h3>

Returns a GET request for `url`.

#### Examples

```hd
use std.http.{Method, Request}
use std.url.Url

request := Request::get(Url::parse("https://example.com/").unwrap())
assert_equal(request.method, Method.Get)
```

<h3 id="Request.post"><code>pub fn post(url: Url) -&gt; Request</code></h3>

Returns a POST request for `url`.

Add a body with [`Request.set_json`], [`Request.set_text`] or [`Request.set_form`].

#### Examples

```hd
use std.http.{Method, Request}
use std.url.Url

request := Request::post(Url::parse("https://example.com/").unwrap())
assert_equal(request.method, Method.Post)
```

<h3 id="Request.set_json"><code>pub fn set_json[T &lt; Serialize](mut self, value: T) -&gt; Request</code></h3>

Sets the body to `value` as JSON and the content type to
`application/json`.

For your own structs, derive [`Serialize`]. Lists, maps and numbers work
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

<h3 id="Request.set_text"><code>pub fn set_text(mut self, text: string) -&gt; Request</code></h3>

Sets the body to `text`.

#### Examples

```hd
use std.http.Request
use std.url.Url

request := Request::post(Url::parse("https://example.com/").unwrap()).set_text("hello")
assert_equal(request.text(), .Ok("hello"))
```

<h3 id="Request.set_bytes"><code>pub fn set_bytes(mut self, bytes: List[u8]) -&gt; Request</code></h3>

Sets the body to raw `bytes`.

#### Examples

```hd
use std.http.Request
use std.url.Url

request := Request::post(Url::parse("https://example.com/").unwrap()).set_bytes([1, 2, 3])
assert_equal(request.bytes(), .Ok([1, 2, 3]))
```

<h3 id="Request.set_form"><code>pub fn set_form[T &lt; Serialize](mut self, value: T) -&gt; Request</code></h3>

Sets the body to `value` as form data and the content type to `application/x-www-form-urlencoded`.

Use a struct that derives [`Serialize`]; its fields become the form pairs.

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

<h3 id="Request.set_multipart"><code>pub fn set_multipart(mut self, form: Multipart) -&gt; Result[Request, MultipartError]</code></h3>

Encodes ordered multipart parts once, replacing this request's body and Content-Type.

<h3 id="Request.set_query_as"><code>pub fn set_query_as[T &lt; Serialize](mut self, value: T) -&gt; Request</code></h3>

Sets the query string of the URL from `value`, such as a map.

Use a struct that derives [`Serialize`]; its fields become the query pairs.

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

<h3 id="Request.set_header"><code>pub fn set_header(mut self, name: HeaderName, value: string) -&gt; Request</code></h3>

Sets a header, replacing earlier values of the same name.

The name and value are checked when the request is sent.

#### Examples

```hd
use std.http.Request
use std.url.Url

request := Request::get(Url::parse("https://example.com/").unwrap()).set_header(.Accept, "text/html")
assert_equal(request.header(.Accept), .Some("text/html"))
```

<h3 id="Request.set_cookie"><code>pub fn set_cookie(mut self, name: string, value: string) -&gt; Request</code></h3>

Adds a cookie to the request's [`Cookie`] header, replacing one with the
same name.

#### Examples

```hd
use std.http.Request
use std.url.Url

request := Request::get(Url::parse("https://example.com/").unwrap()).set_cookie("session", "abc")
assert_equal(request.cookie("session"), .Some("abc"))
```

<h3 id="Request.json"><code>pub fn json[T &lt; Deserialize](&amp;self) -&gt; Result[T, BodyError]</code></h3>

Reads the request body as JSON into a `T`, using it up.

Use it in a server handler. See [`Body.json`].

#### Errors

Returns a [`BodyError`] when the body is used, too large or not valid JSON
for `T`.

#### Examples

```hd
use std.http.Request
use std.url.Url

request := Request::post(Url::parse("https://example.com/").unwrap()).set_text("[1,2]")
assert_equal(request.json::[List[i32]](), .Ok([1, 2]))
```

<h3 id="Request.text"><code>pub fn text(&amp;self) -&gt; Result[string, BodyError]</code></h3>

Reads the request body as text, using it up.

#### Errors

Returns a [`BodyError`] when the body is used, too large or not UTF-8.

#### Examples

```hd
use std.http.Request
use std.url.Url

request := Request::post(Url::parse("https://example.com/").unwrap()).set_text("hi")
assert_equal(request.text(), .Ok("hi"))
```

<h3 id="Request.bytes"><code>pub fn bytes(&amp;self) -&gt; Result[List[u8], BodyError]</code></h3>

Reads the request body as bytes, using it up.

#### Errors

Returns a [`BodyError`] when the body is used or too large.

#### Examples

```hd
use std.http.Request
use std.url.Url

request := Request::post(Url::parse("https://example.com/").unwrap()).set_bytes([7])
assert_equal(request.bytes(), .Ok([7]))
```

<h3 id="Request.form"><code>pub fn form[T &lt; Deserialize](&amp;self) -&gt; Result[T, BodyError]</code></h3>

Reads the request body as form data into a `T`, using it up.

#### Errors

Returns a [`BodyError`] when the body is used or does not fit `T`.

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

<h3 id="Request.multipart"><code>pub fn multipart(&amp;self) -&gt; Result[Multipart, MultipartError]</code></h3>

Claims this request body and parses its multipart/form-data parts.

<h3 id="Request.query_as"><code>pub fn query_as[T &lt; Deserialize](&amp;self) -&gt; Result[T, FormError]</code></h3>

Reads the URL's query string into a `T`.

#### Errors

Returns a [`FormError`] when the query does not fit `T`.

Use a struct that derives [`Deserialize`]; its fields are read from the query pairs.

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

<h3 id="Request.header"><code>pub fn header(&amp;self, name: HeaderName) -&gt; string?</code></h3>

Returns the value of a header, or `.None` when it is not set.

#### Examples

```hd
use std.http.Request
use std.url.Url

request := Request::get(Url::parse("https://example.com/").unwrap()).set_header(.Accept, "*/*")
assert_equal(request.header(.Accept), .Some("*/*"))
assert_equal(request.header(.Authorization), .None)
```

<h3 id="Request.cookie"><code>pub fn cookie(&amp;self, name: string) -&gt; string?</code></h3>

Returns the value of the request cookie called `name`, or `.None`.

#### Examples

```hd
use std.http.Request
use std.url.Url

request := Request::get(Url::parse("https://example.com/").unwrap()).set_cookie("a", "1")
assert_equal(request.cookie("a"), .Some("1"))
assert_equal(request.cookie("b"), .None)
```

<h3 id="Request.send"><code>pub fn send!(&amp;self, redirects: usize = 10) -&gt; Result[Response, HttpError] $ Http</code></h3>

Sends the request and returns the response, whatever its status.

It follows up to `redirects` redirects, ten by default. A 404 or 500
answer is still `.Ok`: check [`Response.status`], or call [`Response.ok`] to turn it
into an error. Use [`get!`] for the common case that wants that check.
To keep cookies between calls, send through a [`Client`].

#### Errors

Returns an [`HttpError`] when the request cannot be made: a host that is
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

<a id="CookieJar"></a>
## `CookieJar`

```hd
pub struct CookieJar:
    # private fields omitted
```

Plain cookie data; time is supplied explicitly rather than read implicitly.

`impl CookieJar`

<h3 id="CookieJar.new"><code>pub fn new() -&gt; CookieJar</code></h3>

Returns an empty cookie jar.

#### Examples

```hd
use std.http.CookieJar
use std.time.Timestamp
use std.url.Url

jar := CookieJar::new()
assert(jar.cookies_for(&Url::parse("https://example.com/").unwrap(), Timestamp::from_unix_milliseconds(0)).is_empty())
```

<h3 id="CookieJar.cookies_for"><code>pub fn cookies_for(&amp;self, url: &amp;Url, now: Timestamp) -&gt; List[(string, string)]</code></h3>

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

<h3 id="CookieJar.store"><code>pub fn store(&amp;mut self, url: &amp;Url, response: &amp;Response, now: Timestamp) -&gt; void</code></h3>

Stores the cookies a response sets, as seen from `url` at `now`.

A [`Client`] calls it for you. Call it yourself only when you manage the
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

<h3 id="CookieJar.clear_expired"><code>pub fn clear_expired(&amp;mut self, now: Timestamp) -&gt; void</code></h3>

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

<a id="Client"></a>
## `Client`

```hd
pub struct Client:
    pub jar: CookieJar = CookieJar::new()
```

Sends requests and keeps the cookies the servers set.

Use it for a conversation that depends on cookies, such as logging in and
then fetching a page. `send!` adds the stored cookies to each request and
stores the ones in each response, including across redirects. Without
cookies, use [`Request.send`]. The jar can be saved and restored, since it is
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

`impl Client`

<h3 id="Client.new"><code>pub fn new() -&gt; Client</code></h3>

Returns a client with an empty cookie jar.

#### Examples

```hd
use std.http.Client
use std.time.Timestamp
use std.url.Url

client := Client::new()
assert(client.jar.cookies_for(&Url::parse("https://example.com/").unwrap(), Timestamp::from_unix_milliseconds(0)).is_empty())
```

<h3 id="Client.with_jar"><code>pub fn with_jar(jar: CookieJar) -&gt; Client</code></h3>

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

<h3 id="Client.send"><code>pub fn send!(
    &amp;mut self,
    request: &amp;Request,
    redirects: usize = 10,
) -&gt; Result[Response, HttpError] $ Http + Clock</code></h3>

Sends `request` with the jar's cookies and stores the cookies in the
response.

Redirects are followed, up to `redirects`, and cookies from each hop are
kept. Cookies and the `Authorization` header are not sent to a different
host after a redirect. The jar is read at the time the clock reports.

#### Errors

Returns an [`HttpError`] when the request cannot be made, as
[`Request.send`] does.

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

<a id="Response"></a>
## `Response`

```hd
pub struct Response:
    pub status: HttpStatus = .Ok
    pub headers: Headers = Headers::new()
    pub body: Body = Body::empty()
    pub url: Url? = .None
```

An HTTP response, both one you receive and one a server handler returns.

Read one with [`Response.status`], `header`, `text`, `json` and `bytes`; the body is
read once. Build one in a handler or a test with `Response::status`, then
chain `set_json`, `set_text`, `set_header` and `set_cookie`. [`Response.ok`] turns a
4xx or 5xx status into an error.

### Examples

```hd
use std.http.Response

response := Response::status(.Created).set_json(["a", "b"]).set_header(.Vary, "accept")
assert_equal(response.status.code(), 201)
assert_equal(response.header(.ContentType), .Some("application/json"))
assert_equal(response.json::[List[string]](), .Ok(["a", "b"]))
```

`impl Response`

<h3 id="Response.status"><code>pub fn status(code: HttpStatus) -&gt; Response</code></h3>

Returns a response with `code`, no headers and an empty body.

#### Examples

```hd
use std.http.Response

assert_equal(Response::status(.NotFound).status.code(), 404)
```

<h3 id="Response.set_json"><code>pub fn set_json[T &lt; Serialize](mut self, value: T) -&gt; Response</code></h3>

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

<h3 id="Response.set_text"><code>pub fn set_text(mut self, text: string) -&gt; Response</code></h3>

Sets the body to `text`.

#### Examples

```hd
use std.http.Response

assert_equal(Response::status(.Ok).set_text("hi").text(), .Ok("hi"))
```

<h3 id="Response.set_bytes"><code>pub fn set_bytes(mut self, bytes: List[u8]) -&gt; Response</code></h3>

Sets the body to raw `bytes`.

#### Examples

```hd
use std.http.Response

assert_equal(Response::status(.Ok).set_bytes([1, 2]).bytes(), .Ok([1, 2]))
```

<h3 id="Response.set_header"><code>pub fn set_header(mut self, name: HeaderName, value: string) -&gt; Response</code></h3>

Sets a header, replacing earlier values of the same name.

#### Examples

```hd
use std.http.Response

response := Response::status(.Ok).set_header(.CacheControl, "no-store")
assert_equal(response.header(.CacheControl), .Some("no-store"))
```

<h3 id="Response.set_cookie"><code>pub fn set_cookie(mut self, cookie: Cookie) -&gt; Response</code></h3>

Adds a `Set-Cookie` header for `cookie`, replacing one with the same
name.

A [`Cookie`] is secure and `HttpOnly` by default.

#### Examples

```hd
use std.http.{Cookie, Response}

response := Response::status(.Ok).set_cookie(Cookie { name: "sid", value: "1" })
assert_equal(response.cookies()[0].name, "sid")
```

<h3 id="Response.json"><code>pub fn json[T &lt; Deserialize](&amp;self) -&gt; Result[T, BodyError]</code></h3>

Reads the response body as JSON into a `T`, using it up.

Name the type: `response.json::[Repo]()`. For your own structs, derive
[`Deserialize`].

#### Errors

Returns a [`BodyError`] when the body is used, too large or not valid JSON
for `T`.

#### Examples

```hd
use std.http.Response

response := Response::status(.Ok).set_text("[1, 2]")
assert_equal(response.json::[List[i32]](), .Ok([1, 2]))
```

<h3 id="Response.text"><code>pub fn text(&amp;self) -&gt; Result[string, BodyError]</code></h3>

Reads the response body as text, using it up.

#### Errors

Returns a [`BodyError`] when the body is used, too large or not UTF-8.

#### Examples

```hd
use std.http.{BodyError, Response}

response := Response::status(.Ok).set_text("hi")
assert_equal(response.text(), .Ok("hi"))
assert_equal(response.text(), .Err(BodyError.Used))
```

<h3 id="Response.bytes"><code>pub fn bytes(&amp;self) -&gt; Result[List[u8], BodyError]</code></h3>

Reads the response body as bytes, using it up.

#### Errors

Returns a [`BodyError`] when the body is used or too large.

#### Examples

```hd
use std.http.Response

assert_equal(Response::status(.Ok).set_bytes([9]).bytes(), .Ok([9]))
```

<h3 id="Response.header"><code>pub fn header(&amp;self, name: HeaderName) -&gt; string?</code></h3>

Returns the value of a header, or `.None` when it is not set.

#### Examples

```hd
use std.http.Response

response := Response::status(.Ok).set_header(.ETag, "\"v1\"")
assert_equal(response.header(.ETag), .Some("\"v1\""))
```

<h3 id="Response.cookies"><code>pub fn cookies(&amp;self) -&gt; List[Cookie]</code></h3>

Returns the cookies the response sets, one per `Set-Cookie` line.

#### Examples

```hd
use std.http.{Cookie, Response}

response := Response::status(.Ok).set_cookie(Cookie { name: "a", value: "1" })
assert_equal(response.cookies().len(), 1)
```

<h3 id="Response.ok"><code>pub fn ok(&amp;self) -&gt; Result[Response, HttpError]</code></h3>

Returns the response when its status is below 400, or an error that
holds it.

Use it after [`Request.send`] when a 4xx or 5xx answer should fail the
call. [`get!`] does this for you.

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

<a id="DnsResolver"></a>
## `DnsResolver`

```hd
pub struct DnsResolver:
    # private fields omitted
```

A validated list of literal DNS server addresses for a derived host provider.

<a id="Certificate"></a>
## `Certificate`

```hd
pub struct Certificate:
    # private fields omitted
```

One PEM certificate that extends the host's trusted roots.

`impl Certificate`

<h3 id="Certificate.from_pem"><code>pub fn from_pem(pem: string) -&gt; Result[Certificate, HttpConfigError]</code></h3>

Checks that the text is exactly one PEM `CERTIFICATE` block.

<a id="Identity"></a>
## `Identity`

```hd
pub struct Identity:
    # private fields omitted
```

A PEM client certificate chain and its PEM private key, for mutual TLS.

`impl Identity`

<h3 id="Identity.from_pem"><code>pub fn from_pem(
    certificate_chain: string,
    private_key: string,
) -&gt; Result[Identity, HttpConfigError]</code></h3>

Checks a PEM certificate chain and one PEM private key.

<a id="ScriptedHttp"></a>
## `ScriptedHttp`

```hd
pub struct ScriptedHttp:
    # private fields omitted
```

The test [`Http`] provider: it answers from queued replies and records every
request.

Install it with `$.with(Http=http)`. Queue an answer for a URL with [`ScriptedHttp.reply`];
each request for that URL takes the next one. A URL with no reply is an
error. Read back what your code sent with [`ScriptedHttp.received`].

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

`impl ScriptedHttp`

<h3 id="ScriptedHttp.new"><code>pub fn new() -&gt; *mut ScriptedHttp</code></h3>

Returns a provider with no replies and no recorded requests.

#### Examples

```hd
use std.http.ScriptedHttp

http := ScriptedHttp::new()
assert(http.received().is_empty())
```

<h3 id="ScriptedHttp.reply"><code>pub fn reply(&amp;mut self, url: string, result: Result[Response, HttpError]) -&gt; void</code></h3>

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

<h3 id="ScriptedHttp.received"><code>pub fn received(&amp;self) -&gt; List[Request]</code></h3>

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

<a id="WireIdentity"></a>
## `WireIdentity`

```hd
pub struct WireIdentity:
    pub certificate_chain: string
    pub private_key: string
```

A wire request's PEM certificate chain and PEM private key.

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

How long [`RequestInfo.wait_until`] work may run after the response ends.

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

<a id="Incoming.budget"></a>
### `Incoming.budget`

```hd
pub budget: Duration
```

The time left of the request's deadline when it is accepted.

<a id="RequestProviders"></a>
## `RequestProviders`

```hd
pub struct RequestProviders:
    pub http: *mut dyn Http
    pub clock: *mut dyn Clock
    pub console: *mut dyn Console
```

The outgoing providers a host binds for one request.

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

An admitted request in wire form. `request.body` holds the bytes read so far; `more` says further bytes wait behind [`WireServer.read`].

<a id="WireIncoming.scoped"></a>
### `WireIncoming.scoped`

```hd
pub scoped: bool = false
```

The host binds request-scoped [`WireServer.client`], `clock` and [`WireServer.console`] handles.

<a id="ScriptedServer"></a>
## `ScriptedServer`

```hd
pub struct ScriptedServer:
    # private fields omitted
```

The test [`HttpServer`]: it admits queued requests in order and records each
response.

Queue requests with `send`, run [`serve!`] with your handler under
`$.with(HttpServer=server)`, then read the answers with [`ScriptedServer.responses`].
[`serve!`] returns once the queue is empty and no request is in progress. Use
[`ScriptedServer.stop`] to test a graceful shutdown.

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

`impl ScriptedServer`

<h3 id="ScriptedServer.new"><code>pub fn new() -&gt; *mut ScriptedServer</code></h3>

Returns a server whose clock is a new [`ManualClock`] starting at the Unix
epoch.

#### Examples

```hd
use std.http.ScriptedServer

server := ScriptedServer::new()
assert(server.responses().is_empty())
```

<h3 id="ScriptedServer.with_clock"><code>pub fn with_clock(clock: *mut dyn Clock) -&gt; *mut ScriptedServer</code></h3>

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

<h3 id="ScriptedServer.send"><code>pub fn send(&amp;mut self, request: Request, client_address: string? = .None) -&gt; void</code></h3>

Queues a request, as if it came from `client_address`.

Before [`serve!`] it waits in the queue. While serving, it gets a 503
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

<h3 id="ScriptedServer.stop"><code>pub fn stop(&amp;mut self) -&gt; void</code></h3>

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

<h3 id="ScriptedServer.responses"><code>pub fn responses(&amp;self) -&gt; List[Response]</code></h3>

Returns the responses in the order of the requests, each with its whole
body.

A request with no response yet has none.

#### Examples

```hd
use std.http.ScriptedServer

assert(ScriptedServer::new().responses().is_empty())
```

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

An HTTP status: a standard one such as `Ok` or `NotFound`, or another
numeric code.

Compare it with a variant to branch on an answer, or call [`HttpStatus.code`] for the
number. [`HttpStatus.from_code`] goes the other way, and any code without a name keeps
its number. [`HttpStatus.is_success`] is true for 2xx.

### Examples

```hd
use std.http.HttpStatus

assert_equal(HttpStatus.NotFound.code(), 404)
assert_equal(HttpStatus::from_code(201), HttpStatus.Created)
assert(HttpStatus.Ok.is_success())
```

`impl HttpStatus`

<h3 id="HttpStatus.code"><code>pub fn code(&amp;self) -&gt; u16</code></h3>

Returns the numeric status code, such as `404`.

#### Examples

```hd
use std.http.HttpStatus

assert_equal(HttpStatus.InternalServerError.code(), 500)
```

<h3 id="HttpStatus.from_code"><code>pub fn from_code(code: u16) -&gt; HttpStatus</code></h3>

Returns the status for a numeric code.

A code with a standard name gives that variant. Any other code is kept
as it is, so nothing a server sends is lost.

#### Examples

```hd
use std.http.HttpStatus

assert_equal(HttpStatus::from_code(404), HttpStatus.NotFound)
assert_equal(HttpStatus::from_code(299).code(), 299)
```

<h3 id="HttpStatus.is_success"><code>pub fn is_success(&amp;self) -&gt; bool</code></h3>

Tells whether the status is in the 2xx range.

#### Examples

```hd
use std.http.HttpStatus

assert(HttpStatus.Created.is_success())
assert(!HttpStatus.NotFound.is_success())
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

`impl HeaderName`

<h3 id="HeaderName.wire_name"><code>pub fn wire_name(&amp;self) -&gt; string</code></h3>

Returns the header name as sent on the wire, in lower case.

#### Examples

```hd
use std.http.HeaderName

assert_equal(HeaderName.Authorization.wire_name(), "authorization")
```

<a id="HeaderError"></a>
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
Invalid headers are reported when the message is sent, as an [`HttpError`].


<a id="BodyError"></a>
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

<a id="MultipartError"></a>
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

<a id="SameSite"></a>
## `SameSite`

```hd
pub enum SameSite:
    Strict
    Lax
    None
```

The SameSite policy of a response cookie.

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

An HTTP method: a standard one such as `Get` or `Post`, or `Other(name)`.

### Examples

```hd
use std.http.Method

assert(Method.Get != Method.Post)
assert_equal(Method.Other("PURGE"), Method.Other("PURGE"))
```

<a id="HttpError"></a>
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
[`get!`] and [`Response.ok`]. Use [`HttpError.is_transient`] to decide whether a retry may
help, and convert body and URL errors into your own error with `@from`.

### Examples

```hd
use std.http.{HttpError, Response}

error := HttpError.Status(Response::status(.ServiceUnavailable))
assert(error.is_transient())
```

`impl HttpError`

<h3 id="HttpError.is_transient"><code>pub fn is_transient(&amp;self) -&gt; bool</code></h3>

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

<a id="HttpConfigError"></a>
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

<a id="ServerError"></a>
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

Why [`serve!`] stopped, or why a provider could not answer.

<a id="CancelReason"></a>
## `CancelReason`

```hd
pub enum CancelReason:
    Disconnected
    Deadline
    Stopping
```

Why the provider asks a request to stop.

<a id="RequestEnd"></a>
## `RequestEnd`

```hd
pub enum RequestEnd:
    Completed
    Failed
    Abandoned
```

How a request ended: `Failed` tells the provider to cut a streamed body short, and `Abandoned` that a cleanup was cut short.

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

The capability to send an HTTP request and receive the whole response.

A function that makes requests declares `$ Http`. Most code uses [`get!`],
[`Request.send`] and [`Client`]. Implement the trait only to provide a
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

<h3 id="Http.send"><code>fn send!(&amp;mut self, request: &amp;Request, redirects: usize) -&gt; Result[Response, HttpError]</code></h3>

<h3 id="Http.resolver"><code>fn resolver(&amp;self, _resolver: DnsResolver) -&gt; *mut dyn Http</code></h3>

A new provider that resolves host names with these DNS servers.

<h3 id="Http.tls"><code>fn tls(&amp;self, roots: List[Certificate] = [], identity: Identity? = .None) -&gt; *mut dyn Http</code></h3>

A new provider whose TLS adds these trusted roots and presents this client identity.

<h3 id="Http.connect_timeout"><code>fn connect_timeout(&amp;self, _limit: Duration) -&gt; *mut dyn Http</code></h3>

A new provider that bounds DNS lookup and TCP connection on each redirect hop.

<h3 id="Http.tls_handshake_timeout"><code>fn tls_handshake_timeout(&amp;self, _limit: Duration) -&gt; *mut dyn Http</code></h3>

A new provider that bounds the TLS handshake on each HTTPS redirect hop.

<h3 id="Http.response_header_timeout"><code>fn response_header_timeout(&amp;self, _limit: Duration) -&gt; *mut dyn Http</code></h3>

A new provider that bounds the wait for complete response headers on each redirect hop.

<h3 id="Http.body_read_timeout"><code>fn body_read_timeout(&amp;self, _limit: Duration) -&gt; *mut dyn Http</code></h3>

A new provider that bounds reading the whole response body on each redirect hop.

<a id="WireHttp"></a>
## `WireHttp`

```hd
@host
pub trait WireHttp:
    fn send!(&mut self, request: WireRequest) -> Result[WireResponse, WireHttpError]
```

The host-supplied HTTP transport over wire request and response values.

<h3 id="WireHttp.send"><code>fn send!(&amp;mut self, request: WireRequest) -&gt; Result[WireResponse, WireHttpError]</code></h3>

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

The server capability that [`serve!`] drives. Node and Wasmtime provide it; [`ScriptedServer`] is the fake.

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

The context of the request being handled, which [`serve!`] provides to each handler call.

<h3 id="RequestInfo.client_address"><code>fn client_address(&amp;self) -&gt; string?</code></h3>

The peer's IP address as text, or `.None` when the host does not expose it.

<h3 id="RequestInfo.deadline"><code>fn deadline(&amp;self) -&gt; Instant</code></h3>

When the provider answers 504 if the handler has not returned.

<h3 id="RequestInfo.wait_until"><code>fn wait_until(&amp;mut self, work: Suspend[void]) -&gt; void</code></h3>

Runs `work` beside the response; the request stays open until it ends, at most `limits.after` past the last byte sent (Cloudflare's `waitUntil`).

<a id="WireServer"></a>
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

What a host implements so [`serve!`] runs on it. Node and Wasmtime implement it in hd's hosts; hd-server-sdk implements it for Vercel and Cloudflare.

<h3 id="WireServer.start"><code>fn start!(&amp;mut self, limits: ServerLimits) -&gt; Result[ServerLimits, ServerError]</code></h3>

<h3 id="WireServer.accept"><code>fn accept!(&amp;mut self) -&gt; Result[WireIncoming?, ServerError]</code></h3>

<h3 id="WireServer.read"><code>fn read!(&amp;mut self, id: RequestId, max: usize) -&gt; Result[List[u8], ServerError]</code></h3>

<h3 id="WireServer.respond"><code>fn respond!(
    &amp;mut self,
    id: RequestId,
    head: WireResponse,
    more: bool,
) -&gt; Result[void, ServerError]</code></h3>

<h3 id="WireServer.write"><code>fn write!(&amp;mut self, id: RequestId, chunk: List[u8]) -&gt; Result[void, ServerError]</code></h3>

<h3 id="WireServer.cancelled"><code>fn cancelled!(&amp;mut self, id: RequestId) -&gt; CancelReason</code></h3>

<h3 id="WireServer.finish"><code>fn finish(&amp;mut self, id: RequestId, end: RequestEnd) -&gt; void</code></h3>

<h3 id="WireServer.client"><code>fn client(&amp;mut self, id: RequestId) -&gt; *mut dyn Http</code></h3>

<h3 id="WireServer.clock"><code>fn clock(&amp;mut self, id: RequestId) -&gt; *mut dyn Clock</code></h3>

<h3 id="WireServer.console"><code>fn console(&amp;mut self, id: RequestId) -&gt; *mut dyn Console</code></h3>

<a id="dns_servers"></a>
## `dns_servers`

```hd
pub fn dns_servers(servers: List[string]) -> Result[DnsResolver, HttpConfigError]
```

Validates each server as a literal IPv4 or IPv6 address.

<a id="request_from_wire"></a>
## `request_from_wire`

```hd
pub fn request_from_wire(request: WireRequest) -> Result[Request, HttpError]
```

Host adapter: builds a public incoming message from its byte DTO.

<a id="response_to_wire"></a>
## `response_to_wire`

```hd
pub fn response_to_wire(response: &Response) -> Result[WireResponse, HttpError]
```

Host adapter: validates fields, then claims the outgoing body once.

<a id="get"></a>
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

Returns an [`HttpError`] when the URL is invalid or the request fails, and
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

<a id="post"></a>
## `post`

```hd
pub fn post![T < Serialize](url: string, value: T) -> Result[Response, HttpError] $ Http
```

Sends `value` as a JSON POST to `url` and fails on a 4xx or 5xx status.

### Errors

### Errors

Returns an [`HttpError`] when the URL is invalid or the request fails, and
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

<a id="serve"></a>
## `serve`

```hd
pub fn serve![$ R](
    handler: fn!(Request) -> Response $ R + RequestInfo,
) -> Result[void, ServerError] $ R + HttpServer
```

Runs `handler` for each incoming request until the server stops.

The handler takes a [`Request`] and returns a [`Response`]; it may suspend, so
it can call other services. Up to `limits.concurrency` requests run at once,
each in its own task, and a request past the deadline is cancelled and
answered 504. It returns `.Ok` after a graceful stop has finished every
admitted request. A program run by `hd` is given the real server; in a test
use [`ScriptedServer`].

### Errors

Returns a [`ServerError`] when the server cannot listen or is not granted.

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

## Enums

- [`FormError`](https://herringtondarkholme.github.io/hd-lang/std/http/enum.FormError.html): Why query or form data could not be turned into a typed value, or the reverse.

Reference: [std.http](https://herringtondarkholme.github.io/hd-lang/std/http.html)
