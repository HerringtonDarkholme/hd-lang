# Module `std.url`

Parse, build and compare URLs, and percent-encode text for them.

std.url.UrlError  pub enum UrlError  Why text could not be read as a URL.
std.url.encode_component  pub fn encode_component(text: string, component: UrlComponent) -> string  Percent-encodes `text` so it is safe inside one part of a URL.
std.url.decode_component  pub fn decode_component(text: string) -> Result[string, UrlError]  Decodes `%XX` escapes in `text` as UTF-8.
std.url.Url  pub struct Url  A parsed URL, or relative reference: scheme, host, port, path, query and fragment.
std.url.UrlComponent  pub enum UrlComponent  The part of a URL that text is being encoded for.
