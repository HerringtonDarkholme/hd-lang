# Module `std.collections.map`

`Map`, a uniquely owned hash map whose values may be non-copyable.

<a id="Map"></a>
## `Map`

```hd
pub struct Map[K < Eq & Hash, V]:
    # private fields omitted
```

A uniquely owned hash map whose values may be non-copyable.
See [std-collections.map.type](spec/std/collections.md#r-std-collections.map.type).

`impl Map`

<h3 id="Map.new"><code>pub fn new() -&gt; Map[K, V]</code></h3>

Returns an empty map.
See [std-collections.map.with-capacity](spec/std/collections.md#r-std-collections.map.with-capacity).

<h3 id="Map.with_capacity"><code>pub fn with_capacity(capacity: usize) -&gt; Map[K, V]</code></h3>

Returns an empty map with room for at least `capacity` entries before growing.
See [std-collections.map.with-capacity](spec/std/collections.md#r-std-collections.map.with-capacity).

<h3 id="Map.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns the number of entries in the map.
See [std-collections.map.len](spec/std/collections.md#r-std-collections.map.len).

<h3 id="Map.is_empty"><code>pub fn is_empty(&amp;self) -&gt; bool</code></h3>

True exactly when the map has no entries.
See [std-collections.map.len](spec/std/collections.md#r-std-collections.map.len).

<h3 id="Map.clear"><code>pub fn clear(&amp;mut self) -&gt; void</code></h3>

Removes every entry and drops every value.
See [std-collections.map.clear.value](spec/std/collections.md#r-std-collections.map.clear.value).

<h3 id="Map.capacity"><code>pub fn capacity(&amp;self) -&gt; usize</code></h3>

Returns how many entries the map holds before it grows.
See [std-collections.map.capacity](spec/std/collections.md#r-std-collections.map.capacity).

<h3 id="Map.get_ref"><code>pub fn get_ref['a](&amp;'a self, key: &amp;K) -&gt; (&amp;'a V)?</code></h3>

Returns a shared reference to the value for `key`, or `.None` when absent.
See [std-collections.map.get-ref](spec/std/collections.md#r-std-collections.map.get-ref).

<h3 id="Map.get_mut"><code>pub fn get_mut['a](&amp;'a mut self, key: &amp;K) -&gt; (&amp;'a mut V)?</code></h3>

Returns a mutable reference to the value for `key`, or `.None` when absent.
See [std-collections.map.get-mut.optional](spec/std/collections.md#r-std-collections.map.get-mut.optional).

<h3 id="Map.get_or_insert"><code>pub fn get_or_insert['a](&amp;'a mut self, key: K, default: V) -&gt; &amp;'a mut V</code></h3>

Returns a mutable reference to the value for `key`, inserting `default` when absent.
See [std-collections.map.get-or-insert](spec/std/collections.md#r-std-collections.map.get-or-insert).

<h3 id="Map.iter"><code>pub fn iter['a](&amp;'a self) -&gt; MapIter[K, V, 'a]</code></h3>

Returns a cursor that borrows the map and yields its entries.
See [std-collections.map.iter-key-refs](spec/std/collections.md#r-std-collections.map.iter-key-refs).

<h3 id="Map.iter_mut"><code>pub fn iter_mut['a](&amp;'a mut self) -&gt; MapIterMut[K, V, 'a]</code></h3>

Returns a cursor that borrows the map mutably and yields each key with a writable reference to its value.
See [std-collections.map.iter-mut-key-refs](spec/std/collections.md#r-std-collections.map.iter-mut-key-refs).

<h3 id="Map.values"><code>pub fn values['a](&amp;'a self) -&gt; MapValues[K, V, 'a]</code></h3>

Returns a cursor that borrows the map and yields its values.
See [std-collections.map.values.cursor](spec/std/collections.md#r-std-collections.map.values.cursor).

<h3 id="Map.reserve"><code>pub fn reserve(&amp;mut self, additional: usize) -&gt; void</code></h3>

Reserves room for at least `additional` new entries, preserving every entry.
See [std-collections.map.reserve](spec/std/collections.md#r-std-collections.map.reserve).

<h3 id="Map.retain"><code>pub fn retain[F &lt; FnMut(&amp;K, &amp;mut V) -&gt; bool](&amp;mut self, mut keep: F) -&gt; void</code></h3>

Keeps the entries accepted by `keep`, which may change their values in place.
See [std-collections.map.retain](spec/std/collections.md#r-std-collections.map.retain).

<h3 id="Map.extend"><code>pub fn extend[I &lt; Iterable[(K, V)]](&amp;mut self, other: I) -&gt; void</code></h3>

Moves each key-value pair into the map; a later equal key replaces the former value.
See [std-collections.map.extend](spec/std/collections.md#r-std-collections.map.extend).

<h3 id="Map.drain"><code>pub fn drain['a](&amp;'a mut self) -&gt; MapDrain[K, V, 'a]</code></h3>

Borrows the map and moves every entry out, retaining its allocation.
See [std-collections.map.drain](spec/std/collections.md#r-std-collections.map.drain).

<h3 id="Map.keys"><code>pub fn keys['a](&amp;'a self) -&gt; MapKeys[K, V, 'a]</code></h3>

Returns a cursor that borrows the map and yields its keys.
See [std-collections.map.keys.ref-cursor](spec/std/collections.md#r-std-collections.map.keys.ref-cursor).

<h3 id="Map.insert"><code>pub fn insert(&amp;mut self, key: K, value: V) -&gt; V?</code></h3>

Moves `value` into the entry for `key`; returns the replaced value, or `.None` for a new key.
See [std-collections.map.insert.value](spec/std/collections.md#r-std-collections.map.insert.value).

<h3 id="Map.contains_key"><code>pub fn contains_key(&amp;self, key: &amp;K) -&gt; bool</code></h3>

True exactly when the map has an entry whose key equals `key`.
See [std-collections.map.contains-key](spec/std/collections.md#r-std-collections.map.contains-key).

<h3 id="Map.remove"><code>pub fn remove(&amp;mut self, key: &amp;K) -&gt; V?</code></h3>

Removes the entry for `key` and moves out its value, or returns `.None` when absent.
See [std-collections.map.remove](spec/std/collections.md#r-std-collections.map.remove).

<h3 id="Map.shrink_to_fit"><code>pub fn shrink_to_fit(&amp;mut self) -&gt; void</code></h3>

Tries to release excess storage while preserving every entry.
See [std-collections.map.shrink-to-fit](spec/std/collections.md#r-std-collections.map.shrink-to-fit).

<h3 id="Map.get"><code>pub fn get['a](&amp;'a self, key: &amp;K) -&gt; (&amp;'a V)?</code></h3>

Returns a shared reference to the value for `key`, or `.None` when absent.
See [std-collections.map.get-borrowed](spec/std/collections.md#r-std-collections.map.get-borrowed).

<h3 id="Map.entries"><code>pub fn entries(&amp;self) -&gt; List[(K, V)]</code></h3>

A new list of copies of the `(key, value)` pairs, in the map's iteration order.
See [std-collections.map.entries.clone-elements](spec/std/collections.md#r-std-collections.map.entries.clone-elements).

<h3 id="Map.most_common"><code>pub fn most_common(&amp;self, n: usize) -&gt; List[(K, usize)]</code></h3>

Returns the `n` pairs with the largest counts, largest first; equal counts keep the map's order.
See [std-collections.map.most-common](spec/std/collections.md#r-std-collections.map.most-common).

<a id="MapIter"></a>
## `MapIter`

```hd
pub struct MapIter[K < Eq & Hash, V, 'a]:
    # private fields omitted
```

A cursor that borrows a `Map` and yields its keys and value references.
See [std-collections.map.iter-key-refs](spec/std/collections.md#r-std-collections.map.iter-key-refs).

<a id="MapIterMut"></a>
## `MapIterMut`

```hd
pub struct MapIterMut[K < Eq & Hash, V, 'a]:
    # private fields omitted
```

A cursor that borrows a `Map` mutably and yields its keys and writable value references.
See [std-collections.map.iter-mut-key-refs](spec/std/collections.md#r-std-collections.map.iter-mut-key-refs).

<a id="MapKeys"></a>
## `MapKeys`

```hd
pub struct MapKeys[K < Eq & Hash, V, 'a]:
    # private fields omitted
```

A cursor that borrows a `Map` and yields its keys.
See [std-collections.map.keys.ref-cursor](spec/std/collections.md#r-std-collections.map.keys.ref-cursor).

<a id="MapValues"></a>
## `MapValues`

```hd
pub struct MapValues[K < Eq & Hash, V, 'a]:
    # private fields omitted
```

A cursor that borrows a `Map` and yields references to its values.
See [std-collections.map.values.cursor](spec/std/collections.md#r-std-collections.map.values.cursor).

<a id="MapDrain"></a>
## `MapDrain`

```hd
pub struct MapDrain[K < Eq & Hash, V, 'a]:
    # private fields omitted
```

A borrowing cursor that moves all entries out and drops any unvisited entries.
See [std-collections.map.drain](spec/std/collections.md#r-std-collections.map.drain).

<a id="MapIntoIter"></a>
## `MapIntoIter`

```hd
pub struct MapIntoIter[K < Eq & Hash, V]:
    # private fields omitted
```

The consuming cursor of a `Map`; it moves each key and value out.
See [std-collections.map.into-iter](spec/std/collections.md#r-std-collections.map.into-iter).

Reference: [std.collections.map](spec/std/collections.md)
