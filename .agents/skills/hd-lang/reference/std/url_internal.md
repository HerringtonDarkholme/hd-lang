# Module `std.url_internal`

The URI and form implementation that `std.url` and `std.http` share.

std.url_internal.FormError  pub enum FormError  Why query or form data could not be turned into a typed value, or the reverse.
std.url_internal.message_form_encode  pub fn message_form_encode[T < Serialize](value: T) -> Result[List[(string, string)], FormError]
std.url_internal.message_form_decode  pub fn message_form_decode[T < Deserialize](pairs: &List[(string, string)]) -> Result[T, FormError]
std.url_internal.message_form_parse  pub fn message_form_parse(text: &string) -> Result[List[(string, string)], FormError]
std.url_internal.UrlComponent  pub enum UrlComponent  The part of a URL that text is being encoded for.
std.url_internal.url_encode_component  pub fn url_encode_component(text: &string, component: UrlComponent) -> string
std.url_internal.url_prepare_path  pub fn url_prepare_path(text: &string) -> string?
std.url_internal.url_decode_component  pub fn url_decode_component(text: &string, plus: bool) -> Result[string, usize]
std.url_internal.url_host_valid  pub fn url_host_valid(host: &string) -> bool
std.url_internal.url_ipv6  pub fn url_ipv6(address: &string) -> bool
std.url_internal.url_ipv4  pub fn url_ipv4(text: &string) -> bool
std.url_internal.UrlWire  pub trait UrlWire
std.url_internal.ClientUrl  pub struct ClientUrl
std.url_internal.client_url_parts  pub fn client_url_parts(url: string) -> ClientUrl
std.url_internal.redirect_url  pub fn redirect_url(base: string, location: string) -> string
std.url_internal.url_invalid_message  pub fn url_invalid_message(text: &string) -> string
