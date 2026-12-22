# Module `std.path`

Join, split, compare and tidy file system paths without touching the disk.

std.path.posix  Paths written in the POSIX style, on any machine.
std.path.windows  Paths written in the Windows style, on any machine.
std.path.Dialect  pub enum Dialect  Names a path style, `Posix` or `Windows`, for providers that must not depend on the machine they run on.
std.path.Path  pub type Path(string)  A file system path.
std.path.absolute  pub fn absolute(path: Path) -> Result[Path, HostError] $ Sys  Makes `path` absolute by putting the working directory in front of a relative one, without checking the disk.
std.path.main_separator  pub fn main_separator() -> char  Returns the separator the running system prefers in paths: `/`, or `\` on Windows.
std.path.is_separator  pub fn is_separator(value: char) -> bool  Tells whether `value` separates path components on the running system: `/` everywhere, and `\` on Windows.
std.path.Component  pub enum Component  One piece of a path, as `Path.components` yields it.
std.path.Components  pub struct Components  The iterator that `Path.components` returns: the pieces of a path, front to back, or back to front with `.rev()`.
std.path.Ancestors  pub struct Ancestors  The iterator that `Path.ancestors` returns: the path, then its parent, and so on up to the top.
std.path.GlobError  pub struct GlobError  Why a glob pattern was refused: `pos` is the byte offset where the fault starts and `message` says what is wrong.
