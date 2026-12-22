# Module `std.encoding.hex`

Bytes as hexadecimal text, and back.

std.encoding.hex.hex_encode  pub fn hex_encode(bytes: &List[u8]) -> string  Writes the bytes as lowercase hex text, two digits per byte.
std.encoding.hex.hex_decode  pub fn hex_decode(text: string) -> Result[List[u8], DecodeError]  Reads hex text into bytes, or returns the first error.
