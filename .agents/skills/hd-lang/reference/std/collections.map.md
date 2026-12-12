# Module `std.collections.map`

`Map`, a uniquely owned hash map whose values may be non-copyable.

- [`Map`](#Map): A uniquely owned hash map whose values may be non-copyable.
- [`MapIter`](#MapIter): A cursor that borrows a `Map` and yields its keys and value references.
- [`MapIterMut`](#MapIterMut): A cursor that borrows a `Map` mutably and yields its keys and writable value references.
- [`MapKeys`](#MapKeys): A cursor that borrows a `Map` and yields its keys.
- [`MapValues`](#MapValues): A cursor that borrows a `Map` and yields references to its values.
- [`MapDrain`](#MapDrain): A borrowing cursor that moves all entries out and drops any unvisited entries.
- [`MapIntoIter`](#MapIntoIter): The consuming cursor of a `Map`; it moves each key and value out.

<a id="Map"></a>
## `Map`

```hd
pub struct Map[K < ?Copy & Eq & Hash, V < ?Copy]:
    # private fields omitted
```

A uniquely owned hash map whose values may be non-copyable.
See [std-collections.uniq-map.type](../../../spec/std/collections.md#r-std-collections.uniq-map.type).

<a id="Map.new"></a>
### `Map.new`

```hd
pub fn new() -> Map[K, V]
```

Returns an empty map.
See [std-collections.uniq-map.new](../../../spec/std/collections.md#r-std-collections.uniq-map.new).

<a id="Map.with_capacity"></a>
### `Map.with_capacity`

```hd
pub fn with_capacity(capacity: usize) -> Map[K, V]
```

Returns an empty map with room for at least `capacity` entries before growing.
See [std-collections.uniq-map.with-capacity](../../../spec/std/collections.md#r-std-collections.uniq-map.with-capacity).

<a id="Map.len"></a>
### `Map.len`

```hd
pub fn len(&self) -> usize
```

Returns the number of entries in the map.
See [std-collections.uniq-map.len](../../../spec/std/collections.md#r-std-collections.uniq-map.len).

<a id="Map.is_empty"></a>
### `Map.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

True exactly when the map has no entries.
See [std-collections.uniq-map.len](../../../spec/std/collections.md#r-std-collections.uniq-map.len).

<a id="Map.get_ref"></a>
### `Map.get_ref`

```hd
pub fn get_ref['a](&'a self, key: K) -> (&'a V)?
```

Returns a shared reference to the value for `key`, or `.None` when absent.
See [std-collections.uniq-map.get-ref](../../../spec/std/collections.md#r-std-collections.uniq-map.get-ref).

<a id="Map.get_mut"></a>
### `Map.get_mut`

```hd
pub fn get_mut['a](&'a mut self, key: K) -> (&'a mut V)?
```

Returns a mutable reference to the value for `key`, or `.None` when absent.
See [std-collections.uniq-map.get-mut](../../../spec/std/collections.md#r-std-collections.uniq-map.get-mut).

<a id="Map.get_or_insert"></a>
### `Map.get_or_insert`

```hd
pub fn get_or_insert['a](&'a mut self, key: K, default: V) -> &'a mut V
```

Returns a mutable reference to the value for `key`, inserting `default` when absent.
See [std-collections.uniq-map.get-or-insert](../../../spec/std/collections.md#r-std-collections.uniq-map.get-or-insert).

<a id="Map.iter"></a>
### `Map.iter`

```hd
pub fn iter['a](&'a self) -> MapIter[K, V, 'a]
```

Returns a cursor that borrows the map and yields its entries.
See [std-collections.uniq-map.iter](../../../spec/std/collections.md#r-std-collections.uniq-map.iter).

<a id="Map.iter_mut"></a>
### `Map.iter_mut`

```hd
pub fn iter_mut['a](&'a mut self) -> MapIterMut[K, V, 'a]
```

Returns a cursor that borrows the map mutably and yields each key with a writable reference to its value.
See [std-collections.uniq-map.iter-mut](../../../spec/std/collections.md#r-std-collections.uniq-map.iter-mut).

<a id="Map.values"></a>
### `Map.values`

```hd
pub fn values['a](&'a self) -> MapValues[K, V, 'a]
```

Returns a cursor that borrows the map and yields its values.
See [std-collections.uniq-map.values](../../../spec/std/collections.md#r-std-collections.uniq-map.values).

<a id="Map.reserve"></a>
### `Map.reserve`

```hd
pub fn reserve(&mut self, additional: usize) -> void
```

Reserves room for at least `additional` new entries, preserving every entry.
See [std-collections.uniq-map.reserve](../../../spec/std/collections.md#r-std-collections.uniq-map.reserve).

<a id="Map.retain"></a>
### `Map.retain`

```hd
pub fn retain[F < ?Copy & FnMut(&K, &mut V) -> bool](&mut self, mut keep: F) -> void
```

Keeps the entries accepted by `keep`, which may change their values in place.
See [std-collections.uniq-map.retain.fn-mut](../../../spec/std/collections.md#r-std-collections.uniq-map.retain.fn-mut).

<a id="Map.extend"></a>
### `Map.extend`

```hd
pub fn extend[I < ?Copy & Iterable[(K, V)]](&mut self, other: I) -> void
```

Moves each key-value pair into the map; a later equal key replaces the former value.
See [std-collections.uniq-map.extend](../../../spec/std/collections.md#r-std-collections.uniq-map.extend).

<a id="Map.drain"></a>
### `Map.drain`

```hd
pub fn drain['a](&'a mut self) -> MapDrain[K, V, 'a]
```

Borrows the map and moves every entry out, retaining its allocation.
See [std-collections.uniq-map.drain](../../../spec/std/collections.md#r-std-collections.uniq-map.drain).

<a id="Map.keys"></a>
### `Map.keys`

```hd
pub fn keys['a](&'a self) -> MapKeys[K, V, 'a]
```

Returns a cursor that borrows the map and yields its keys.
See [std-collections.uniq-map.keys](../../../spec/std/collections.md#r-std-collections.uniq-map.keys).

<a id="Map.insert"></a>
### `Map.insert`

```hd
pub fn insert(&mut self, key: K, value: V) -> V?
```

Moves `value` into the entry for `key`; returns the replaced value, or `.None` for a new key.
See [std-collections.uniq-map.insert](../../../spec/std/collections.md#r-std-collections.uniq-map.insert).

<a id="Map.contains_key"></a>
### `Map.contains_key`

```hd
pub fn contains_key(&self, key: K) -> bool
```

True exactly when the map has an entry whose key equals `key`.
See [std-collections.uniq-map.contains-key](../../../spec/std/collections.md#r-std-collections.uniq-map.contains-key).

<a id="Map.remove"></a>
### `Map.remove`

```hd
pub fn remove(&mut self, key: K) -> V?
```

Removes the entry for `key` and moves out its value, or returns `.None` when absent.
See [std-collections.uniq-map.remove](../../../spec/std/collections.md#r-std-collections.uniq-map.remove).

<a id="Map.clear"></a>
### `Map.clear`

```hd
pub fn clear(&mut self) -> void
```

Removes every entry and drops every value.
See [std-collections.uniq-map.clear](../../../spec/std/collections.md#r-std-collections.uniq-map.clear).

<a id="Map.capacity"></a>
### `Map.capacity`

```hd
pub fn capacity(&self) -> usize
```

Returns how many entries the map holds before it grows.
See [std-collections.map.capacity](../../../spec/std/collections.md#r-std-collections.map.capacity).

<a id="Map.shrink_to_fit"></a>
### `Map.shrink_to_fit`

```hd
pub fn shrink_to_fit(&mut self) -> void
```

Tries to release excess storage while preserving every entry.
See [std-collections.map.shrink-to-fit](../../../spec/std/collections.md#r-std-collections.map.shrink-to-fit).

<a id="Map.get"></a>
### `Map.get`

```hd
pub fn get(&self, key: K) -> V?
```

Returns a copy of the value for `key`, or `.None` when absent.
See [std-collections.uniq-map.get](../../../spec/std/collections.md#r-std-collections.uniq-map.get).

<a id="Map.entries"></a>
### `Map.entries`

```hd
pub fn entries(&self) -> List[(K, V)]
```

A new list of copies of the `(key, value)` pairs, in the map's iteration order.
See [std-collections.map.entries](../../../spec/std/collections.md#r-std-collections.map.entries).

<a id="Map.most_common"></a>
### `Map.most_common`

```hd
pub fn most_common(&self, n: usize) -> List[(K, usize)]
```

Returns the `n` pairs with the largest counts, largest first; equal counts keep the map's order.
See [std-collections.map.most-common](../../../spec/std/collections.md#r-std-collections.map.most-common).

<a id="MapIter"></a>
## `MapIter`

```hd
pub struct MapIter[K < Eq & Hash, V < ?Copy, 'a]:
    # private fields omitted
```

A cursor that borrows a `Map` and yields its keys and value references.
See [std-collections.uniq-map.iter](../../../spec/std/collections.md#r-std-collections.uniq-map.iter).

<a id="MapIterMut"></a>
## `MapIterMut`

```hd
pub struct MapIterMut[K < Eq & Hash, V < ?Copy, 'a]:
    # private fields omitted
```

A cursor that borrows a `Map` mutably and yields its keys and writable value references.
See [std-collections.uniq-map.iter-mut](../../../spec/std/collections.md#r-std-collections.uniq-map.iter-mut).

<a id="MapKeys"></a>
## `MapKeys`

```hd
pub struct MapKeys[K < Eq & Hash, V < ?Copy, 'a]:
    # private fields omitted
```

A cursor that borrows a `Map` and yields its keys.
See [std-collections.uniq-map.keys](../../../spec/std/collections.md#r-std-collections.uniq-map.keys).

<a id="MapValues"></a>
## `MapValues`

```hd
pub struct MapValues[K < Eq & Hash, V < ?Copy, 'a]:
    # private fields omitted
```

A cursor that borrows a `Map` and yields references to its values.
See [std-collections.uniq-map.values](../../../spec/std/collections.md#r-std-collections.uniq-map.values).

<a id="MapDrain"></a>
## `MapDrain`

```hd
pub struct MapDrain[K < Eq & Hash, V < ?Copy, 'a]:
    # private fields omitted
```

A borrowing cursor that moves all entries out and drops any unvisited entries.
See [std-collections.uniq-map.drain](../../../spec/std/collections.md#r-std-collections.uniq-map.drain).

<a id="MapIntoIter"></a>
## `MapIntoIter`

```hd
pub struct MapIntoIter[K < Eq & Hash, V < ?Copy]:
    # private fields omitted
```

The consuming cursor of a `Map`; it moves each key and value out.
See [std-collections.uniq-map.into-iter](../../../spec/std/collections.md#r-std-collections.uniq-map.into-iter).

Reference: [std.collections.map](spec/std/collections.md)
