# Module `std.encoding.serde`

Serialization that does not depend on a format: the traits, the field
attributes and the enum styles.

A type opts in once, with `@derive(Serialize, Deserialize)`, and then every
format can write and read it: JSON today, and any format that implements
[`Serializer`] and [`Deserializer`]. Most programs only derive the traits and
use `std.encoding.json`. Change how a type looks on the wire with field
attributes: `@rename("totalCents")`, `@rename_all(.CamelCase)`, `@skip()`,
`@skip_none()`, `@flatten()` and `@rest()`. Choose how an enum is written
with `@tag("type")` or `@untagged()`. Numbers, strings, `bool`, lists, maps,
sets, tuples and options already implement both traits.

Most types only need `@derive(Serialize, Deserialize)`. Add [`rename`],
[`skip`] or [`flatten`] on fields, and [`tag`] on enums, to match an existing
format.

## Examples

```hd
use std.encoding.json.{decode, encode}

# Built-in types need no derive.
let maybe: List[i32?] = [.Some(1), .None]
assert_equal(encode(maybe), .Ok("[1,null]"))
assert_equal(decode::[Map[string, List[i32]]]("{\"a\": [1, 2]}"), .Ok({"a": [1, 2]}))
```

<a id="Rename"></a>
## `Rename`

```hd
pub struct Rename:
    pub name: string
```

The attribute value `@rename("name")` makes: the name a field or enum variant has in the written form.

Use it when the document's name is not a valid or pleasant hd name, such as
`totalCents` for a field written `total_cents`. It wins over [`rename_all`].

**Fact type.**

```hd
@annotate(.Field, .Variant)
```

A value of this type is a fact: it annotates fields and variants, written as a decorator on the target. Its values are not checked against the target's type.

<a id="SkipNone"></a>
## `SkipNone`

```hd
pub struct SkipNone[F]
```

The attribute value `@skip_none()` makes: leave an optional field out of the output when it is `.None`.

**Fact type.**

```hd
@annotate::[F](.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. `F` is inferred as the target's type.

<a id="Skip"></a>
## `Skip`

```hd
pub struct Skip
```

The attribute value `@skip()` makes: leave a field out of the written form.

**Fact type.**

```hd
@annotate(.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. Its values are not checked against the target's type.

<a id="Flatten"></a>
## `Flatten`

```hd
pub struct Flatten
```

The attribute value `@flatten()` makes: write the fields of a nested record or map directly inside its parent.

**Fact type.**

```hd
@annotate(.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. Its values are not checked against the target's type.

<a id="Rest"></a>
## `Rest`

```hd
pub struct Rest
```

The attribute value `@rest()` makes: collect the keys no field claims into this map field.

**Fact type.**

```hd
@annotate(.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. Its values are not checked against the target's type.

<a id="UnixSeconds"></a>
## `UnixSeconds`

```hd
pub struct UnixSeconds
```

The attribute value `@unix_seconds()` makes: write a timestamp field as whole seconds since 1970.

**Fact type.**

```hd
@annotate::[Timestamp](.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. A target's type must be `Timestamp`.

<a id="RenameAll"></a>
## `RenameAll`

```hd
pub struct RenameAll:
    pub style: RenameCase
```

The attribute value `@rename_all(style)` makes: the naming style for all fields, or all variants, of a type.

**Fact type.**

```hd
@annotate(.Data, .Enum)
```

A value of this type is a fact: it annotates structs and enums, written as a decorator on the target. Its values are not checked against the target's type.

<a id="RenameCase"></a>
## `RenameCase`

```hd
pub enum RenameCase:
    Lowercase
    Uppercase
    PascalCase
    CamelCase
    SnakeCase
    ScreamingSnakeCase
    KebabCase
    ScreamingKebabCase
```

The naming styles [`rename_all`] can apply: `Lowercase`, `Uppercase`,
`PascalCase`, `CamelCase`, `SnakeCase`, `ScreamingSnakeCase`, `KebabCase`
and `ScreamingKebabCase`.

### Examples

```hd
use std.encoding.RenameCase

assert(RenameCase.CamelCase != RenameCase.SnakeCase)
```

<a id="EnumTagging"></a>
## `EnumTagging`

```hd
pub enum EnumTagging:
    Internal(tag: string)
    Adjacent(tag: string, content: string)
    Untagged
```

How an enum is written: with its variant name inside the object (`Internal`), next to its payload (`Adjacent`), or not at all (`Untagged`).

Pick one with [`tag`] or [`untagged`].

**Fact type.**

```hd
@annotate(.Enum)
```

A value of this type is a fact: it annotates enums, written as a decorator on the target. Its values are not checked against the target's type.

<a id="MapKeyValue"></a>
## `MapKeyValue`

```hd
pub enum MapKeyValue:
    Bool(value: bool)
    Int(value: i64)
    Uint(value: u64)
    Text(value: string)
```

The kinds of value a format can keep as a map key: a `Bool`, an `Int`, a `Uint` or a `Text`.

<a id="ValueKind"></a>
## `ValueKind`

```hd
pub enum ValueKind:
    Null
    Bool
    Int
    Uint
    Float
    Text
    List
    Map
    Bytes
```

The kind of the next value in a document that describes its own contents: `Null`, `Bool`, `Int`, `Uint`, `Float`, `Text`, `List`, `Map` or `Bytes`.

A [`Deserializer`] reports it from [`Deserializer.peek`], so a reader can decide how to read.

<a id="Serialize"></a>
## `Serialize`

```hd
pub trait Serialize:
    fn serialize[W < Serializer](&self, out: &mut W) -> Result[void, W::Error]
    fn serialize_field[W < Serializer](&self, out: &mut W, facts: Facts) -> Result[void, W::Error]
    fn is_absent(&self) -> bool
    fn regular() -> bool
    fn inline_shape[W < Serializer](variant: usize?) -> InlineShape?
    fn inline_fields[W < Serializer](variant: usize?) -> InlineFields
```

A type that can be written by every format, such as JSON.

Mark your type with `@derive(Serialize)` and `std.encoding.json.encode` can
write it. Numbers, strings, `bool`, lists, maps, sets, tuples and options
already implement it. Implement it by hand only for a type that needs its
own shape on the wire.

### Examples

```hd
use std.encoding.json.encode

assert_equal(encode(1.5), .Ok("1.5"))
assert_equal(encode(Option::[string].Some("x")), .Ok("\"x\""))
assert_equal(encode((1, true)), .Ok("[1,true]"))
```

A hand-written implementation, for a type with its own shape on the wire:

```hd
use std.encoding.{Deserialize, Deserializer, Serialize, Serializer}
use std.encoding.json.{decode, encode}

# A version written as one string, "1.2", instead of an object.
@derive(Debug, Eq)
struct Version:
    major: i32
    minor: i32

impl Serialize for Version:
    fn serialize[W < Serializer](&self, out: &mut W) -> Result[void, W::Error]:
        out.text("${self.major}.${self.minor}")

impl Deserialize for Version:
    fn deserialize[R < Deserializer](input: &mut R) -> Result[Self, R::Error]:
        text := input.text("a version such as 1.2")?
        match text.split_once("."):
            .Some((major, minor)) => match (major.parse::[i32](), minor.parse::[i32]()):
                (.Ok(major), .Ok(minor)) => .Ok(Version { major, minor })
                _ => .Err(input.invalid("a version such as 1.2"))
            .None => .Err(input.invalid("a version such as 1.2"))

assert_equal(encode(Version { major: 1, minor: 2 }), .Ok("\"1.2\""))
assert_equal(decode::[Version]("\"3.4\""), .Ok(Version { major: 3, minor: 4 }))
assert(decode::[Version]("\"3\"").is_err())
```

<h3 id="Serialize.serialize"><code>fn serialize[W &lt; Serializer](&amp;self, out: &amp;mut W) -&gt; Result[void, W::Error]</code></h3>

<h3 id="Serialize.serialize_field"><code>fn serialize_field[W &lt; Serializer](&amp;self, out: &amp;mut W, facts: Facts) -&gt; Result[void, W::Error]</code></h3>

<h3 id="Serialize.is_absent"><code>fn is_absent(&amp;self) -&gt; bool</code></h3>

<h3 id="Serialize.regular"><code>fn regular() -&gt; bool</code></h3>

Whether every value's [`Serialize.serialize`] makes a regular walk, so a format may write it directly: one value, a key before each map or member value, every key new in its object, and each end matching its begin.

<h3 id="Serialize.inline_shape"><code>fn inline_shape[W &lt; Serializer](variant: usize?) -&gt; InlineShape?</code></h3>

<h3 id="Serialize.inline_fields"><code>fn inline_fields[W &lt; Serializer](variant: usize?) -&gt; InlineFields</code></h3>

<a id="Deserialize"></a>
## `Deserialize`

```hd
pub trait Deserialize:
    fn deserialize[R < Deserializer](input: &mut R) -> Result[Self, R::Error]
    fn deserialize_inline[R < Deserializer](input: &mut R) -> Result[Self, R::Error]
    fn deserialize_field[R < Deserializer](input: &mut R, facts: Facts) -> Result[Self, R::Error]
```

A type that can be read by every format, such as JSON.

Mark your type with `@derive(Deserialize)` and `std.encoding.json.decode`
can read it. Numbers, strings, `bool`, lists, maps, sets, tuples and options
already implement it. Implement it by hand only for a type that needs its
own shape on the wire.

### Examples

```hd
use std.encoding.json.decode

assert_equal(decode::[f64]("1.5"), .Ok(1.5))
assert_equal(decode::[Option[string]]("null"), .Ok(.None))
assert_equal(decode::[(i32, bool)]("[1, true]"), .Ok((1, true)))
```

<h3 id="Deserialize.deserialize"><code>fn deserialize[R &lt; Deserializer](input: &amp;mut R) -&gt; Result[Self, R::Error]</code></h3>

<h3 id="Deserialize.deserialize_inline"><code>fn deserialize_inline[R &lt; Deserializer](input: &amp;mut R) -&gt; Result[Self, R::Error]</code></h3>

<h3 id="Deserialize.deserialize_field"><code>fn deserialize_field[R &lt; Deserializer](input: &amp;mut R, facts: Facts) -&gt; Result[Self, R::Error]</code></h3>

<a id="MapKey"></a>
## `MapKey`

```hd
pub trait MapKey:
    fn to_key(&self) -> MapKeyValue
    fn from_key(value: MapKeyValue) -> Self?
    fn distinct() -> bool
```

A type that can be the key of a map in a written document.

Strings and integers already are. Keys are written as text in JSON, so
`Map[i32, string]` writes `{"1": "a"}`.

### Examples

```hd
use std.encoding.json.{decode, encode}

let mut by_id: Map[i32, string] = {}
by_id[1] = "a"
assert_equal(encode(by_id), .Ok("{\"1\":\"a\"}"))
assert_equal(decode::[Map[i32, string]]("{\"1\": \"a\"}"), .Ok({1: "a"}))
```

<h3 id="MapKey.to_key"><code>fn to_key(&amp;self) -&gt; MapKeyValue</code></h3>

<h3 id="MapKey.from_key"><code>fn from_key(value: MapKeyValue) -&gt; Self?</code></h3>

<h3 id="MapKey.distinct"><code>fn distinct() -&gt; bool</code></h3>

Whether two different keys always write different [`MapKey.to_key`] values, so a map's keys stay new in its object.

<a id="Serializer"></a>
## `Serializer`

```hd
pub trait Serializer:
    fn invalid(&mut self, expected: string) -> Self::Error
    fn inline_output(&mut self) -> (&mut dyn Serializer[Error = Self::Error], bool)
    fn enter_inline(&mut self, member: string, inherit: bool) -> void
    fn leave_inline(&mut self) -> void
    fn invalid_flatten(&mut self) -> Self::Error
    fn duplicate_key(&mut self, key: string) -> Self::Error
    fn needs_inline_keys() -> bool
    fn inline_keys(
        &mut self,
        factory: InlineFactory,
        variant: usize?,
    ) -> Result[(*Map[string, bool])?, Self::Error]
    type Error
    fn null(&mut self) -> Result[void, Self::Error]
    fn bool(&mut self, value: bool) -> Result[void, Self::Error]
    fn int(&mut self, value: i64) -> Result[void, Self::Error]
    fn uint(&mut self, value: u64) -> Result[void, Self::Error]
    fn float(&mut self, value: f64) -> Result[void, Self::Error]
    fn text(&mut self, value: string) -> Result[void, Self::Error]
    fn bytes(&mut self, value: List[u8]) -> Result[void, Self::Error]
    fn begin_list(&mut self, len: usize) -> Result[void, Self::Error]
    fn end_list(&mut self) -> Result[void, Self::Error]
    fn begin_map(&mut self, len: usize) -> Result[void, Self::Error]
    fn key(&mut self, key: string) -> Result[void, Self::Error]
    fn map_key(&mut self, key: MapKeyValue) -> Result[void, Self::Error]
    fn end_map(&mut self) -> Result[void, Self::Error]
    fn begin_data(&mut self, facts: Facts, v: &VariantInfo) -> Result[void, Self::Error]
    fn begin_variant(&mut self, facts: Facts, v: &VariantInfo) -> Result[void, Self::Error]
    fn begin_newtype_variant(&mut self, facts: Facts, v: &VariantInfo) -> Result[void, Self::Error]
    fn begin_tuple_variant(
        &mut self,
        facts: Facts,
        v: &VariantInfo,
        len: usize,
    ) -> Result[void, Self::Error]
    fn member(&mut self, m: &Member) -> Result[void, Self::Error]
    fn end_data(&mut self) -> Result[void, Self::Error]
    fn end_variant(&mut self) -> Result[void, Self::Error]
```

The writing side of a format.

A format implements it so every [`Serialize`] type can be written in that
format: one method per kind of value (`int`, `text`, `begin_list`, `begin_map`
and so on). Programs that only use JSON never touch it. Implement it to add a
new format.

<h3 id="Serializer.invalid"><code>fn invalid(&amp;mut self, expected: string) -&gt; Self::Error</code></h3>

<h3 id="Serializer.inline_output"><code>fn inline_output(&amp;mut self) -&gt; (&amp;mut dyn Serializer[Error = Self::Error], bool)</code></h3>

<h3 id="Serializer.enter_inline"><code>fn enter_inline(&amp;mut self, member: string, inherit: bool) -&gt; void</code></h3>

<h3 id="Serializer.leave_inline"><code>fn leave_inline(&amp;mut self) -&gt; void</code></h3>

<h3 id="Serializer.invalid_flatten"><code>fn invalid_flatten(&amp;mut self) -&gt; Self::Error</code></h3>

<h3 id="Serializer.duplicate_key"><code>fn duplicate_key(&amp;mut self, key: string) -&gt; Self::Error</code></h3>

<h3 id="Serializer.needs_inline_keys"><code>fn needs_inline_keys() -&gt; bool</code></h3>

<h3 id="Serializer.inline_keys"><code>fn inline_keys(
    &amp;mut self,
    factory: InlineFactory,
    variant: usize?,
) -&gt; Result[(*Map[string, bool])?, Self::Error]</code></h3>

<h3 id="Serializer.Error"><code>type Error</code></h3>

<h3 id="Serializer.null"><code>fn null(&amp;mut self) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Serializer.bool"><code>fn bool(&amp;mut self, value: bool) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Serializer.int"><code>fn int(&amp;mut self, value: i64) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Serializer.uint"><code>fn uint(&amp;mut self, value: u64) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Serializer.float"><code>fn float(&amp;mut self, value: f64) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Serializer.text"><code>fn text(&amp;mut self, value: string) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Serializer.bytes"><code>fn bytes(&amp;mut self, value: List[u8]) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Serializer.begin_list"><code>fn begin_list(&amp;mut self, len: usize) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Serializer.end_list"><code>fn end_list(&amp;mut self) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Serializer.begin_map"><code>fn begin_map(&amp;mut self, len: usize) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Serializer.key"><code>fn key(&amp;mut self, key: string) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Serializer.map_key"><code>fn map_key(&amp;mut self, key: MapKeyValue) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Serializer.end_map"><code>fn end_map(&amp;mut self) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Serializer.begin_data"><code>fn begin_data(&amp;mut self, facts: Facts, v: &amp;VariantInfo) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Serializer.begin_variant"><code>fn begin_variant(&amp;mut self, facts: Facts, v: &amp;VariantInfo) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Serializer.begin_newtype_variant"><code>fn begin_newtype_variant(&amp;mut self, facts: Facts, v: &amp;VariantInfo) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Serializer.begin_tuple_variant"><code>fn begin_tuple_variant(
    &amp;mut self,
    facts: Facts,
    v: &amp;VariantInfo,
    len: usize,
) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Serializer.member"><code>fn member(&amp;mut self, m: &amp;Member) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Serializer.end_data"><code>fn end_data(&amp;mut self) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Serializer.end_variant"><code>fn end_variant(&amp;mut self) -&gt; Result[void, Self::Error]</code></h3>

<a id="Deserializer"></a>
## `Deserializer`

```hd
pub trait Deserializer:
    type Error
    type Mark < Copy
    fn mark(&mut self) -> Self::Mark
    fn reset(&mut self, to: Self::Mark) -> void
    fn release(&mut self, saved: Self::Mark) -> void
    fn peek(&mut self) -> Result[ValueKind, Self::Error]
    fn is_null(&mut self) -> Result[bool, Self::Error]
    fn bool(&mut self, expected: string) -> Result[bool, Self::Error]
    fn int(&mut self, expected: string) -> Result[i64, Self::Error]
    fn uint(&mut self, expected: string) -> Result[u64, Self::Error]
    fn float(&mut self, expected: string) -> Result[f64, Self::Error]
    fn text(&mut self, expected: string) -> Result[string, Self::Error]
    fn bytes(&mut self, expected: string) -> Result[List[u8], Self::Error]
    fn begin_list(&mut self) -> Result[void, Self::Error]
    fn next_item(&mut self) -> Result[bool, Self::Error]
    fn begin_map(&mut self) -> Result[void, Self::Error]
    fn next_key(&mut self) -> Result[string?, Self::Error]
    fn next_map_key(&mut self) -> Result[MapKeyValue?, Self::Error]
    fn begin_data(&mut self, facts: Facts, v: &VariantInfo) -> Result[usize, Self::Error]
    fn begin_variant(
        &mut self,
        facts: Facts,
        choices: List[VariantInfo],
    ) -> Result[usize, Self::Error]
    fn begin_newtype_variant(&mut self) -> Result[void, Self::Error]
    fn begin_tuple_variant(&mut self, len: usize) -> Result[void, Self::Error]
    fn member(&mut self, m: &Member) -> Result[void, Self::Error]
    fn end_data(&mut self) -> Result[void, Self::Error]
    fn end_variant(&mut self) -> Result[void, Self::Error]
    fn invalid(&mut self, expected: string) -> Self::Error
    fn prepare_fields(&mut self, members: &List[Member], facts: Facts) -> Result[void, Self::Error]
    fn inline_field[F < Deserialize](&mut self, rest: bool) -> Result[F, Self::Error]
    fn is_absent(&mut self) -> bool
    fn keyed(&self) -> bool
    fn next_field(
        &mut self,
        members: &List[Member],
        id: usize,
        facts: Facts,
        guess: usize,
    ) -> Result[usize?, Self::Error]
    fn absent_field(&mut self, m: &Member, facts: Facts) -> void
    fn duplicate_field(&mut self) -> Self::Error
    fn skip(&mut self) -> Result[void, Self::Error]
```

The reading side of a format.

A format implements it so every [`Deserialize`] type can be read from that
format: it hands out one value at a time, in the kinds of [`ValueKind`].
Programs that only use JSON never touch it. Implement it to add a new format.

<h3 id="Deserializer.Error"><code>type Error</code></h3>

<h3 id="Deserializer.Mark"><code>type Mark &lt; Copy</code></h3>

<h3 id="Deserializer.mark"><code>fn mark(&amp;mut self) -&gt; Self::Mark</code></h3>

<h3 id="Deserializer.reset"><code>fn reset(&amp;mut self, to: Self::Mark) -&gt; void</code></h3>

<h3 id="Deserializer.release"><code>fn release(&amp;mut self, saved: Self::Mark) -&gt; void</code></h3>

<h3 id="Deserializer.peek"><code>fn peek(&amp;mut self) -&gt; Result[ValueKind, Self::Error]</code></h3>

<h3 id="Deserializer.is_null"><code>fn is_null(&amp;mut self) -&gt; Result[bool, Self::Error]</code></h3>

<h3 id="Deserializer.bool"><code>fn bool(&amp;mut self, expected: string) -&gt; Result[bool, Self::Error]</code></h3>

<h3 id="Deserializer.int"><code>fn int(&amp;mut self, expected: string) -&gt; Result[i64, Self::Error]</code></h3>

<h3 id="Deserializer.uint"><code>fn uint(&amp;mut self, expected: string) -&gt; Result[u64, Self::Error]</code></h3>

<h3 id="Deserializer.float"><code>fn float(&amp;mut self, expected: string) -&gt; Result[f64, Self::Error]</code></h3>

<h3 id="Deserializer.text"><code>fn text(&amp;mut self, expected: string) -&gt; Result[string, Self::Error]</code></h3>

<h3 id="Deserializer.bytes"><code>fn bytes(&amp;mut self, expected: string) -&gt; Result[List[u8], Self::Error]</code></h3>

<h3 id="Deserializer.begin_list"><code>fn begin_list(&amp;mut self) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Deserializer.next_item"><code>fn next_item(&amp;mut self) -&gt; Result[bool, Self::Error]</code></h3>

<h3 id="Deserializer.begin_map"><code>fn begin_map(&amp;mut self) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Deserializer.next_key"><code>fn next_key(&amp;mut self) -&gt; Result[string?, Self::Error]</code></h3>

<h3 id="Deserializer.next_map_key"><code>fn next_map_key(&amp;mut self) -&gt; Result[MapKeyValue?, Self::Error]</code></h3>

<h3 id="Deserializer.begin_data"><code>fn begin_data(&amp;mut self, facts: Facts, v: &amp;VariantInfo) -&gt; Result[usize, Self::Error]</code></h3>

<h3 id="Deserializer.begin_variant"><code>fn begin_variant(
    &amp;mut self,
    facts: Facts,
    choices: List[VariantInfo],
) -&gt; Result[usize, Self::Error]</code></h3>

<h3 id="Deserializer.begin_newtype_variant"><code>fn begin_newtype_variant(&amp;mut self) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Deserializer.begin_tuple_variant"><code>fn begin_tuple_variant(&amp;mut self, len: usize) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Deserializer.member"><code>fn member(&amp;mut self, m: &amp;Member) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Deserializer.end_data"><code>fn end_data(&amp;mut self) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Deserializer.end_variant"><code>fn end_variant(&amp;mut self) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Deserializer.invalid"><code>fn invalid(&amp;mut self, expected: string) -&gt; Self::Error</code></h3>

<h3 id="Deserializer.prepare_fields"><code>fn prepare_fields(&amp;mut self, members: &amp;List[Member], facts: Facts) -&gt; Result[void, Self::Error]</code></h3>

<h3 id="Deserializer.inline_field"><code>fn inline_field[F &lt; Deserialize](&amp;mut self, rest: bool) -&gt; Result[F, Self::Error]</code></h3>

<h3 id="Deserializer.is_absent"><code>fn is_absent(&amp;mut self) -&gt; bool</code></h3>

<h3 id="Deserializer.keyed"><code>fn keyed(&amp;self) -&gt; bool</code></h3>

<h3 id="Deserializer.next_field"><code>fn next_field(
    &amp;mut self,
    members: &amp;List[Member],
    id: usize,
    facts: Facts,
    guess: usize,
) -&gt; Result[usize?, Self::Error]</code></h3>

<h3 id="Deserializer.absent_field"><code>fn absent_field(&amp;mut self, m: &amp;Member, facts: Facts) -&gt; void</code></h3>

<h3 id="Deserializer.duplicate_field"><code>fn duplicate_field(&amp;mut self) -&gt; Self::Error</code></h3>

<h3 id="Deserializer.skip"><code>fn skip(&amp;mut self) -&gt; Result[void, Self::Error]</code></h3>

<a id="rename"></a>
## `rename`

```hd
pub fn rename(name: string) -> Rename
```

Names a field or variant in the written form: write `@rename("totalCents")`
above the field.

Use it when the wire name differs from the hd name. For a whole type, use
[`rename_all`].

### Examples

```hd
use std.encoding.{Deserialize, Serialize, rename}
use std.encoding.json.{decode, encode}

@derive(Serialize, Deserialize, Debug, Eq)
struct Price:
    @rename("totalCents")
    total_cents: i64

assert_equal(encode(Price { total_cents: 250 }), .Ok("{\"totalCents\":250}"))
assert_equal(decode::[Price]("{\"totalCents\": 99}"), .Ok(Price { total_cents: 99 }))
```

<a id="skip_none"></a>
## `skip_none`

```hd
pub fn skip_none[T]() -> SkipNone[T?]
```

Leaves an optional field out of the written form when it is `.None`: write `@skip_none()` above the field.

Without it, `.None` is written as [`Serializer.null`]. Reading is unchanged: a missing
optional field reads as `.None` either way.

### Examples

```hd
use std.encoding.{Deserialize, Serialize, skip_none}
use std.encoding.json.{decode, encode}

@derive(Serialize, Deserialize, Debug, Eq)
struct Contact:
    name: string
    @skip_none()
    email: string?

assert_equal(encode(Contact { name: "Ada", email: .None }), .Ok("{\"name\":\"Ada\"}"))
assert_equal(encode(Contact { name: "Ada", email: .Some("a@x.io") }), .Ok("{\"name\":\"Ada\",\"email\":\"a@x.io\"}"))
assert_equal(decode::[Contact]("{\"name\": \"Ada\"}"), .Ok(Contact { name: "Ada", email: .None }))
```

<a id="skip"></a>
## `skip`

```hd
pub fn skip() -> Skip
```

Leaves a field out of the written form, and gives it its default value when reading: write `@skip()` above the field.

Use it for caches and runtime state that must not be saved. The field needs a
default value.

### Examples

```hd
use std.encoding.{Deserialize, Serialize, skip}
use std.encoding.json.{decode, encode}

@derive(Serialize, Deserialize, Debug, Eq)
struct Session:
    user: string
    @skip()
    visits: i32 = 0

assert_equal(encode(Session { user: "ada", visits: 3 }), .Ok("{\"user\":\"ada\"}"))
assert_equal(decode::[Session]("{\"user\": \"ada\"}"), .Ok(Session { user: "ada", visits: 0 }))
```

<a id="flatten"></a>
## `flatten`

```hd
pub fn flatten() -> Flatten
```

Writes the entries of a nested struct or map directly inside the containing object, with no key of their own: write `@flatten()` above the field.

Use it to share a group of fields between several types. Only structs and
maps can be flattened.

### Examples

```hd
use std.encoding.{Deserialize, Serialize, flatten}
use std.encoding.json.{decode, encode}

@derive(Serialize, Deserialize, Debug, Eq)
struct Audit:
    created_by: string
    version: i32

@derive(Serialize, Deserialize, Debug, Eq)
struct Document:
    title: string
    @flatten()
    audit: Audit

doc := Document { title: "Plan", audit: Audit { created_by: "ada", version: 2 } }
text := "{\"title\":\"Plan\",\"created_by\":\"ada\",\"version\":2}"
assert_equal(encode(&doc), .Ok(text))
assert_equal(decode::[Document](text), .Ok(doc))
```

<a id="rest"></a>
## `rest`

```hd
pub fn rest() -> Rest
```

Marks a map field that receives every key the other fields do not name, and writes them back out: write `@rest()` above the field.

Use it to keep unknown keys when reading and rewriting a document.

### Examples

```hd
use std.encoding.{Deserialize, Serialize, rest}
use std.encoding.json.{Json, decode, encode}

@derive(Serialize, Deserialize, Debug, Eq)
struct Settings:
    theme: string
    @rest()
    other: Map[string, Json]

text := "{\"theme\":\"dark\",\"font\":12}"
settings := decode::[Settings](text).unwrap()
assert_equal(settings.other.get(&"font").and_then(fn(font): font.as_i64()), .Some(12))
assert_equal(encode(&settings), .Ok(text))
```

<a id="unix_seconds"></a>
## `unix_seconds`

```hd
pub fn unix_seconds() -> UnixSeconds
```

Writes a [`Timestamp`] field as signed whole Unix seconds, instead of as a date string: write `@unix_seconds()` above the field.

### Examples

```hd
use std.encoding.{Deserialize, Serialize, unix_seconds}
use std.encoding.json.{decode, encode}
use std.time.Timestamp

@derive(Serialize, Deserialize, Debug, Eq)
struct Login:
    user: string
    @unix_seconds()
    at: Timestamp

login := Login { user: "ada", at: Timestamp::from_unix_milliseconds(1_700_000_000_000) }
assert_equal(encode(&login), .Ok("{\"user\":\"ada\",\"at\":1700000000}"))
assert_equal(decode::[Login]("{\"user\":\"ada\",\"at\":1700000000}"), .Ok(login))
```

<a id="rename_all"></a>
## `rename_all`

```hd
pub fn rename_all(style: RenameCase) -> RenameAll
```

Sets the naming style of every field of a struct, or every variant of an enum, in the written form: write `@rename_all(.CamelCase)` above the type.

An explicit `@rename` on one field still wins over it.

### Examples

```hd
use std.encoding.{Serialize, rename, rename_all}
use std.encoding.json.encode

@derive(Serialize)
@rename_all(.CamelCase)
struct Order:
    order_id: i32
    @rename("note")
    customer_note: string

assert_equal(encode(Order { order_id: 7, customer_note: "fast" }), .Ok("{\"orderId\":7,\"note\":\"fast\"}"))
```

<a id="tag"></a>
## `tag`

```hd
pub fn tag(tag: string, content: string? = .None) -> EnumTagging
```

Writes the variant name under the key `tag`, together with the payload fields: write `@tag("type")` above the enum.

With a `content` key, as in `@tag("type", "data")`, the payload goes under
that key beside the tag instead. Use it to match APIs that carry a type field.

### Examples

```hd
use std.encoding.{Deserialize, Serialize, tag}
use std.encoding.json.{decode, encode}

@derive(Serialize, Deserialize, Debug, Eq)
@tag("type")
enum Shape:
    Circle(radius: i32)
    Square(side: i32)

@derive(Serialize)
@tag("kind", "data")
enum Message:
    Text(body: string)
    Ping

assert_equal(encode(Shape.Circle(radius=2)), .Ok("{\"type\":\"Circle\",\"radius\":2}"))
assert_equal(decode::[Shape]("{\"type\": \"Square\", \"side\": 3}"), .Ok(Shape.Square(side=3)))
assert_equal(encode(Message.Text(body="hi")), .Ok("{\"kind\":\"Text\",\"data\":{\"body\":\"hi\"}}"))
```

<a id="untagged"></a>
## `untagged`

```hd
pub fn untagged() -> EnumTagging
```

Writes only the payload with no variant name: write `@untagged()` above the enum.

When reading, the variants are tried in the order they are declared and the
first that fits wins, so put the most specific first.

### Examples

```hd
use std.encoding.{Deserialize, Serialize, untagged}
use std.encoding.json.{decode, encode}

@derive(Serialize, Deserialize, Debug, Eq)
@untagged
enum Id:
    Number(i64)
    Name(string)

assert_equal(encode(Id.Number(7)), .Ok("7"))
assert_equal(decode::[Id]("42"), .Ok(Id.Number(42)))
assert_equal(decode::[Id]("\"abc\""), .Ok(Id.Name("abc")))
```

<a id="member_name"></a>
## `member_name`

```hd
pub fn member_name(member: &Member, container: Facts) -> string
```

Returns the name a member has in the written form, applying [`rename`], then [`rename_all`], then its hd name.

It is for authors of formats; ordinary programs never call it.

<a id="read_parsed"></a>
## `read_parsed`

```hd
pub fn read_parsed[T < Parse, R < Deserializer](
    input: &mut R,
    expected: string,
) -> Result[T, R::Error]
```

Reads a text value and converts it with `T`'s [`Parse`] implementation; a failed parse becomes the format's error.

Use it in a hand-written [`Deserialize`] for a type that is written as a
string.

<a id="inline_kind"></a>
## `inline_kind`

```hd
pub fn inline_kind(m: &Member) -> u8
```

Tells how a member is merged into its parent: 0 for an ordinary field, 1 for [`flatten`], 2 for [`rest`]. For format authors.

<a id="has_inline"></a>
## `has_inline`

```hd
pub fn has_inline(members: &List[Member]) -> bool
```

Tells whether any member is flattened or collects the rest. For format authors.

## Structs

- [`InlineFields`](https://herringtondarkholme.github.io/hd-lang/std/encoding/struct.InlineFields.html): The key names a flattened type contributes to its parent object, and the descriptions of its own flattened parts; for format authors.
- [`InlineShape`](https://herringtondarkholme.github.io/hd-lang/std/encoding/struct.InlineShape.html): A static description of the keys a derived type can write, used by formats to catch duplicate keys; for format authors.

## Type Aliases

- [`InlineFactory`](https://herringtondarkholme.github.io/hd-lang/std/encoding/type.InlineFactory.html): Makes the key description of a type, or of one of its variants, for a format that checks flattened keys; for format authors.

Reference: [std.encoding.serde](https://herringtondarkholme.github.io/hd-lang/std/encoding.html)
