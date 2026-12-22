# Module `std.archive.zip`

Zip archives, read through their central directory and written one entry at a time.

std.archive.zip.Method  pub enum Method  How an entry's bytes are stored: `Stored` as they are, `Deflated`, or another method by its number.
std.archive.zip.Entry  pub struct Entry  One entry of the central directory: name, method, sizes, CRC-32, time and mode.
std.archive.zip.FileOptions  pub struct FileOptions  How `std.archive.zip.Writer.start_file` stores an entry.
std.archive.zip.ZipError  pub enum ZipError  Why a zip could not be read or written.
std.archive.zip.Archive  pub struct Archive  A zip read through its central directory.
std.archive.zip.EntryReader  pub struct EntryReader  The bytes of one entry, as a `Read` source.
std.archive.zip.Writer  pub struct Writer[W < Write]  A zip written as a stream.
