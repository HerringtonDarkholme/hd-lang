# Module `std.encoding.inline_keys`

std.encoding.inline_keys.InlineFactory  pub type InlineFactory = fn(usize?) -> (InlineShape?)  Makes the key description of a type, or of one of its variants, for a format that checks flattened keys; for format authors.
std.encoding.inline_keys.InlineFields  pub struct InlineFields  The key names a flattened type contributes to its parent object, and the descriptions of its own flattened parts; for format authors.
std.encoding.inline_keys.InlineShape  pub struct InlineShape  A static description of the keys a derived type can write, used by formats to catch duplicate keys; for format authors.
std.encoding.inline_keys.InlineCache  pub struct InlineCache
