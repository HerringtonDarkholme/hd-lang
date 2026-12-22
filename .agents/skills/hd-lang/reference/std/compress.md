# Module `std.compress`

Compression and decompression of DEFLATE data, as raw DEFLATE, zlib or gzip.

std.compress.Format  pub enum Format  The container around DEFLATE data: `Deflate` (raw), `Zlib` or `Gzip`.
std.compress.Level  pub struct Level  How hard the encoder looks for matches, from 0 to 9.
std.compress.CompressError  pub enum CompressError  Why compressed data could not be decoded.
std.compress.compress  pub fn compress(bytes: List[u8], format: Format, level: Level = Level::default()) -> List[u8]  Returns `bytes` compressed in `format` at `level`.
std.compress.decompress  pub fn decompress( bytes: List[u8], format: Format, max_size: usize, ) -> Result[List[u8], CompressError]  Returns the bytes decoded from `format` data, refusing to produce more than `max_size`.
std.compress.Decompressor  pub struct Decompressor  A decoder fed in pieces.
std.compress.Compressor  pub struct Compressor  An encoder fed in pieces.
std.compress.Encoder  pub struct Encoder[W < Write]  A `Write` sink that compresses into `inner`.
std.compress.Decoder  pub struct Decoder[R < Read]  A `Read` source that decompresses what `inner` holds.
