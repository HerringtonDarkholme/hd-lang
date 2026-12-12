# Module `std.encoding.serde`

Format-neutral serialization: data kinds, field facts, and derive templates.

- [`Rename`](#Rename): A member's or variant's document name, independent of its hd source name.
- [`rename`](#rename): Names a member or variant on the document wire.
- [`SkipNone`](#SkipNone): Omits an optional member when it is None.
- [`skip_none`](#skip_none): Marks an optional member for omission when absent.
- [`Skip`](#Skip): Omits a member from serialization and restores its declared default.
- [`skip`](#skip): Marks a member as skipped in this serde derivation.
- [`Flatten`](#Flatten): Inlines a member's object entries in its containing record.
- [`flatten`](#flatten): Marks a field whose object entries are written in its containing record.
- [`Rest`](#Rest): Collects the containing record's remaining keys in a map member.
- [`rest`](#rest): Marks a map field that receives keys not claimed by named members.
- [`UnixSeconds`](#UnixSeconds): Selects signed whole Unix seconds for a timestamp field.
- [`unix_seconds`](#unix_seconds): A timestamp's scalar representation, scoped to one serde derivation.
- [`RenameCase`](#RenameCase): The eight document member-name styles.
- [`RenameAll`](#RenameAll): The default naming style for a record's members or an enum's variants and members.
- [`rename_all`](#rename_all): Configures the default document member-name style.
- [`EnumTagging`](#EnumTagging): How an enum is represented on a document wire.
- [`tag`](#tag): Places the variant name under `tag`; `content` selects adjacent form when present.
- [`untagged`](#untagged): Writes only the variant payload and tries variants in declaration order when reading.
- [`member_name`](#member_name): Resolves a wire name: member rename, then container rename_all, then source name.
- [`Serialize`](#Serialize): A type that can write itself to a `Serializer`; the compiler knows it for the boundary rule.
- [`Deserialize`](#Deserialize): A type that can read itself from a `Deserializer`; the compiler knows it for the boundary rule.
- [`read_parsed`](#read_parsed): Reads one text value through an existing Parse implementation.
- [`MapKeyValue`](#MapKeyValue): The scalar kinds a serialization format may preserve for a map key.
- [`MapKey`](#MapKey): A value that a serialization format may use as a map key.
- [`Serializer`](#Serializer): The format side of writing: it receives a value's parts, or fails with an error of its own type.
- [`ValueKind`](#ValueKind): The kind of a single value a `Deserializer` offers.
- [`Deserializer`](#Deserializer): The format side of reading: it offers a value's parts, or fails with an error of its own type.
- [`inline_kind`](#inline_kind)
- [`has_inline`](#has_inline)
- [`InlineFactory`](spec/std/serde.md): re-export of `std.encoding.inline_keys.InlineFactory`
- [`InlineFields`](spec/std/serde.md): re-export of `std.encoding.inline_keys.InlineFields`
- [`InlineShape`](spec/std/serde.md): re-export of `std.encoding.inline_keys.InlineShape`

<a id="Rename"></a>
## `Rename`

```hd
pub struct Rename:
    pub name: string
```

A member's or variant's document name, independent of its hd source name.
See [std-serde.rename.variant-fact](../../../spec/std/serde.md#r-std-serde.rename.variant-fact).

<a id="rename"></a>
## `rename`

```hd
pub fn rename(name: string) -> Rename
```

Names a member or variant on the document wire.
See [std-serde.rename.variant-fact](../../../spec/std/serde.md#r-std-serde.rename.variant-fact).

<a id="SkipNone"></a>
## `SkipNone`

```hd
pub struct SkipNone[F < ?Copy]
```

Omits an optional member when it is None.
See [std-serde.skip-none.fact.phantom](../../../spec/std/serde.md#r-std-serde.skip-none.fact.phantom).

<a id="skip_none"></a>
## `skip_none`

```hd
pub fn skip_none[T < ?Copy]() -> SkipNone[T?]
```

Marks an optional member for omission when absent.
See [std-serde.skip-none.constructor](../../../spec/std/serde.md#r-std-serde.skip-none.constructor).

<a id="Skip"></a>
## `Skip`

```hd
pub struct Skip
```

Omits a member from serialization and restores its declared default.
See [std-serde.skip.fact](../../../spec/std/serde.md#r-std-serde.skip.fact).

<a id="skip"></a>
## `skip`

```hd
pub fn skip() -> Skip
```

Marks a member as skipped in this serde derivation.
See [std-serde.skip.constructor](../../../spec/std/serde.md#r-std-serde.skip.constructor).

<a id="Flatten"></a>
## `Flatten`

```hd
pub struct Flatten
```

Inlines a member's object entries in its containing record.

<a id="flatten"></a>
## `flatten`

```hd
pub fn flatten() -> Flatten
```

Marks a field whose object entries are written in its containing record.
See [std-serde.flatten.fact](../../../spec/std/serde.md#r-std-serde.flatten.fact).

<a id="Rest"></a>
## `Rest`

```hd
pub struct Rest
```

Collects the containing record's remaining keys in a map member.

<a id="rest"></a>
## `rest`

```hd
pub fn rest() -> Rest
```

Marks a map field that receives keys not claimed by named members.
See [std-serde.rest.fact](../../../spec/std/serde.md#r-std-serde.rest.fact).

<a id="UnixSeconds"></a>
## `UnixSeconds`

```hd
pub struct UnixSeconds
```

Selects signed whole Unix seconds for a timestamp field.

<a id="unix_seconds"></a>
## `unix_seconds`

```hd
pub fn unix_seconds() -> UnixSeconds
```

A timestamp's scalar representation, scoped to one serde derivation.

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

The eight document member-name styles.
See [std-serde.rename-all.styles](../../../spec/std/serde.md#r-std-serde.rename-all.styles).

<a id="RenameAll"></a>
## `RenameAll`

```hd
pub struct RenameAll:
    pub style: RenameCase
```

The default naming style for a record's members or an enum's variants and members.
See [std-serde.rename-all.fact](../../../spec/std/serde.md#r-std-serde.rename-all.fact).

<a id="rename_all"></a>
## `rename_all`

```hd
pub fn rename_all(style: RenameCase) -> RenameAll
```

Configures the default document member-name style.
See [std-serde.rename-all.constructor](../../../spec/std/serde.md#r-std-serde.rename-all.constructor).

<a id="EnumTagging"></a>
## `EnumTagging`

```hd
pub enum EnumTagging:
    Internal(tag: string)
    Adjacent(tag: string, content: string)
    Untagged
```

How an enum is represented on a document wire.
See [std-serde.enum-tagging.fact](../../../spec/std/serde.md#r-std-serde.enum-tagging.fact).

<a id="tag"></a>
## `tag`

```hd
pub fn tag(tag: string, content: string? = .None) -> EnumTagging
```

Places the variant name under `tag`; `content` selects adjacent form when present.
See [std-serde.enum-tagging.constructors](../../../spec/std/serde.md#r-std-serde.enum-tagging.constructors).

<a id="untagged"></a>
## `untagged`

```hd
pub fn untagged() -> EnumTagging
```

Writes only the variant payload and tries variants in declaration order when reading.
See [std-serde.enum-tagging.constructors](../../../spec/std/serde.md#r-std-serde.enum-tagging.constructors).

<a id="member_name"></a>
## `member_name`

```hd
pub fn member_name(member: &Member, container: Facts) -> string
```

Resolves a wire name: member rename, then container rename_all, then source name.
See [std-serde.member-name.precedence](../../../spec/std/serde.md#r-std-serde.member-name.precedence).

<a id="Serialize"></a>
## `Serialize`

```hd
pub trait Serialize < ?Copy:
    fn serialize[W < ?Copy & Serializer](&self, out: &mut W) -> Result[void, W::Error]
    fn serialize_field[W < ?Copy & Serializer](
        &self,
        out: &mut W,
        facts: Facts,
    ) -> Result[void, W::Error]
    fn is_absent(&self) -> bool
    fn regular() -> bool
    fn inline_shape[W < ?Copy & Serializer](variant: usize?) -> InlineShape?
    fn inline_fields[W < ?Copy & Serializer](variant: usize?) -> InlineFields
```

A type that can write itself to a `Serializer`; the compiler knows it for the boundary rule.
See [annot.serde.module.v3](../../../spec/lang/14-annotations.md#r-annot.serde.module.v3).

<a id="Serialize.regular"></a>
### `Serialize.regular`

```hd
fn regular() -> bool
```

Whether every value's `serialize` makes a regular walk, so a format may write it directly: one value, a key before each map or member value, every key new in its object, and each end matching its begin.
See [std-serde.regular](../../../spec/std/serde.md#r-std-serde.regular).

<a id="Deserialize"></a>
## `Deserialize`

```hd
pub trait Deserialize < ?Copy:
    fn deserialize[R < ?Copy & Deserializer](input: &mut R) -> Result[Self, R::Error]
    fn deserialize_inline[R < ?Copy & Deserializer](input: &mut R) -> Result[Self, R::Error]
    fn deserialize_field[R < ?Copy & Deserializer](
        input: &mut R,
        facts: Facts,
    ) -> Result[Self, R::Error]
```

A type that can read itself from a `Deserializer`; the compiler knows it for the boundary rule.
See [annot.serde.module.v3](../../../spec/lang/14-annotations.md#r-annot.serde.module.v3).

<a id="read_parsed"></a>
## `read_parsed`

```hd
pub fn read_parsed[T < Parse, R < ?Copy & Deserializer](
    input: &mut R,
    expected: string,
) -> Result[T, R::Error]
```

Reads one text value through an existing Parse implementation.
See [std-serde.read-parsed.decl](../../../spec/std/serde.md#r-std-serde.read-parsed.decl).

<a id="MapKeyValue"></a>
## `MapKeyValue`

```hd
pub enum MapKeyValue:
    Bool(value: bool)
    Int(value: i64)
    Uint(value: u64)
    Text(value: string)
```

The scalar kinds a serialization format may preserve for a map key.
See [std-serde.map-key.value](../../../spec/std/serde.md#r-std-serde.map-key.value).

<a id="MapKey"></a>
## `MapKey`

```hd
pub trait MapKey:
    fn to_key(&self) -> MapKeyValue
    fn from_key(value: MapKeyValue) -> Self?
    fn distinct() -> bool
```

A value that a serialization format may use as a map key.
See [std-serde.map-key.trait](../../../spec/std/serde.md#r-std-serde.map-key.trait).

<a id="MapKey.distinct"></a>
### `MapKey.distinct`

```hd
fn distinct() -> bool
```

Whether two different keys always write different `to_key` values, so a map's keys stay new in its object.
See [std-serde.regular](../../../spec/std/serde.md#r-std-serde.regular).

<a id="Serializer"></a>
## `Serializer`

```hd
pub trait Serializer < ?Copy:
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

The format side of writing: it receives a value's parts, or fails with an error of its own type.
See [annot.serde.module.v3](../../../spec/lang/14-annotations.md#r-annot.serde.module.v3).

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

The kind of a single value a `Deserializer` offers.
See [annot.serde.module.v3](../../../spec/lang/14-annotations.md#r-annot.serde.module.v3).

<a id="Deserializer"></a>
## `Deserializer`

```hd
pub trait Deserializer < ?Copy:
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
    fn begin_data(
        &mut self,
        facts: Facts,
        choices: List[VariantInfo],
    ) -> Result[usize, Self::Error]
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
    fn inline_field[F < ?Copy & Deserialize](&mut self, rest: bool) -> Result[F, Self::Error]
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

The format side of reading: it offers a value's parts, or fails with an error of its own type.
See [annot.serde.module.v3](../../../spec/lang/14-annotations.md#r-annot.serde.module.v3).

<a id="inline_kind"></a>
## `inline_kind`

```hd
pub fn inline_kind(m: &Member) -> u8
```

<a id="has_inline"></a>
## `has_inline`

```hd
pub fn has_inline(members: &List[Member]) -> bool
```

Reference: [std.encoding.serde](spec/std/serde.md)
