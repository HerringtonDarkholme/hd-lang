# Module `std.collections.uniq_map`

`UniqMap`, a uniquely owned hash map whose values may be non-copyable.

- [`UniqMap`](#UniqMap): A uniquely owned hash map whose values may be non-copyable.
- [`UniqMapIter`](#UniqMapIter): A cursor that borrows a `UniqMap` and yields its keys and value references.
- [`UniqMapIterMut`](#UniqMapIterMut): A cursor that borrows a `UniqMap` mutably and yields its keys and writable value references.
- [`UniqMapKeys`](#UniqMapKeys): A cursor that borrows a `UniqMap` and yields its keys.
- [`UniqMapValues`](#UniqMapValues): A cursor that borrows a `UniqMap` and yields references to its values.
- [`UniqMapDrain`](#UniqMapDrain): A borrowing cursor that moves all entries out and drops any unvisited entries.
- [`UniqMapIntoIter`](#UniqMapIntoIter): The consuming cursor of a `UniqMap`; it moves each key and value out.

<a id="UniqMap"></a>
## `UniqMap`

```hd
pub struct UniqMap[K < Eq & Hash, V < ?Copy]:
    # private fields omitted
```

A uniquely owned hash map whose values may be non-copyable.
See [std-collections.uniq-map.type](../../../spec/std/collections.md#r-std-collections.uniq-map.type).

<a id="UniqMap.new"></a>
### `UniqMap.new`

```hd
pub fn new() -> UniqMap[K, V]
```

Returns an empty map.
See [std-collections.uniq-map.new](../../../spec/std/collections.md#r-std-collections.uniq-map.new).

<a id="UniqMap.with_capacity"></a>
### `UniqMap.with_capacity`

```hd
pub fn with_capacity(capacity: usize) -> UniqMap[K, V]
```

Returns an empty map with room for at least `capacity` entries before growing.
See [std-collections.uniq-map.with-capacity](../../../spec/std/collections.md#r-std-collections.uniq-map.with-capacity).

<a id="UniqMap.len"></a>
### `UniqMap.len`

```hd
pub fn len(&self) -> usize
```

Returns the number of entries in the map.
See [std-collections.uniq-map.len](../../../spec/std/collections.md#r-std-collections.uniq-map.len).

<a id="UniqMap.is_empty"></a>
### `UniqMap.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

True exactly when the map has no entries.
See [std-collections.uniq-map.len](../../../spec/std/collections.md#r-std-collections.uniq-map.len).

<a id="UniqMap.get_ref"></a>
### `UniqMap.get_ref`

```hd
pub fn get_ref['a](&'a self, key: K) -> (&'a V)?
```

Returns a shared reference to the value for `key`, or `.None` when absent.
See [std-collections.uniq-map.get-ref](../../../spec/std/collections.md#r-std-collections.uniq-map.get-ref).

<a id="UniqMap.get_mut"></a>
### `UniqMap.get_mut`

```hd
pub fn get_mut['a](&'a mut self, key: K) -> (&'a mut V)?
```

Returns a mutable reference to the value for `key`, or `.None` when absent.
See [std-collections.uniq-map.get-mut](../../../spec/std/collections.md#r-std-collections.uniq-map.get-mut).

<a id="UniqMap.get_or_insert"></a>
### `UniqMap.get_or_insert`

```hd
pub fn get_or_insert['a](&'a mut self, key: K, default: V) -> &'a mut V
```

Returns a mutable reference to the value for `key`, inserting `default` when absent.
See [std-collections.uniq-map.get-or-insert](../../../spec/std/collections.md#r-std-collections.uniq-map.get-or-insert).

<a id="UniqMap.iter"></a>
### `UniqMap.iter`

```hd
pub fn iter['a](&'a self) -> UniqMapIter[K, V, 'a]
```

Returns a cursor that borrows the map and yields its entries.
See [std-collections.uniq-map.iter](../../../spec/std/collections.md#r-std-collections.uniq-map.iter).

<a id="UniqMap.iter_mut"></a>
### `UniqMap.iter_mut`

```hd
pub fn iter_mut['a](&'a mut self) -> UniqMapIterMut[K, V, 'a]
```

Returns a cursor that borrows the map mutably and yields each key with a writable reference to its value.
See [std-collections.uniq-map.iter-mut](../../../spec/std/collections.md#r-std-collections.uniq-map.iter-mut).

<a id="UniqMap.values"></a>
### `UniqMap.values`

```hd
pub fn values['a](&'a self) -> UniqMapValues[K, V, 'a]
```

Returns a cursor that borrows the map and yields its values.
See [std-collections.uniq-map.values](../../../spec/std/collections.md#r-std-collections.uniq-map.values).

<a id="UniqMap.reserve"></a>
### `UniqMap.reserve`

```hd
pub fn reserve(&mut self, additional: usize) -> void
```

Reserves room for at least `additional` new entries, preserving every entry.
See [std-collections.uniq-map.reserve](../../../spec/std/collections.md#r-std-collections.uniq-map.reserve).

<a id="UniqMap.retain"></a>
### `UniqMap.retain`

```hd
pub fn retain[F < ?Copy & FnMut(&K, &mut V) -> bool](&mut self, mut keep: F) -> void
```

Keeps the entries accepted by `keep`, which may change their values in place.
See [std-collections.uniq-map.retain.fn-mut](../../../spec/std/collections.md#r-std-collections.uniq-map.retain.fn-mut).

<a id="UniqMap.extend"></a>
### `UniqMap.extend`

```hd
pub fn extend[I < ?Copy & Iterable[(K, V)]](&mut self, other: I) -> void
```

Moves each key-value pair into the map; a later equal key replaces the former value.
See [std-collections.uniq-map.extend](../../../spec/std/collections.md#r-std-collections.uniq-map.extend).

<a id="UniqMap.drain"></a>
### `UniqMap.drain`

```hd
pub fn drain['a](&'a mut self) -> UniqMapDrain[K, V, 'a]
```

Borrows the map and moves every entry out, retaining its allocation.
See [std-collections.uniq-map.drain](../../../spec/std/collections.md#r-std-collections.uniq-map.drain).

<a id="UniqMap.keys"></a>
### `UniqMap.keys`

```hd
pub fn keys['a](&'a self) -> UniqMapKeys[K, V, 'a]
```

Returns a cursor that borrows the map and yields its keys.
See [std-collections.uniq-map.keys](../../../spec/std/collections.md#r-std-collections.uniq-map.keys).

<a id="UniqMap.insert"></a>
### `UniqMap.insert`

```hd
pub fn insert(&mut self, key: K, value: V) -> V?
```

Moves `value` into the entry for `key`; returns the replaced value, or `.None` for a new key.
See [std-collections.uniq-map.insert](../../../spec/std/collections.md#r-std-collections.uniq-map.insert).

<a id="UniqMap.contains_key"></a>
### `UniqMap.contains_key`

```hd
pub fn contains_key(&self, key: K) -> bool
```

True exactly when the map has an entry whose key equals `key`.
See [std-collections.uniq-map.contains-key](../../../spec/std/collections.md#r-std-collections.uniq-map.contains-key).

<a id="UniqMap.remove"></a>
### `UniqMap.remove`

```hd
pub fn remove(&mut self, key: K) -> V?
```

Removes the entry for `key` and moves out its value, or returns `.None` when absent.
See [std-collections.uniq-map.remove](../../../spec/std/collections.md#r-std-collections.uniq-map.remove).

<a id="UniqMap.clear"></a>
### `UniqMap.clear`

```hd
pub fn clear(&mut self) -> void
```

Removes every entry and drops every value.
See [std-collections.uniq-map.clear](../../../spec/std/collections.md#r-std-collections.uniq-map.clear).

<a id="UniqMap.get"></a>
### `UniqMap.get`

```hd
pub fn get(&self, key: K) -> V?
```

Returns a copy of the value for `key`, or `.None` when absent.
See [std-collections.uniq-map.get](../../../spec/std/collections.md#r-std-collections.uniq-map.get).

<a id="UniqMapIter"></a>
## `UniqMapIter`

```hd
pub struct UniqMapIter[K < Eq & Hash, V < ?Copy, 'a]:
    # private fields omitted
```

A cursor that borrows a `UniqMap` and yields its keys and value references.
See [std-collections.uniq-map.iter](../../../spec/std/collections.md#r-std-collections.uniq-map.iter).

<a id="UniqMapIterMut"></a>
## `UniqMapIterMut`

```hd
pub struct UniqMapIterMut[K < Eq & Hash, V < ?Copy, 'a]:
    # private fields omitted
```

A cursor that borrows a `UniqMap` mutably and yields its keys and writable value references.
See [std-collections.uniq-map.iter-mut](../../../spec/std/collections.md#r-std-collections.uniq-map.iter-mut).

<a id="UniqMapKeys"></a>
## `UniqMapKeys`

```hd
pub struct UniqMapKeys[K < Eq & Hash, V < ?Copy, 'a]:
    # private fields omitted
```

A cursor that borrows a `UniqMap` and yields its keys.
See [std-collections.uniq-map.keys](../../../spec/std/collections.md#r-std-collections.uniq-map.keys).

<a id="UniqMapValues"></a>
## `UniqMapValues`

```hd
pub struct UniqMapValues[K < Eq & Hash, V < ?Copy, 'a]:
    # private fields omitted
```

A cursor that borrows a `UniqMap` and yields references to its values.
See [std-collections.uniq-map.values](../../../spec/std/collections.md#r-std-collections.uniq-map.values).

<a id="UniqMapDrain"></a>
## `UniqMapDrain`

```hd
pub struct UniqMapDrain[K < Eq & Hash, V < ?Copy, 'a]:
    # private fields omitted
```

A borrowing cursor that moves all entries out and drops any unvisited entries.
See [std-collections.uniq-map.drain](../../../spec/std/collections.md#r-std-collections.uniq-map.drain).

<a id="UniqMapIntoIter"></a>
## `UniqMapIntoIter`

```hd
pub struct UniqMapIntoIter[K < Eq & Hash, V < ?Copy]:
    # private fields omitted
```

The consuming cursor of a `UniqMap`; it moves each key and value out.
See [std-collections.uniq-map.into-iter](../../../spec/std/collections.md#r-std-collections.uniq-map.into-iter).

Reference: [std.collections.uniq_map](spec/std/collections.md)
