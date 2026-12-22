# Module `std.archive.names`

The destination checks that `tar` and `zip` share when they unpack entries under a directory.

std.archive.names.local_parts  pub fn local_parts(name: string) -> List[string]?
std.archive.names.rooted  pub fn rooted(text: string) -> bool
std.archive.names.under  pub fn under(dest: Path, parts: &List[string]) -> Path
std.archive.names.make_parent  pub fn make_parent!(dest: Path, parts: &List[string]) -> Result[void, FsError] $ FsWrite
