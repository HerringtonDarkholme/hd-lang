# Module `std.format`

Turning values into text: `std.format.Display` for people, `std.format.Debug` for programmers.

`Display` is the text a user should read. String interpolation,
`"${value}"`, uses it, and so does `std.format.Display.to_string`. Numbers, strings, chars and
bool have it; implement it for your own types where there is one natural
text. `Debug` is the text for developers: it shows the structure, so a value
can be told from its look-alikes. Derive it with `@derive(Debug)` for most
types. `debug(value)` returns that text, `dbg(value)` prints it with the
file and line, and `std.format.DebugWriter` lets a hand-written `Debug` describe a type
with the same layout as a derived one.

Most programs need `Display` for their own error and output types, and
`@derive(Debug)` on the rest.

## Examples

```hd
struct Celsius:
    degrees: i32

impl Display for Celsius:
    fn to_string(&self) -> string:
        "${self.degrees} C"

temp := Celsius { degrees: 21 }
assert_equal("it is ${temp}", "it is 21 C")
assert_equal(temp.to_string(), "21 C")
assert_equal(debug([1, 2]), "[1, 2]")
```

## `DebugWriter`

```hd
pub struct DebugWriter:
    # private fields omitted
```

What a hand-written `std.format.Debug` writes into.

Start with a builder for the shape: `std.format.DebugWriter.debug_struct`, `std.format.DebugWriter.debug_tuple`,
`std.format.DebugWriter.debug_list` or `std.format.DebugWriter.debug_map`. Add the parts and call `finish`. Use `write`
for text that fits no builder. The builders give the same layout as derived
`Debug`, including wrapping of long values.

### Examples

```hd
use std.format.DebugWriter

struct Point:
    x: i32
    y: i32

impl Debug for Point:
    fn debug(&self, out: *mut DebugWriter) -> void:
        out.debug_struct("Point").field("x", self.x).field("y", self.y).finish()

assert_equal(debug(Point { x: 3, y: 4 }), "Point { x: 3, y: 4 }")
```

### `DebugWriter.write`

```hd
pub fn write(&mut self, text: string) -> void
```

Writes custom text, for a value that no builder fits.

#### Examples

```hd
use std.format.DebugWriter

struct Id:
    n: i32

impl Debug for Id:
    fn debug(&self, out: *mut DebugWriter) -> void:
        out.write("#${self.n}")

assert_equal(debug(Id { n: 7 }), "#7")
```

### `DebugWriter.debug_struct`

```hd
pub fn debug_struct(*mut self, name: string) -> DebugStruct
```

Starts a value with a name and named fields, such as
`Point { x: 1, y: 2 }`.

Call `field` for each, then `finish`.

#### Examples

```hd
use std.format.DebugWriter

struct Point:
    x: i32
    y: i32

impl Debug for Point:
    fn debug(&self, out: *mut DebugWriter) -> void:
        out.debug_struct("Point").field("x", self.x).field("y", self.y).finish()

assert_equal(debug(Point { x: 0, y: 5 }), "Point { x: 0, y: 5 }")
```

### `DebugWriter.debug_tuple`

```hd
pub fn debug_tuple(*mut self, name: string) -> DebugTuple
```

Starts a value with a name and positional fields, such as `Pair(1, 2)`.

An empty name writes a plain tuple. Call `field` for each, then
`finish`.

#### Examples

```hd
use std.format.DebugWriter

struct Pair:
    a: i32
    b: i32

impl Debug for Pair:
    fn debug(&self, out: *mut DebugWriter) -> void:
        out.debug_tuple("Pair").field(self.a).field(self.b).finish()

assert_equal(debug(Pair { a: 1, b: 2 }), "Pair(1, 2)")
```

### `DebugWriter.debug_list`

```hd
pub fn debug_list(*mut self) -> DebugList
```

Starts a sequence written as `[a, b, c]`.

Call `entry` for each item, then `finish`.

#### Examples

```hd
use std.format.DebugWriter

struct Numbers:
    items: List[i32]

impl Debug for Numbers:
    fn debug(&self, out: *mut DebugWriter) -> void:
        let mut list = out.debug_list()
        for item in &self.items:
            _ := list.entry(item)
        list.finish()

assert_equal(debug(Numbers { items: [1, 2, 3] }), "[1, 2, 3]")
```

### `DebugWriter.debug_map`

```hd
pub fn debug_map(*mut self) -> DebugMap
```

Starts key-value pairs written as `{k: v}`.

Call `entry` for each pair, then `finish`.

#### Examples

```hd
use std.format.DebugWriter

struct Ages:
    names: List[string]

impl Debug for Ages:
    fn debug(&self, out: *mut DebugWriter) -> void:
        let mut map = out.debug_map()
        for name in &self.names:
            _ := map.entry(name, name.len())
        map.finish()

assert_equal(debug(Ages { names: ["ada"] }), "{\"ada\": 3}")
```

- `impl Debug for DebugWriter`

## `DebugStruct`

```hd
pub struct DebugStruct:
    # private fields omitted
```

The builder `std.format.DebugWriter.debug_struct` returns: add `field`s, then `finish`.


### `DebugStruct.field`

```hd
pub fn field[T < Debug](&mut self, name: string, value: T) -> &mut DebugStruct
```

Adds a named field and returns the builder, so calls chain.


### `DebugStruct.finish`

```hd
pub fn finish(&mut self) -> void
```

Ends the value; call it once after the last field or entry.


- `impl Debug for DebugStruct` (derived)

## `DebugTuple`

```hd
pub struct DebugTuple:
    # private fields omitted
```

The builder `std.format.DebugWriter.debug_tuple` returns: add `std.format.DebugStruct.field`s, then `std.format.DebugStruct.finish`.


### `DebugTuple.field`

```hd
pub fn field[T < Debug](&mut self, value: T) -> &mut DebugTuple
```

Adds a positional field and returns the builder, so calls chain.


### `DebugTuple.named_field`

```hd
pub fn named_field[T < Debug](&mut self, name: string, value: T) -> &mut DebugTuple
```

Adds a field written `name=value` after the positional fields.


### `DebugTuple.finish`

```hd
pub fn finish(&mut self) -> void
```

Ends the value; call it once after the last field or entry.


- `impl Debug for DebugTuple` (derived)

## `DebugList`

```hd
pub struct DebugList:
    # private fields omitted
```

The builder `std.format.DebugWriter.debug_list` returns: add `entry` items, then `std.format.DebugTuple.finish`.


### `DebugList.entry`

```hd
pub fn entry[T < Debug](&mut self, value: T) -> &mut DebugList
```

Adds one item and returns the builder.


### `DebugList.finish`

```hd
pub fn finish(&mut self) -> void
```

Ends the value; call it once after the last field or entry.


- `impl Debug for DebugList` (derived)

## `DebugMap`

```hd
pub struct DebugMap:
    # private fields omitted
```

The builder `std.format.DebugWriter.debug_map` returns: add `std.format.DebugList.entry` pairs, then `std.format.DebugList.finish`.


### `DebugMap.entry`

```hd
pub fn entry[K < Debug, V < Debug](&mut self, key: K, value: V) -> &mut DebugMap
```

Adds one key and value and returns the builder.


### `DebugMap.finish`

```hd
pub fn finish(&mut self) -> void
```

Ends the value; call it once after the last field or entry.


- `impl Debug for DebugMap` (derived)

## `Display`

```hd
pub trait Display:
    fn to_string(&self) -> string
    fn write(&self, out: &mut StringBuilder) -> void
```

The text of a value for people to read.

String interpolation writes a value through it, so `"${value}"` calls it.
Implement `std.format.Display.to_string` for your type. A type whose text is built from parts
can override `write` to stream into the output instead of allocating. Do not
use `Display` for structure; that is `std.format.Debug`.

### Examples

```hd
struct Version:
    major: i32
    minor: i32

impl Display for Version:
    fn to_string(&self) -> string:
        "v${self.major}.${self.minor}"

assert_equal(Version { major: 1, minor: 4 }.to_string(), "v1.4")
assert_equal("running ${Version { major: 2, minor: 0 }}", "running v2.0")
```

### `Display.write`

```hd
fn write(&self, out: &mut StringBuilder) -> void
```

Writes the value's text to `out`.

The default pushes `to_string()`. Override it to write the parts directly and
skip building an intermediate string.


## `Debug`

```hd
pub trait Debug:
    fn debug(&self, out: *mut DebugWriter) -> void
```

The developer-facing text of a value, which shows its structure.

Derive it with `@derive(Debug)`; the derived text names the type and each
field. Implement `std.format.debug` by hand, with the builders on `std.format.DebugWriter`, when a
field should be hidden or shown differently. `assert_equal`, `unwrap` on a
`Result` and `std.format.dbg` need it.

### Examples

```hd
use std.format.DebugWriter

struct Point:
    x: i32
    y: i32

impl Debug for Point:
    fn debug(&self, out: *mut DebugWriter) -> void:
        out.debug_struct("Point").field("x", self.x).field("y", self.y).finish()

assert_equal(debug(Point { x: 1, y: 2 }), "Point { x: 1, y: 2 }")
```

Derived, it names the type and each field:

```hd
@derive(Debug)
struct Point:
    x: i32
    y: i32

assert_equal(debug(Point { x: 1, y: 2 }), "Point { x: 1, y: 2 }")
```

## `debug`

```hd
pub fn debug[T < Debug](value: T) -> string
```

Returns the text `std.format.Debug` writes for `value`.

The text is stable, shows each field, and wraps long values across indented
lines. Use it in test messages and logs, not in user-facing output.

### Examples

```hd
assert_equal(debug("hi"), "\"hi\"")
assert_equal(debug([1, 2]), "[1, 2]")
assert_equal(debug((1, "a")), "(1, \"a\")")
let missing: i32? = .None
assert_equal(debug(missing), "Option.None")
```

## `dbg`

```hd
pub fn dbg[Args < Tuple](values...: Args) -> void
```

Prints each value's debug text with the file, line and source expression,
for troubleshooting.

It prints nothing in a dependency, so a library can leave a call in without
noise. Remove calls before shipping code.

### Examples

```hd
x := 3
dbg(x)
dbg(x + 1, "label")
```
