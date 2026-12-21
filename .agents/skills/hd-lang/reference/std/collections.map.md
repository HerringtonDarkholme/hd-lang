# Module `std.collections.map`

Look up values by key, count occurrences and group items.

## Choosing a collection

A `Map[K, V]` stores one value per key. Use it for lookups by name or ID.
Keys must be comparable and hashable, as strings, numbers and `char` are.

A loop and `keys()` visit entries in the order you first added them.
Use a `Set` if you only need membership tests or a `List` for positions.

## Working with entries

Start with `{}` and a map type.

| Goal | Use |
|---|---|
| Set an entry | `m[key] = value` or [`Map.insert`] |
| Check whether a key exists | [`Map.contains_key`] |
| Read a value that may be missing | [`Map.get`] for an `Option` |
| Build a value in place | [`Map.get_or_insert`] |
| Rank counts | [`Map.most_common`] |

Reading with `m[&key]` panics if the key is missing.

## Examples

```hd
let mut ages: Map[string, i32] = {}
ages["ada"] = 36
ages["bob"] = 41
assert_equal(ages.len(), 2)
assert(ages.contains_key(&"ada"))
assert_equal(ages.get(&"bob").map(fn(age): *age), .Some(41))
assert_equal(ages.get(&"zed").map(fn(age): *age), .None)

*ages.get_or_insert("cy", 0) += 1
assert_equal(ages[&"cy"], 1)

let mut total = 0
for (name, age) in &ages:
    total += *age
assert_equal(total, 78)
```

<a id="Map"></a>
## `Map`

```hd
pub struct Map[K < Eq & Hash, V]:
    # private fields omitted
```

A table from keys to values, with at most one value per key.

The map owns its keys and values. Assigning or passing it moves it, and
`clone()` copies it. Iteration follows the order the keys were first
inserted.

### Panics

Write `m[key] = value` to add or replace, and `m[&key]` to read; reading a
missing key panics, so use [`Map.get`] when the key may be absent.

### Examples

```hd
let mut stock: Map[string, i32] = {}
stock["apples"] = 3
stock["pears"] = 5
stock["apples"] = 4
assert_equal(stock.len(), 2)
assert_equal(stock[&"apples"], 4)
```

`impl[K < Eq & Hash, V] Map[K, V]`

<h3 id="Map.new"><code>pub fn new() -&gt; Map[K, V]</code></h3>

Returns an empty map.

The literal `{}` does the same when the type is declared.

#### Examples

```hd
let mut m: Map[string, i32] = Map::new()
assert(m.is_empty())
m["a"] = 1
assert_equal(m.len(), 1)
```

<h3 id="Map.with_capacity"><code>pub fn with_capacity(capacity: usize) -&gt; Map[K, V]</code></h3>

Returns an empty map with room for `capacity` entries, so adding that many does not regrow it.

<h3 id="Map.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns how many entries the map holds.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
assert_equal(m.len(), 1)
```

<h3 id="Map.is_empty"><code>pub fn is_empty(&amp;self) -&gt; bool</code></h3>

Tells whether the map has no entries.

#### Examples

```hd
let m: Map[string, i32] = {}
assert(m.is_empty())
```

<h3 id="Map.clear"><code>pub fn clear(&amp;mut self) -&gt; void</code></h3>

Removes every entry.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
m.clear()
assert(m.is_empty())
```

<h3 id="Map.capacity"><code>pub fn capacity(&amp;self) -&gt; usize</code></h3>

Returns how many entries the map can hold before it must grow.

`impl[K < Eq & Hash, V] Map[K, V]`

<h3 id="Map.get_ref"><code>pub fn get_ref['a](&amp;'a self, key: &amp;K) -&gt; (&amp;'a V)?</code></h3>

Returns a reference to the value for `key`, or `.None` when the key is
absent.

Takes O(1) time on average.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
assert_equal(m.get_ref(&"a").map(fn(value): *value), .Some(1))
assert(m.get_ref(&"b").is_none())
```

<h3 id="Map.get_mut"><code>pub fn get_mut['a](&amp;'a mut self, key: &amp;K) -&gt; (&amp;'a mut V)?</code></h3>

Returns a mutable reference to the value for `key`, or `.None` when the
key is absent.

Takes O(1) time on average.

Use it to change a value in place without replacing the entry.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
match m.get_mut(&"a"):
    .Some(value) => *value += 10
    .None => pass
assert_equal(m[&"a"], 11)
```

<h3 id="Map.get_or_insert"><code>pub fn get_or_insert['a](&amp;'a mut self, key: K, default: V) -&gt; &amp;'a mut V</code></h3>

Returns a mutable reference to the value for `key`, first adding
`default` when the key is missing.

Use it to count or accumulate per key with no separate check.

#### Examples

```hd
let mut counts: Map[string, i32] = {}
for word in ["a", "b", "a"]:
    *counts.get_or_insert(word, 0) += 1
assert_equal(counts[&"a"], 2)
assert_equal(counts[&"b"], 1)
```

<h3 id="Map.iter"><code>pub fn iter['a](&amp;'a self) -&gt; MapIter[K, V, 'a]</code></h3>

Iterates over `(key, value)` references in insertion order.

`for (key, value) in &m` does the same.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
m["b"] = 2
let mut sum = 0
for (key, value) in m.iter():
    sum += *value
assert_equal(sum, 3)
```

<h3 id="Map.iter_mut"><code>pub fn iter_mut['a](&amp;'a mut self) -&gt; MapIterMut[K, V, 'a]</code></h3>

Iterates over each key with a mutable reference to its value, so a loop
can change values in place.

`for (key, value) in &mut m` does the same.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
for (key, value) in &mut m:
    *value *= 10
assert_equal(m[&"a"], 10)
```

<h3 id="Map.values"><code>pub fn values['a](&amp;'a self) -&gt; MapValues[K, V, 'a]</code></h3>

Iterates over references to the values, in insertion order.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
m["b"] = 2
let total: i32 = m.values().map(fn(value): *value).sum()
assert_equal(total, 3)
```

<h3 id="Map.reserve"><code>pub fn reserve(&amp;mut self, additional: usize) -&gt; void</code></h3>

Makes room for `additional` more entries, so adding that many does not regrow the map.

Call it before a bulk insert of known size to avoid rehashing along the
way.

<h3 id="Map.retain"><code>pub fn retain[F &lt; FnMut(&amp;K, &amp;mut V) -&gt; bool](&amp;mut self, mut keep: F) -&gt; void</code></h3>

Keeps the entries for which `keep` is true and removes the rest.

Takes O(n) time. Entries are
visited in insertion order.

`keep` gets the key and a mutable reference to the value, so it can
change values while it filters.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
m["b"] = 2
m["c"] = 3
m.retain(fn(key, value): *value != 2)
assert_equal(m.len(), 2)
assert(!m.contains_key(&"b"))
```

<h3 id="Map.extend"><code>pub fn extend[I &lt; Iterable[(K, V)]](&amp;mut self, other: I) -&gt; void</code></h3>

Adds every `(key, value)` pair of `other`; a later pair replaces an
earlier one with the same key.

Takes O(m) time on average for `m` incoming pairs. A pair whose key
already exists replaces the stored value.

`other` can be another map, which is moved in, or a list of pairs.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
m.extend([("b", 2), ("a", 9)])
assert_equal(m[&"a"], 9)
assert_equal(m.len(), 2)
```

<h3 id="Map.drain"><code>pub fn drain['a](&amp;'a mut self) -&gt; MapDrain[K, V, 'a]</code></h3>

Removes every entry and iterates over the `(key, value)` pairs removed.

Use it to move the contents out and leave the map empty.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
pairs := m.drain().collect::[List[(string, i32)]]()
assert_equal(&pairs, &[("a", 1)])
assert(m.is_empty())
```

<h3 id="Map.keys"><code>pub fn keys['a](&amp;'a self) -&gt; MapKeys[K, V, 'a]</code></h3>

Iterates over references to the keys, in insertion order.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["x"] = 1
m["y"] = 2
names := m.keys().map(fn(key): *key).collect::[List[string]]()
assert_equal(&names, &["x", "y"])
```

<h3 id="Map.insert"><code>pub fn insert(&amp;mut self, key: K, value: V) -&gt; V?</code></h3>

Stores `value` under `key` and returns the value it replaced, or `.None`
for a new key.

Takes O(1) time on average. When the key already exists, the old value
is replaced and returned, and the key keeps its original place in the
iteration order.

The returned value must be used, so write `_ := m.insert(k, v)` when you
do not need it. `m[key] = value` is the same without the result.

#### Examples

```hd
let mut m: Map[string, i32] = {}
assert_equal(m.insert("a", 1), .None)
assert_equal(m.insert("a", 2), .Some(1))
assert_equal(m[&"a"], 2)
```

<h3 id="Map.contains_key"><code>pub fn contains_key(&amp;self, key: &amp;K) -&gt; bool</code></h3>

Tells whether the map has an entry for `key`.

Takes O(1) time on average.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
assert(m.contains_key(&"a"))
assert(!m.contains_key(&"b"))
```

<h3 id="Map.remove"><code>pub fn remove(&amp;mut self, key: &amp;K) -&gt; V?</code></h3>

Removes the entry for `key` and returns its value, or `.None` when the
key is absent.

Takes O(1) time on average. The other entries keep their relative order.

The returned value must be used, so write `_ := m.remove(&k)` to ignore
it.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
assert_equal(m.remove(&"a"), .Some(1))
assert_equal(m.remove(&"a"), .None)
```

<h3 id="Map.shrink_to_fit"><code>pub fn shrink_to_fit(&amp;mut self) -&gt; void</code></h3>

Gives back unused room, so capacity is close to the number of entries.

Takes O(n) time, because it rehashes every entry.

`impl[K < Eq & Hash, V] Map[K, V]`

<h3 id="Map.get"><code>pub fn get['a](&amp;'a self, key: &amp;K) -&gt; (&amp;'a V)?</code></h3>

Returns a reference to the value for `key`, or `.None` when the key is
absent.

Takes O(1) time on average, and the key is hashed once.

Copy the value out with `.map(fn(value): *value)`.

#### Panics

Use it instead of `m[&key]` when the key may be missing, since indexing
panics.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["a"] = 1
assert_equal(m.get(&"a").map(fn(value): *value), .Some(1))
assert_equal(m.get(&"z").map(fn(value): *value), .None)
```

`impl[K < Clone & Eq & Hash, V < Clone] Map[K, V]`

<h3 id="Map.entries"><code>pub fn entries(&amp;self) -&gt; List[(K, V)]</code></h3>

Returns a list of copies of the `(key, value)` pairs, in insertion
order.

Takes O(n) time and clones every key and value. To only read, iterate
with [`Map.iter`].

Use it to sort or index the contents. To only loop, borrow the map with
`for (key, value) in &m`.

#### Examples

```hd
let mut m: Map[string, i32] = {}
m["b"] = 2
m["a"] = 1
let mut pairs = m.entries()
pairs.sort()
assert_equal(&pairs, &[("a", 1), ("b", 2)])
```

`impl[K < Clone & Eq & Hash] Map[K, usize]`

<h3 id="Map.most_common"><code>pub fn most_common(&amp;self, n: usize) -&gt; List[(K, usize)]</code></h3>

Returns the `n` entries with the largest counts, largest first.

Takes O(n log n) time. Ties keep the map's insertion order.

It is for a map of counts, such as the result of `counts`. Entries with
equal counts keep the map's order.

#### Examples

```hd
use std.collections.counts

tally := counts(["a", "b", "a", "c", "a", "b"])
assert_equal(&tally.most_common(2), &[("a", 3), ("b", 2)])
```

<a id="MapIter"></a>
## `MapIter`

```hd
pub struct MapIter[K < Eq & Hash, V, 'a]:
    # private fields omitted
```

A cursor that borrows a [`Map`] and yields its keys and value references.

<a id="MapIterMut"></a>
## `MapIterMut`

```hd
pub struct MapIterMut[K < Eq & Hash, V, 'a]:
    # private fields omitted
```

A cursor that borrows a [`Map`] mutably and yields its keys and writable value references.

<a id="MapKeys"></a>
## `MapKeys`

```hd
pub struct MapKeys[K < Eq & Hash, V, 'a]:
    # private fields omitted
```

A cursor that borrows a [`Map`] and yields its keys.

<a id="MapValues"></a>
## `MapValues`

```hd
pub struct MapValues[K < Eq & Hash, V, 'a]:
    # private fields omitted
```

A cursor that borrows a [`Map`] and yields references to its values.

<a id="MapDrain"></a>
## `MapDrain`

```hd
pub struct MapDrain[K < Eq & Hash, V, 'a]:
    # private fields omitted
```

A borrowing cursor that moves all entries out and drops any unvisited entries.

<a id="MapIntoIter"></a>
## `MapIntoIter`

```hd
pub struct MapIntoIter[K < Eq & Hash, V]:
    # private fields omitted
```

The consuming cursor of a [`Map`]; it moves each key and value out.

Reference: [std.collections.map](https://herringtondarkholme.github.io/hd-lang/std/collections.html)
