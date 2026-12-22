# Module `std.hash`

Hash map keys and compute CRC-32 and Adler-32 checksums.

std.hash.Fnv1a  pub struct Fnv1a  A 64-bit FNV-1a hasher whose digests never change.
std.hash.hash_of  pub fn hash_of[T < Hash](value: T) -> u64  Returns the hash of `value` under a fresh `std.hash.DefaultHasher`.
std.hash.DefaultHasher  pub struct DefaultHasher  The standard hasher, fast for general use.
std.hash.crc32  pub fn crc32(bytes: &List[u8], start: u32 = 0) -> u32  Returns the CRC-32 of `bytes`: the checksum of gzip, zip and PNG.
std.hash.adler32  pub fn adler32(bytes: &List[u8], start: u32 = 1) -> u32  Returns the Adler-32 of `bytes`: the checksum of zlib.
std.hash.Hash  pub trait Hash  A type whose values write their hash bytes to a `Hasher`; a map key needs it with `Eq`.
std.hash.Hasher  pub trait Hasher  A sink that hashes the bytes written to it; its methods change it through `&mut self`.
