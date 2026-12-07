# Module `std.collections.map`

The `Map` methods: `len`, `get` and `remove`, which are intrinsics, and those written in hd.

- [`MapKeys`](#MapKeys): A snapshot cursor over a map's keys.
- [`MapValues`](#MapValues): A snapshot cursor over a map's values.
- [`MapDrain`](#MapDrain): A borrowed cursor over the entries removed by `Map.drain`.
- [`Map`](#Map)

<a id="MapKeys"></a>
## `MapKeys`

```hd
pub struct MapKeys[K < Eq & Hash, V]:
    # private fields omitted
```

A snapshot cursor over a map's keys.
See [std-collections.map.keys.cursor-type](../../../spec/std/collections.md#r-std-collections.map.keys.cursor-type).

<a id="MapValues"></a>
## `MapValues`

```hd
pub struct MapValues[K < Eq & Hash, V]:
    # private fields omitted
```

A snapshot cursor over a map's values.
See [std-collections.map.values.cursor-type](../../../spec/std/collections.md#r-std-collections.map.values.cursor-type).

<a id="MapDrain"></a>
## `MapDrain`

```hd
pub struct MapDrain[K < Eq & Hash, V, 'a]:
    # private fields omitted
```

A borrowed cursor over the entries removed by `Map.drain`.
See [std-collections.map.drain](../../../spec/std/collections.md#r-std-collections.map.drain).

<a id="Map"></a>
## `Map`

```hd
impl[K < Eq & Hash, V] Map[K, V]
```

<a id="Map.with_capacity"></a>
### `Map.with_capacity`

```hd
pub fn with_capacity(capacity: usize) -> Map[K, V]
```

Returns an empty map with room for at least `capacity` entries before growing.
See [std-collections.map.with-capacity](../../../spec/std/collections.md#r-std-collections.map.with-capacity).

<a id="Map.reserve"></a>
### `Map.reserve`

```hd
pub fn reserve(&mut self, additional: usize) -> void
```

Reserves room for `additional` new entries, leaving other copies unchanged.
See [std-collections.map.reserve](../../../spec/std/collections.md#r-std-collections.map.reserve).

<a id="Map.capacity"></a>
### `Map.capacity`

```hd
pub fn capacity(&self) -> usize
```

Returns the number of entries this storage can hold before growing.
See [std-collections.map.capacity](../../../spec/std/collections.md#r-std-collections.map.capacity).

<a id="Map.shrink_to_fit"></a>
### `Map.shrink_to_fit`

```hd
pub fn shrink_to_fit(&mut self) -> void
```

Tries to release excess storage while preserving every entry.
See [std-collections.map.shrink-to-fit](../../../spec/std/collections.md#r-std-collections.map.shrink-to-fit).

<a id="Map.len"></a>
### `Map.len`

```hd
pub fn len(self) -> usize
```

Returns the number of entries.
See [std-collections.core.methods](../../../spec/std/collections.md#r-std-collections.core.methods).

<a id="Map.get"></a>
### `Map.get`

```hd
pub fn get(self, key: K) -> V?
```

Returns `.Some` of a copy of the value for `key`, or `.None` when the map has no equal key.
See [std-collections.core.methods](../../../spec/std/collections.md#r-std-collections.core.methods).

<a id="Map.get_mut"></a>
### `Map.get_mut`

```hd
pub fn get_mut['a](&'a mut self, key: K) -> (&'a mut V)?
```

Borrows the value for `key` mutably, or returns `.None` when absent.
See [std-collections.map.get-mut.optional](../../../spec/std/collections.md#r-std-collections.map.get-mut.optional).

<a id="Map.remove"></a>
### `Map.remove`

```hd
pub fn remove(&mut self, key: K) -> V?
```

Removes the entry for `key` and returns its value, or `.None` when the map has no equal key.
See [std-collections.core.changing-ref](../../../spec/std/collections.md#r-std-collections.core.changing-ref).

<a id="Map.retain"></a>
### `Map.retain`

```hd
pub fn retain[F < ?Copy & FnMut(&K, &mut V) -> bool](&mut self, mut keep: F) -> void
```

Keeps entries selected by `keep`, which may change their values.
See [std-collections.map.retain](../../../spec/std/collections.md#r-std-collections.map.retain).

<a id="Map.extend"></a>
### `Map.extend`

```hd
pub fn extend[I < ?Copy & Iterable[(K, V)]](&mut self, other: I) -> void
```

Inserts entries in order, replacing values of equal keys.
See [std-collections.map.extend](../../../spec/std/collections.md#r-std-collections.map.extend).

<a id="Map.drain"></a>
### `Map.drain`

```hd
pub fn drain['a](&'a mut self) -> MapDrain[K, V, 'a]
```

Empties this map and yields its entries while borrowing it.
See [std-collections.map.drain](../../../spec/std/collections.md#r-std-collections.map.drain).

<a id="Map.get_or_insert"></a>
### `Map.get_or_insert`

```hd
pub fn get_or_insert(&mut self, key: K, default: V) -> &mut V
```

Returns a mutable reference to the value for `key`; when the map has no equal key, inserts `default` first.
See [std-collections.map.get-or-insert](../../../spec/std/collections.md#r-std-collections.map.get-or-insert).

<a id="Map.contains_key"></a>
### `Map.contains_key`

```hd
pub fn contains_key(&self, key: K) -> bool
```

True when the map has an entry for `key`.
See [std-collections.map.contains-key](../../../spec/std/collections.md#r-std-collections.map.contains-key).

<a id="Map.keys"></a>
### `Map.keys`

```hd
pub fn keys(&self) -> MapKeys[K, V]
```

A lazy cursor over a snapshot of the map's keys, in iteration order.
See [std-collections.map.keys.cursor](../../../spec/std/collections.md#r-std-collections.map.keys.cursor).

<a id="Map.values"></a>
### `Map.values`

```hd
pub fn values(&self) -> MapValues[K, V]
```

A lazy cursor over a snapshot of the map's values, in iteration order.
See [std-collections.map.values.cursor](../../../spec/std/collections.md#r-std-collections.map.values.cursor).

<a id="Map.is_empty"></a>
### `Map.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

True exactly when the map has no entries.
See [std-collections.map.is-empty](../../../spec/std/collections.md#r-std-collections.map.is-empty).

<a id="Map.entries"></a>
### `Map.entries`

```hd
pub fn entries(&self) -> List[(K, V)]
```

A new list of the `(key, value)` pairs, in the map's iteration order.
See [std-collections.map.entries](../../../spec/std/collections.md#r-std-collections.map.entries).

<a id="Map.most_common"></a>
### `Map.most_common`

```hd
pub fn most_common(&self, n: usize) -> List[(K, usize)]
```

Returns the `n` pairs with the largest counts, largest first; equal counts keep the map's order.
See [std-collections.map.most-common](../../../spec/std/collections.md#r-std-collections.map.most-common).

<a id="Map.insert"></a>
### `Map.insert`

```hd
pub fn insert(&mut self, key: K, value: V) -> V?
```

Inserts a value and returns the previous value, if any, without replacing an equal stored key.
See [std-collections.map.insert.value](../../../spec/std/collections.md#r-std-collections.map.insert.value).

<a id="Map.clear"></a>
### `Map.clear`

```hd
pub fn clear(&mut self) -> void
```

Removes all entries from this map, leaving other copies unchanged.
See [std-collections.map.clear.value](../../../spec/std/collections.md#r-std-collections.map.clear.value).

Reference: [std.collections.map](spec/std/collections.md)
