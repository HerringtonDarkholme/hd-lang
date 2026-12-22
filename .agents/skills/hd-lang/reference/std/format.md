# Module `std.format`

Turning values into text: `std.format.Display` for people, `std.format.Debug` for programmers.

std.format.Display  pub trait Display  The text of a value for people to read.
std.format.Debug  pub trait Debug  The developer-facing text of a value, which shows its structure.
std.format.DebugWriter  pub struct DebugWriter  What a hand-written `std.format.Debug` writes into.
std.format.DebugStruct  pub struct DebugStruct  The builder `std.format.DebugWriter.debug_struct` returns: add `field`s, then `finish`.
std.format.DebugTuple  pub struct DebugTuple  The builder `std.format.DebugWriter.debug_tuple` returns: add `std.format.DebugStruct.field`s, then `std.format.DebugStruct.finish`.
std.format.DebugList  pub struct DebugList  The builder `std.format.DebugWriter.debug_list` returns: add `entry` items, then `std.format.DebugTuple.finish`.
std.format.DebugMap  pub struct DebugMap  The builder `std.format.DebugWriter.debug_map` returns: add `std.format.DebugList.entry` pairs, then `std.format.DebugList.finish`.
std.format.debug  pub fn debug[T < Debug](value: T) -> string  Returns the text `std.format.Debug` writes for `value`.
std.format.dbg  pub fn dbg[Args < Tuple](values...: Args) -> void  Prints each value's debug text with the file, line and source expression, for troubleshooting.
