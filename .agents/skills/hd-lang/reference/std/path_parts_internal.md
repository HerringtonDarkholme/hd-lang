# Module `std.path_parts_internal`

The component cursor that the path APIs share.

std.path_parts_internal.Component  pub enum Component  One piece of a path, as `Path.components` yields it.
std.path_parts_internal.ranges  pub fn ranges( text: string, start: usize, windows: bool, verbatim: bool, leading_dot: bool, ) -> List[(usize, usize)]
std.path_parts_internal.Components  pub struct Components  The iterator that `Path.components` returns: the pieces of a path, front to back, or back to front with `.rev()`.
std.path_parts_internal.components  pub fn components(path: Path, windows: bool) -> Components
std.path_parts_internal.starts_with  pub fn starts_with(path: Path, base: Path, windows: bool) -> bool
std.path_parts_internal.ends_with  pub fn ends_with(path: Path, base: Path, windows: bool) -> bool
std.path_parts_internal.file_prefix  pub fn file_prefix(path: Path, windows: bool) -> string?
std.path_parts_internal.filename_parent  pub fn filename_parent(path: Path, windows: bool) -> Path?
std.path_parts_internal.add_extension  pub fn add_extension(path: Path, extension: string, windows: bool) -> Path
std.path_parts_internal.Ancestors  pub struct Ancestors  The iterator that `Path.ancestors` returns: the path, then its parent, and so on up to the top.
std.path_parts_internal.ancestors  pub fn ancestors(path: Path, windows: bool) -> Ancestors
std.path_parts_internal.GlobPiece  pub enum GlobPiece
std.path_parts_internal.glob_component_matches  pub fn glob_component_matches(pieces: &List[GlobPiece], name: string) -> bool
std.path_parts_internal.GlobError  pub struct GlobError  Why a glob pattern was refused: `pos` is the byte offset where the fault starts and `message` says what is wrong.
std.path_parts_internal.parse_glob_component  pub fn parse_glob_component(component: string, base: usize) -> Result[List[GlobPiece], GlobError]
std.path_parts_internal.glob_matches  pub fn glob_matches(path: Path, pattern: string, windows: bool) -> Result[bool, GlobError]
