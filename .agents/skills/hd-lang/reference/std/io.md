# Module `std.io`

Read and write bytes: the traits every stream shares, and tools to buffer and copy them.

std.io.IoError  pub enum IoError  Why a read, write or flush failed.
std.io.Read  pub trait Read  A source of bytes read in chunks.
std.io.ByRef  pub struct ByRef[R < Read]  A forwarding reader retaining a concrete counted cursor.
std.io.DynRead  pub struct DynRead  A forwarding reader retaining an erased counted cursor.
std.io.Write  pub trait Write  A sink of bytes.
std.io.Empty  pub struct Empty  A reader that is always at the end, and a writer that discards everything.
std.io.empty  pub fn empty() -> Empty  Returns a reader that is always at the end of input.
std.io.Sink  pub struct Sink  A writer that accepts bytes and throws them away.
std.io.sink  pub fn sink() -> Sink  Returns a writer that discards every byte.
std.io.SeekFrom  pub enum SeekFrom  A position to seek to: an absolute offset, or a signed distance from the end or the current position.
std.io.Seek  pub trait Seek  A stream with a position you can move.
std.io.ReadAt  pub trait ReadAt  A source you can read at any offset, without a moving position.
std.io.read_to_end  pub fn read_to_end![R < Read](source: &mut R) -> Result[List[u8], IoError]  Reads `source` to its end and returns every byte.
std.io.read_exact  pub fn read_exact![R < Read](source: &mut R, count: usize) -> Result[List[u8], IoError]  Reads exactly `count` bytes without reading past them.
std.io.read_to_string  pub fn read_to_string![R < Read](source: &mut R) -> Result[string, IoError]  Reads the remaining bytes as UTF-8 text.
std.io.Take  pub struct Take[R < Read]  A reader limited to a number of bytes, from `std.io.Read.take`.
std.io.Chain  pub struct Chain[A < Read, B < Read]  A reader that reads one source and then another, from `std.io.Read.chain`.
std.io.Bytes  pub struct Bytes[R < Read]  A cursor that yields single bytes, from `std.io.Read.bytes`.
std.io.copy  pub fn copy![R < Read, W < Write](source: &mut R, sink: &mut W) -> Result[u64, IoError]  Copies every byte from `source` to `sink`, flushes it, and returns the count.
std.io.Cursor  pub struct Cursor  A stream over bytes in memory, readable and writable.
std.io.BufReader  pub struct BufReader[R < Read]  A reader with a buffer, for reading lines and delimited records.
std.io.Lines  pub struct Lines[R < Read]  The lines of a `std.io.BufReader`, each with its line ending: `next!` returns the next one, or `.None` at the end of input.
std.io.Split  pub struct Split[R < Read]  Byte records from a buffered reader; each record excludes its delimiter.
std.io.BufWriter  pub struct BufWriter[W < Write]  A writer that batches small writes into larger ones.
std.io.write_lines  pub fn write_lines![W < Write, I < Iterable[string]]( sink: &mut W, lines: I, ) -> Result[void, IoError]  Writes strings verbatim, without adding endings or flushing; endings belong to the caller.
std.io.write_fmt  pub fn write_fmt![W < Write, T < Display](sink: &mut W, value: T) -> Result[void, IoError]  Writes a value's display text without implicitly flushing the sink.
std.io.stdout  pub fn stdout() -> *mut dyn Write $ Console  The covering Console provider's exact-byte standard-output writer.
std.io.stderr  pub fn stderr() -> *mut dyn Write $ Console  The covering Console provider's exact-byte standard-error writer.
