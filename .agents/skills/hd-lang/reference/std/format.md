# Module `std.format`

Formatting: `Display`, `Debug`, `debug`, `dbg` and `DebugWriter`.

- [`Display`](#Display): The canonical text trait: string interpolation writes a value through it.
- [`Debug`](#Debug): The debug-text trait: `debug(value)` and `dbg` write a value through it, field by field.
- [`DebugWriter`](#DebugWriter): What a `Debug` implementation writes to: one of the builders, or custom text.
- [`DebugStruct`](#DebugStruct): The builder `debug_struct` returns: `field` per field, then `finish`.
- [`DebugTuple`](#DebugTuple): The builder `debug_tuple` returns: `field` per field, then `finish`.
- [`DebugList`](#DebugList): The builder `debug_list` returns: `entry` per item, then `finish`.
- [`DebugMap`](#DebugMap): The builder `debug_map` returns: `entry` per pair, then `finish`.
- [`debug`](#debug): Returns the text that `Debug` writes for `value`: stable, field by field, multi-line, and consistently indented.
- [`dbg`](#dbg): Prints each value's debug text with its call site, for troubleshooting.

<a id="Display"></a>
## `Display`

```hd
pub trait Display < ?Copy:
    fn to_string(&self) -> string
    fn write(&self, out: &mut StringBuilder) -> void
```

The canonical text trait: string interpolation writes a value through it.
See [expr.interp.display](spec/lang/05-expressions.md#r-expr.interp.display).

<a id="Display.write"></a>
### `Display.write`

```hd
fn write(&self, out: &mut StringBuilder) -> void
```

Writes the value's text to `out`; the default pushes `to_string()`.
See [trait.display.write](spec/lang/09-traits.md#r-trait.display.write).

<a id="Debug"></a>
## `Debug`

```hd
pub trait Debug < ?Copy:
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

<a id="DebugWriter.write"></a>
### `DebugWriter.write`

```hd
pub fn write(&mut self, text: string) -> void
```

Writes custom text, for a value that no builder fits.
See [std-format.debug.builder.write](spec/std/format.md#r-std-format.debug.builder.write).

<a id="DebugWriter.debug_struct"></a>
### `DebugWriter.debug_struct`

```hd
pub fn debug_struct(*mut self, name: string) -> DebugStruct
```

Starts a named value with named fields.
See [std-format.debug.builder.struct](spec/std/format.md#r-std-format.debug.builder.struct).

<a id="DebugWriter.debug_tuple"></a>
### `DebugWriter.debug_tuple`

```hd
pub fn debug_tuple(*mut self, name: string) -> DebugTuple
```

Starts a named value with positional fields.
See [std-format.debug.builder.tuple](spec/std/format.md#r-std-format.debug.builder.tuple).

<a id="DebugWriter.debug_list"></a>
### `DebugWriter.debug_list`

```hd
pub fn debug_list(*mut self) -> DebugList
```

Starts a sequence.
See [std-format.debug.builder.list](spec/std/format.md#r-std-format.debug.builder.list).

<a id="DebugWriter.debug_map"></a>
### `DebugWriter.debug_map`

```hd
pub fn debug_map(*mut self) -> DebugMap
```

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

<a id="DebugStruct.field"></a>
### `DebugStruct.field`

```hd
pub fn field[T < ?Copy & Debug](&mut self, name: string, value: T) -> &mut DebugStruct
```

Adds one named field.
See [std-format.debug.builder.struct](spec/std/format.md#r-std-format.debug.builder.struct).

<a id="DebugStruct.finish"></a>
### `DebugStruct.finish`

```hd
pub fn finish(&mut self) -> void
```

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

<a id="DebugTuple.field"></a>
### `DebugTuple.field`

```hd
pub fn field[T < ?Copy & Debug](&mut self, value: T) -> &mut DebugTuple
```

Adds one positional field.
See [std-format.debug.builder.tuple](spec/std/format.md#r-std-format.debug.builder.tuple).

<a id="DebugTuple.named_field"></a>
### `DebugTuple.named_field`

```hd
pub fn named_field[T < ?Copy & Debug](&mut self, name: string, value: T) -> &mut DebugTuple
```

Adds a named argument `name=value` after the positional fields.
See [std-format.debug.builder.named-field](spec/std/format.md#r-std-format.debug.builder.named-field).

<a id="DebugTuple.finish"></a>
### `DebugTuple.finish`

```hd
pub fn finish(&mut self) -> void
```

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

<a id="DebugList.entry"></a>
### `DebugList.entry`

```hd
pub fn entry[T < ?Copy & Debug](&mut self, value: T) -> &mut DebugList
```

Adds one item.
See [std-format.debug.builder.list](spec/std/format.md#r-std-format.debug.builder.list).

<a id="DebugList.finish"></a>
### `DebugList.finish`

```hd
pub fn finish(&mut self) -> void
```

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

<a id="DebugMap.entry"></a>
### `DebugMap.entry`

```hd
pub fn entry[K < ?Copy & Debug, V < ?Copy & Debug](
    &mut self,
    key: K,
    value: V,
) -> &mut DebugMap
```

Adds one key-value pair.
See [std-format.debug.builder.map](spec/std/format.md#r-std-format.debug.builder.map).

<a id="DebugMap.finish"></a>
### `DebugMap.finish`

```hd
pub fn finish(&mut self) -> void
```

Ends the value the builder writes.
See [std-format.debug.builder.methods-local](spec/std/format.md#r-std-format.debug.builder.methods-local).

<a id="debug"></a>
## `debug`

```hd
pub fn debug[T < ?Copy & Debug](value: T) -> string
```

Returns the text that `Debug` writes for `value`: stable, field by field, multi-line, and consistently indented.
See [std-format.debug.render](spec/std/format.md#r-std-format.debug.render).

<a id="dbg"></a>
## `dbg`

```hd
pub fn dbg[Args < ?Copy & Tuple](values...: Args) -> void
```

Prints each value's debug text with its call site, for troubleshooting.
See [module.dbg.declaration](spec/lang/10-modules.md#r-module.dbg.declaration).

Reference: [std.format](spec/std/format.md)
