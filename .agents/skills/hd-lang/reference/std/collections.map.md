# Module `std.collections.map`

Look up values by key, count occurrences and group items.

std.collections.map.Map  pub struct Map[K < Eq & Hash, V]  A table from keys to values, with at most one value per key.
std.collections.map.MapIter  pub struct MapIter[K < Eq & Hash, V, 'a]  A cursor that borrows a `std.collections.map.Map` and yields its keys and value references.
std.collections.map.MapIterMut  pub struct MapIterMut[K < Eq & Hash, V, 'a]  A cursor that borrows a `std.collections.map.Map` mutably and yields its keys and writable value references.
std.collections.map.MapKeys  pub struct MapKeys[K < Eq & Hash, V, 'a]  A cursor that borrows a `std.collections.map.Map` and yields its keys.
std.collections.map.MapValues  pub struct MapValues[K < Eq & Hash, V, 'a]  A cursor that borrows a `std.collections.map.Map` and yields references to its values.
std.collections.map.MapDrain  pub struct MapDrain[K < Eq & Hash, V, 'a]  A borrowing cursor that moves all entries out and drops any unvisited entries.
std.collections.map.MapIntoIter  pub struct MapIntoIter[K < Eq & Hash, V]  The consuming cursor of a `std.collections.map.Map`; it moves each key and value out.
