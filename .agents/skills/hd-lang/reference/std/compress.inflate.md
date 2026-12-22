# Module `std.compress.inflate`

The DEFLATE decoder (RFC 1951) behind `std.compress`.

std.compress.inflate.Stop  pub enum Stop  Why `Inflater.run` returned: the input ran out, the limit was reached, or the stream ended.
std.compress.inflate.Inflater  pub struct Inflater  The DEFLATE decoder: unread input, the bit buffer, the window, and the current block's tables.
