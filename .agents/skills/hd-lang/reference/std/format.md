# Module `std.format`

Turning values into text: [`Display`] for people, [`Debug`] for programmers.

`Display` is the text a user should read. String interpolation,
`"${value}"`, uses it, and so does [`Display.to_string`]. Numbers, strings, chars and
bool have it; implement it for your own types where there is one natural
text. `Debug` is the text for developers: it shows the structure, so a value
can be told from its look-alikes. Derive it with `@derive(Debug)` for most
types. `debug(value)` returns that text, `dbg(value)` prints it with the
file and line, and [`DebugWriter`] lets a hand-written `Debug` describe a type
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

<a id="DebugWriter"></a>
## `DebugWriter`

```hd
pub struct DebugWriter:
    # private fields omitted
```

What a hand-written [`Debug`] writes into.

Start with a builder for the shape: [`DebugWriter.debug_struct`], [`DebugWriter.debug_tuple`],
[`DebugWriter.debug_list`] or [`DebugWriter.debug_map`]. Add the parts and call `finish`. Use `write`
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

`impl DebugWriter`

<h3 id="DebugWriter.write"><code>pub fn write(&amp;mut self, text: string) -&gt; void</code></h3>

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

<h3 id="DebugWriter.debug_struct"><code>pub fn debug_struct(*mut self, name: string) -&gt; DebugStruct</code></h3>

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

<h3 id="DebugWriter.debug_tuple"><code>pub fn debug_tuple(*mut self, name: string) -&gt; DebugTuple</code></h3>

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

<h3 id="DebugWriter.debug_list"><code>pub fn debug_list(*mut self) -&gt; DebugList</code></h3>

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

<h3 id="DebugWriter.debug_map"><code>pub fn debug_map(*mut self) -&gt; DebugMap</code></h3>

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

<a id="DebugStruct"></a>
## `DebugStruct`

```hd
pub struct DebugStruct:
    # private fields omitted
```

The builder [`DebugWriter.debug_struct`] returns: add `field`s, then `finish`.


`impl DebugStruct`

<h3 id="DebugStruct.field"><code>pub fn field[T &lt; Debug](&amp;mut self, name: string, value: T) -&gt; &amp;mut DebugStruct</code></h3>

Adds a named field and returns the builder, so calls chain.


<h3 id="DebugStruct.finish"><code>pub fn finish(&amp;mut self) -&gt; void</code></h3>

Ends the value; call it once after the last field or entry.


<a id="DebugTuple"></a>
## `DebugTuple`

```hd
pub struct DebugTuple:
    # private fields omitted
```

The builder [`DebugWriter.debug_tuple`] returns: add [`DebugStruct.field`]s, then [`DebugStruct.finish`].


`impl DebugTuple`

<h3 id="DebugTuple.field"><code>pub fn field[T &lt; Debug](&amp;mut self, value: T) -&gt; &amp;mut DebugTuple</code></h3>

Adds a positional field and returns the builder, so calls chain.


<h3 id="DebugTuple.named_field"><code>pub fn named_field[T &lt; Debug](&amp;mut self, name: string, value: T) -&gt; &amp;mut DebugTuple</code></h3>

Adds a field written `name=value` after the positional fields.


<h3 id="DebugTuple.finish"><code>pub fn finish(&amp;mut self) -&gt; void</code></h3>

Ends the value; call it once after the last field or entry.


<a id="DebugList"></a>
## `DebugList`

```hd
pub struct DebugList:
    # private fields omitted
```

The builder [`DebugWriter.debug_list`] returns: add `entry` items, then [`DebugTuple.finish`].


`impl DebugList`

<h3 id="DebugList.entry"><code>pub fn entry[T &lt; Debug](&amp;mut self, value: T) -&gt; &amp;mut DebugList</code></h3>

Adds one item and returns the builder.


<h3 id="DebugList.finish"><code>pub fn finish(&amp;mut self) -&gt; void</code></h3>

Ends the value; call it once after the last field or entry.


<a id="DebugMap"></a>
## `DebugMap`

```hd
pub struct DebugMap:
    # private fields omitted
```

The builder [`DebugWriter.debug_map`] returns: add [`DebugList.entry`] pairs, then [`DebugList.finish`].


`impl DebugMap`

<h3 id="DebugMap.entry"><code>pub fn entry[K &lt; Debug, V &lt; Debug](&amp;mut self, key: K, value: V) -&gt; &amp;mut DebugMap</code></h3>

Adds one key and value and returns the builder.


<h3 id="DebugMap.finish"><code>pub fn finish(&amp;mut self) -&gt; void</code></h3>

Ends the value; call it once after the last field or entry.


<a id="Display"></a>
## `Display`

```hd
pub trait Display:
    fn to_string(&self) -> string
    fn write(&self, out: &mut StringBuilder) -> void
```

The text of a value for people to read.

String interpolation writes a value through it, so `"${value}"` calls it.
Implement [`Display.to_string`] for your type. A type whose text is built from parts
can override `write` to stream into the output instead of allocating. Do not
use `Display` for structure; that is [`Debug`].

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

<h3 id="Display.to_string"><code>fn to_string(&amp;self) -&gt; string</code></h3>

<h3 id="Display.write"><code>fn write(&amp;self, out: &amp;mut StringBuilder) -&gt; void</code></h3>

Writes the value's text to `out`.

The default pushes `to_string()`. Override it to write the parts directly and
skip building an intermediate string.


<a id="Debug"></a>
## `Debug`

```hd
pub trait Debug:
    fn debug(&self, out: *mut DebugWriter) -> void
```

The developer-facing text of a value, which shows its structure.

Derive it with `@derive(Debug)`; the derived text names the type and each
field. Implement [`debug`] by hand, with the builders on [`DebugWriter`], when a
field should be hidden or shown differently. `assert_equal`, `unwrap` on a
`Result` and [`dbg`] need it.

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

<h3 id="Debug.debug"><code>fn debug(&amp;self, out: *mut DebugWriter) -&gt; void</code></h3>

<a id="debug"></a>
## `debug`

```hd
pub fn debug[T < Debug](value: T) -> string
```

Returns the text [`Debug`] writes for `value`.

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

<a id="dbg"></a>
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

Reference: [std.format](https://herringtondarkholme.github.io/hd-lang/std/format.html)
