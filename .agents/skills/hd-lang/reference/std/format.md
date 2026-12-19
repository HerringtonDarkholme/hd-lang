# Module `std.format`

Formatting: `Display`, `Debug`, `debug`, `dbg` and `DebugWriter`.

<a id="DebugWriter"></a>
## `DebugWriter`

```hd
pub struct DebugWriter:
    # private fields omitted
```

What a `Debug` implementation writes to: one of the builders, or custom text.

`impl DebugWriter`

<h3 id="DebugWriter.write"><code>pub fn write(&amp;mut self, text: string) -&gt; void</code></h3>

Writes custom text, for a value that no builder fits.

<h3 id="DebugWriter.debug_struct"><code>pub fn debug_struct(*mut self, name: string) -&gt; DebugStruct</code></h3>

Starts a named value with named fields.

<h3 id="DebugWriter.debug_tuple"><code>pub fn debug_tuple(*mut self, name: string) -&gt; DebugTuple</code></h3>

Starts a named value with positional fields.

<h3 id="DebugWriter.debug_list"><code>pub fn debug_list(*mut self) -&gt; DebugList</code></h3>

Starts a sequence.

<h3 id="DebugWriter.debug_map"><code>pub fn debug_map(*mut self) -&gt; DebugMap</code></h3>

Starts key-value pairs.

<a id="DebugStruct"></a>
## `DebugStruct`

```hd
pub struct DebugStruct:
    # private fields omitted
```

The builder `debug_struct` returns: `field` per field, then `finish`.

`impl DebugStruct`

<h3 id="DebugStruct.field"><code>pub fn field[T &lt; Debug](&amp;mut self, name: string, value: T) -&gt; &amp;mut DebugStruct</code></h3>

Adds one named field.

<h3 id="DebugStruct.finish"><code>pub fn finish(&amp;mut self) -&gt; void</code></h3>

Ends the value the builder writes.

<a id="DebugTuple"></a>
## `DebugTuple`

```hd
pub struct DebugTuple:
    # private fields omitted
```

The builder `debug_tuple` returns: `field` per field, then `finish`.

`impl DebugTuple`

<h3 id="DebugTuple.field"><code>pub fn field[T &lt; Debug](&amp;mut self, value: T) -&gt; &amp;mut DebugTuple</code></h3>

Adds one positional field.

<h3 id="DebugTuple.named_field"><code>pub fn named_field[T &lt; Debug](&amp;mut self, name: string, value: T) -&gt; &amp;mut DebugTuple</code></h3>

Adds a named argument `name=value` after the positional fields.

<h3 id="DebugTuple.finish"><code>pub fn finish(&amp;mut self) -&gt; void</code></h3>

Ends the value the builder writes.

<a id="DebugList"></a>
## `DebugList`

```hd
pub struct DebugList:
    # private fields omitted
```

The builder `debug_list` returns: `entry` per item, then `finish`.

`impl DebugList`

<h3 id="DebugList.entry"><code>pub fn entry[T &lt; Debug](&amp;mut self, value: T) -&gt; &amp;mut DebugList</code></h3>

Adds one item.

<h3 id="DebugList.finish"><code>pub fn finish(&amp;mut self) -&gt; void</code></h3>

Ends the value the builder writes.

<a id="DebugMap"></a>
## `DebugMap`

```hd
pub struct DebugMap:
    # private fields omitted
```

The builder `debug_map` returns: `entry` per pair, then `finish`.

`impl DebugMap`

<h3 id="DebugMap.entry"><code>pub fn entry[K &lt; Debug, V &lt; Debug](&amp;mut self, key: K, value: V) -&gt; &amp;mut DebugMap</code></h3>

Adds one key-value pair.

<h3 id="DebugMap.finish"><code>pub fn finish(&amp;mut self) -&gt; void</code></h3>

Ends the value the builder writes.

<a id="Display"></a>
## `Display`

```hd
pub trait Display:
    fn to_string(&self) -> string
    fn write(&self, out: &mut StringBuilder) -> void
```

The canonical text trait: string interpolation writes a value through it.

<h3 id="Display.write"><code>fn write(&amp;self, out: &amp;mut StringBuilder) -&gt; void</code></h3>

Writes the value's text to `out`; the default pushes `to_string()`.

<a id="Debug"></a>
## `Debug`

```hd
pub trait Debug:
    fn debug(&self, out: *mut DebugWriter) -> void
```

The debug-text trait: `debug(value)` and `dbg` write a value through it, field by field.

<a id="debug"></a>
## `debug`

```hd
pub fn debug[T < Debug](value: T) -> string
```

Returns the text that `Debug` writes for `value`: stable, field by field, multi-line, and consistently indented.

<a id="dbg"></a>
## `dbg`

```hd
pub fn dbg[Args < Tuple](values...: Args) -> void
```

Prints each value's debug text with its call site, for troubleshooting.

Reference: [std.format](https://herringtondarkholme.github.io/hd-lang/std/format.html)
