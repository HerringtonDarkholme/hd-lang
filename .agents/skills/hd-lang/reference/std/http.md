# Module `std.http`

Send HTTP requests, handle HTTP requests, and test both without a network.

std.http.HttpStatus  pub enum HttpStatus  An HTTP status: a standard one such as `Ok` or `NotFound`, or another numeric code.
std.http.HeaderName  pub enum HeaderName  The name of a header.
std.http.HeaderError  pub enum HeaderError  Why a header name or value is not allowed.
std.http.Body  pub struct Body  A message body: whole bytes, or a stream read in chunks.
std.http.BodySink  pub struct BodySink  The writing end of a pipe body.
std.http.BodyReader  pub struct BodyReader  A body read chunk by chunk: an upload, or a pipe body read by a test or a client.
std.http.BodyError  pub enum BodyError  A typed message-body read failure.
std.http.Headers  pub struct Headers  Ordered header pairs.
std.http.MultipartPart  pub struct MultipartPart  One named part of a buffered multipart/form-data message.
std.http.Multipart  pub struct Multipart  Ordered buffered multipart/form-data parts.
std.http.MultipartError  pub enum MultipartError  Why a buffered multipart message could not be built or read.
std.http.SameSite  pub enum SameSite  The SameSite policy of a response cookie.
std.http.Cookie  pub struct Cookie  A response cookie.
std.http.Method  pub enum Method  An HTTP method: a standard one such as `Get` or `Post`, or `Other(name)`.
std.http.Request  pub struct Request  An HTTP request, both one you send and one a server receives.
std.http.CookieJar  pub struct CookieJar  Plain cookie data; time is supplied explicitly rather than read implicitly.
std.http.Client  pub struct Client  Sends requests and keeps the cookies the servers set.
std.http.Response  pub struct Response  An HTTP response, both one you receive and one a server handler returns.
std.http.HttpError  pub enum HttpError  Why a request failed: transport, redirects, timeouts, body or status.
std.http.DnsResolver  pub struct DnsResolver  A validated list of literal DNS server addresses for a derived host provider.
std.http.dns_servers  pub fn dns_servers(servers: List[string]) -> Result[DnsResolver, HttpConfigError]  Validates each server as a literal IPv4 or IPv6 address.
std.http.Certificate  pub struct Certificate  One PEM certificate that extends the host's trusted roots.
std.http.Identity  pub struct Identity  A PEM client certificate chain and its PEM private key, for mutual TLS.
std.http.HttpConfigError  pub enum HttpConfigError  Why a transport setting could not be constructed.
std.http.Http  pub trait Http  The capability to send an HTTP request and receive the whole response.
std.http.request_from_wire  pub fn request_from_wire(request: WireRequest) -> Result[Request, HttpError]  Host adapter: builds a public incoming message from its byte DTO.
std.http.response_to_wire  pub fn response_to_wire(response: &Response) -> Result[WireResponse, HttpError]  Host adapter: validates fields, then claims the outgoing body once.
std.http.get  pub fn get!(url: string) -> Result[Response, HttpError] $ Http  Fetches `url` with a GET and fails on a 4xx or 5xx status.
std.http.post  pub fn post![T < Serialize](url: string, value: T) -> Result[Response, HttpError] $ Http  Sends `value` as a JSON POST to `url` and fails on a 4xx or 5xx status.
std.http.ScriptedHttp  pub struct ScriptedHttp  The test `std.http.Http` provider: it answers from queued replies and records every request.
std.http.WireIdentity  pub struct WireIdentity  A wire request's PEM certificate chain and PEM private key.
std.http.WireRequest  pub struct WireRequest  The request bytes and transport settings exchanged with a host.
std.http.WireResponse  pub struct WireResponse  The response bytes exchanged with a host.
std.http.WireHttpError  pub enum WireHttpError  A host transport failure, including its typed payload.
std.http.WireHttp  pub trait WireHttp  The host-supplied HTTP transport over wire request and response values.
std.http.ServerError  pub enum ServerError  Why `serve!` stopped, or why a provider could not answer.
std.http.ServerLimits  pub struct ServerLimits  The server's bounds.
std.http.RequestId  pub struct RequestId  One request's identity: the provider's generation and a sequence number, so a late answer never reaches a later request.
std.http.Incoming  pub struct Incoming  An admitted request.
std.http.CancelReason  pub enum CancelReason  Why the provider asks a request to stop.
std.http.RequestEnd  pub enum RequestEnd  How a request ended: `Failed` tells the provider to cut a streamed body short, and `Abandoned` that a cleanup was cut short.
std.http.RequestProviders  pub struct RequestProviders  The outgoing providers a host binds for one request.
std.http.HttpServer  pub trait HttpServer  The server capability that `serve!` drives.
std.http.RequestInfo  pub trait RequestInfo  The context of the request being handled, which `serve!` provides to each handler call.
std.http.serve  pub fn serve![$ R]( handler: fn!(Request) -> Response $ R + RequestInfo, ) -> Result[void, ServerError] $ R + HttpServer  Runs `handler` for each incoming request until the server stops.
std.http.WireIncoming  pub struct WireIncoming  An admitted request in wire form.
std.http.WireServer  pub trait WireServer  What a host implements so `serve!` runs on it.
std.http.ScriptedServer  pub struct ScriptedServer  The test `std.http.HttpServer`: it admits queued requests in order and records each response.
std.http.FormError  pub enum FormError  Why query or form data could not be turned into a typed value, or the reverse.
