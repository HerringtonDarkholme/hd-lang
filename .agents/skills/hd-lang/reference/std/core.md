# Module `std.core`

The core declarations that the primitives, `List`, `Map`, `Option` and `Result` name.

std.core.Copy  pub trait Copy  Marks a type whose values copy.
std.core.Clone  pub trait Clone  A type whose values `clone` duplicates.
std.core.Eq  pub trait Eq  The one equality trait: `==` and `!=` invoke its `eq`, which must be reflexive.
std.core.Hasher  pub trait Hasher  A sink that hashes the bytes written to it; its methods change it through `&mut self`.
std.core.Hash  pub trait Hash  A type whose values write their hash bytes to a `Hasher`; a map key needs it with `Eq`.
std.core.bytes_len  pub fn bytes_len(text: string) -> usize  The number of bytes in `text`.
std.core.bytes_mismatch  pub fn bytes_mismatch(left: string, right: string) -> usize  The offset of the first differing byte, or the shorter length when one string is a prefix of the other.
std.core.char_scalar  pub fn char_scalar(value: char) -> u32  The scalar value of `value`: a `char` is its scalar value at run time.
std.core.string_to_bytes  pub fn string_to_bytes(text: string) -> List[u8]
