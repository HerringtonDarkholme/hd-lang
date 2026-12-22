# Module `std.archive.tar`

Tar streams, read and written in order.

std.archive.tar.Kind  pub enum Kind  What a tar entry is: a file, directory, symlink or hard link, or another kind by its flag.
std.archive.tar.Header  pub struct Header  One entry's metadata: name, kind, size, mode, modification time and owner.
std.archive.tar.TarError  pub enum TarError  Why a tar stream could not be read or written.
std.archive.tar.Archive  pub struct Archive[R < Read]  A tar stream read in order.
std.archive.tar.Builder  pub struct Builder[W < Write]  A tar stream written in order.
