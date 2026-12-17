# Module `std.format`

Formatting: `Display`, `Debug`, `debug`, `dbg` and `DebugWriter`.

<a id="Display"></a>
## `Display`

```hd
pub trait Display:
    fn to_string(&self) -> string
    fn write(&self, out: &mut StringBuilder) -> void
```

The canonical text trait: string interpolation writes a value through it.
See [expr.interp.display](spec/lang/05-expressions.md#r-expr.interp.display).

<h3 id="Display.write"><code>fn write(&amp;self, out: &amp;mut StringBuilder) -&gt; void</code></h3>

Writes the value's text to `out`; the default pushes `to_string()`.
See [trait.display.write](spec/lang/09-traits.md#r-trait.display.write).

<a id="Debug"></a>
## `Debug`

```hd
pub trait Debug:
    fn debug(&self, out: *mut DebugWriter) -> void
```

The debug-text trait: `debug(value)` and `dbg` write a value through it, field by field.
See [trait.debug.module](spec/lang/09-traits.md#r-trait.debug.module).

<a id="DebugWriter"></a>
## `DebugWriter`

```hd
pub struct DebugWriter:
    # private fields omitted
```

What a `Debug` implementation writes to: one of the builders, or custom text.
See [std-format.debug.writer-ref](spec/std/format.md#r-std-format.debug.writer-ref).

`impl DebugWriter`

<h3 id="DebugWriter.write"><code>pub fn write(&amp;mut self, text: string) -&gt; void</code></h3>

Writes custom text, for a value that no builder fits.
See [std-format.debug.builder.write](spec/std/format.md#r-std-format.debug.builder.write).

<h3 id="DebugWriter.debug_struct"><code>pub fn debug_struct(*mut self, name: string) -&gt; DebugStruct</code></h3>

Starts a named value with named fields.
See [std-format.debug.builder.struct](spec/std/format.md#r-std-format.debug.builder.struct).

<h3 id="DebugWriter.debug_tuple"><code>pub fn debug_tuple(*mut self, name: string) -&gt; DebugTuple</code></h3>

Starts a named value with positional fields.
See [std-format.debug.builder.tuple](spec/std/format.md#r-std-format.debug.builder.tuple).

<h3 id="DebugWriter.debug_list"><code>pub fn debug_list(*mut self) -&gt; DebugList</code></h3>

Starts a sequence.
See [std-format.debug.builder.list](spec/std/format.md#r-std-format.debug.builder.list).

<h3 id="DebugWriter.debug_map"><code>pub fn debug_map(*mut self) -&gt; DebugMap</code></h3>

Starts key-value pairs.
See [std-format.debug.builder.map](spec/std/format.md#r-std-format.debug.builder.map).

<a id="DebugStruct"></a>
## `DebugStruct`

```hd
pub struct DebugStruct:
    # private fields omitted
```

The builder `debug_struct` returns: `field` per field, then `finish`.
See [std-format.debug.builder.types-value](spec/std/format.md#r-std-format.debug.builder.types-value).

`impl DebugStruct`

<h3 id="DebugStruct.field"><code>pub fn field[T &lt; Debug](&amp;mut self, name: string, value: T) -&gt; &amp;mut DebugStruct</code></h3>

Adds one named field.
See [std-format.debug.builder.struct](spec/std/format.md#r-std-format.debug.builder.struct).

<h3 id="DebugStruct.finish"><code>pub fn finish(&amp;mut self) -&gt; void</code></h3>

Ends the value the builder writes.
See [std-format.debug.builder.methods-local](spec/std/format.md#r-std-format.debug.builder.methods-local).

<a id="DebugTuple"></a>
## `DebugTuple`

```hd
pub struct DebugTuple:
    # private fields omitted
```

The builder `debug_tuple` returns: `field` per field, then `finish`.
See [std-format.debug.builder.types-value](spec/std/format.md#r-std-format.debug.builder.types-value).

`impl DebugTuple`

<h3 id="DebugTuple.field"><code>pub fn field[T &lt; Debug](&amp;mut self, value: T) -&gt; &amp;mut DebugTuple</code></h3>

Adds one positional field.
See [std-format.debug.builder.tuple](spec/std/format.md#r-std-format.debug.builder.tuple).

<h3 id="DebugTuple.named_field"><code>pub fn named_field[T &lt; Debug](&amp;mut self, name: string, value: T) -&gt; &amp;mut DebugTuple</code></h3>

Adds a named argument `name=value` after the positional fields.
See [std-format.debug.builder.named-field](spec/std/format.md#r-std-format.debug.builder.named-field).

<h3 id="DebugTuple.finish"><code>pub fn finish(&amp;mut self) -&gt; void</code></h3>

Ends the value the builder writes.
See [std-format.debug.builder.methods-local](spec/std/format.md#r-std-format.debug.builder.methods-local).

<a id="DebugList"></a>
## `DebugList`

```hd
pub struct DebugList:
    # private fields omitted
```

The builder `debug_list` returns: `entry` per item, then `finish`.
See [std-format.debug.builder.types-value](spec/std/format.md#r-std-format.debug.builder.types-value).

`impl DebugList`

<h3 id="DebugList.entry"><code>pub fn entry[T &lt; Debug](&amp;mut self, value: T) -&gt; &amp;mut DebugList</code></h3>

Adds one item.
See [std-format.debug.builder.list](spec/std/format.md#r-std-format.debug.builder.list).

<h3 id="DebugList.finish"><code>pub fn finish(&amp;mut self) -&gt; void</code></h3>

Ends the value the builder writes.
See [std-format.debug.builder.methods-local](spec/std/format.md#r-std-format.debug.builder.methods-local).

<a id="DebugMap"></a>
## `DebugMap`

```hd
pub struct DebugMap:
    # private fields omitted
```

The builder `debug_map` returns: `entry` per pair, then `finish`.
See [std-format.debug.builder.types-value](spec/std/format.md#r-std-format.debug.builder.types-value).

`impl DebugMap`

<h3 id="DebugMap.entry"><code>pub fn entry[K &lt; Debug, V &lt; Debug](&amp;mut self, key: K, value: V) -&gt; &amp;mut DebugMap</code></h3>

Adds one key-value pair.
See [std-format.debug.builder.map](spec/std/format.md#r-std-format.debug.builder.map).

<h3 id="DebugMap.finish"><code>pub fn finish(&amp;mut self) -&gt; void</code></h3>

Ends the value the builder writes.
See [std-format.debug.builder.methods-local](spec/std/format.md#r-std-format.debug.builder.methods-local).

<a id="debug"></a>
## `debug`

```hd
pub fn debug[T < Debug](value: T) -> string
```

Returns the text that `Debug` writes for `value`: stable, field by field, multi-line, and consistently indented.
See [std-format.debug.render](spec/std/format.md#r-std-format.debug.render).

<a id="dbg"></a>
## `dbg`

```hd
pub fn dbg[Args < Tuple](values...: Args) -> void
```

Prints each value's debug text with its call site, for troubleshooting.
See [module.dbg.declaration](spec/lang/10-modules.md#r-module.dbg.declaration).

Reference: [std.format](spec/std/format.md)
