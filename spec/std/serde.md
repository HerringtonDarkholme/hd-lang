# Serde

Status: standard library specification draft.

This chapter defines the part of `std.encoding` that `lib/std` writes in
ordinary hd over the language tier:

- the data model: what each `Serializer` call writes, and what each
  `Deserializer` call reads;
- what a derived `Serialize` or `Deserialize` calls, through the traits'
  templates;
- the standard implementations of both traits.

The language tier defines the declarations and what opting in means ([Serialization](../lang/14-annotations.md#serialization)).
The host boundary reads the implementation's output instead of traversing the field tree
([`module.boundary.out`](../lang/10-modules.md#r-module.boundary.out)).

## Data Model

A format sees one value as a tree of calls on its writer:

```text complete std/serde/derived-implementations/serde-derive-call-order.hd
use std.encoding.{Serialize, Serializer}

fn write_pair[W < Serializer](out: &mut W, name: string, count: i64) -> Result[void, W::Error]:
    out.begin_list(2)?
    out.text(name)?
    out.int(count)?
    out.end_list()
```

| Rule | Value | `Serializer` calls |
| --- | --- | --- |
| r[std-serde.model.null] Null | an absent value | `null()` |
| r[std-serde.model.bool] Boolean | `false` or `true` | `bool(value)` |
| r[std-serde.model.int] Signed | an integer that fits `i64` | `int(value)` |
| r[std-serde.model.uint] Unsigned | an integer of an unsigned type | `uint(value)` |
| r[std-serde.model.float] Float | any `f64`, NaN and infinities included | `float(value)` |
| r[std-serde.model.text] Text | a `string` | `text(value)` |
| r[std-serde.model.bytes] Bytes | a `List[u8]` used as one byte string | `bytes(value)` |
| r[std-serde.model.list] List | items in order | `begin_list(len)`, one value per item, `end_list()` |
| r[std-serde.model.map-scalar-keys] Map | entries in order, each with a `MapKeyValue` key | `begin_map(len)`, then per entry `map_key(k)` and one value, then `end_map()` |
| r[std-serde.model.data-record] Data record | a struct value | `begin_data(facts, v)`, then per member `member(m)` and one value, then `end_data()` |
| r[std-serde.model.enum-record] Enum record | a unit, named, or mixed enum variant | `begin_variant(facts, v)`, then per member `member(m)` and one value, then `end_variant()` |
| r[std-serde.model.required-newtype-variant] Newtype variant | an enum variant with one direct payload | `begin_newtype_variant(facts, v)`, then the payload value, then `end_variant()`; the hook is required, so each format must support the shape or return its own error |
| r[std-serde.model.required-tuple-variant] Tuple variant | an enum variant with several direct payloads | `begin_tuple_variant(facts, v, len)`, then the payload values in order, then `end_variant()`; the hook is required, so each format must support the shape or return its own error |

1. r[std-serde.model.one-value] A `serialize` call writes exactly one value of the table: one scalar call, or one begin call, its contents, and the matching end call.
2. r[std-serde.model.container-len] The `len` of `begin_list`, `begin_map`, or `begin_tuple_variant` is the number of items, entries, or direct payload values that follow.
3. r[std-serde.model.variant-args.local-ref] `begin_variant(facts: Facts, v: &VariantInfo)` receives the type-level facts and a local reference to the variant's metadata.
4. r[std-serde.model.data-args.local-ref] `begin_data(facts: Facts, v: &VariantInfo)` receives the type-level facts and a local reference to the struct variant's metadata. Its default calls `begin_variant(facts, v)`, and `end_data`'s default calls `end_variant`.
5. r[std-serde.model.data-variant] A struct value has one variant, whose `of_data` is true.
6. r[std-serde.model.member-args.local-ref] `member(m: &Member)` receives a local reference to the metadata of the member whose value follows.
7. r[std-serde.model.member-facts] The member's facts are those visible to its derivation, as [`annot.structure.per-derivation`](../lang/14-annotations.md#r-annot.structure.per-derivation) specifies.
8. r[std-serde.model.errors] A writer's first `.Err` ends the write. Every standard implementation returns it unchanged, and calls nothing after it.
9. r[std-serde.model.ref-receivers] Every method of `Serializer` and `Deserializer` takes `&mut self`, and `serialize` and `deserialize` take the writer or reader as `&mut W` or `&mut R`. So a format's writer or reader is a struct that changes in place, and its caller reads the struct's fields after the call.

10. r[std-serde.model.bytes-default] `Serializer.bytes(value: List[u8])` defaults to a list of unsigned integers, preserving byte order.
11. r[std-serde.model.bytes-opt-in] A byte string is selected by calling `bytes`; ordinary `List[u8]` serialization remains a list.
12. r[std-serde.model.bytes-value-kind] `ValueKind` includes `Bytes` for a format whose next value is a native byte string.
13. r[std-serde.model.affine-writer] `Serializer` and the writer parameter of `Serialize.serialize` need no `Copy`, so a writer adapter may borrow its output.
14. r[std-serde.model.inline-output-path] `Serializer.inline_output()` returns `(output, inherit)`, a mutable trait view and opaque-path inheritance flag; its default returns `(self, false)`.
15. r[std-serde.model.inline-output-borrow] Inline adapters return their underlying output through this hook, so nested flattening does not build forwarding chains.


> **Why.** Scalar and container calls cover JSON's kinds.
> Variant calls preserve the names and facts a format needs to choose keys or tags.
> Fewer calls than serde's 29 keep a format small while letting binary formats distinguish `int` from `uint`.

### Reading

A `Deserializer` reads the same tree, one call per value:

| Rule | Call | Returns |
| --- | --- | --- |
| r[std-serde.read.peek] `peek` | `peek()` | the `ValueKind` of the next value, without reading it; an absent value is `Null` |
| r[std-serde.read.is-null] `is_null` | `is_null()` | `true` when the next value is null or absent, which reads it; `false` otherwise, which leaves it |
| r[std-serde.read.scalar] Scalars | `bool`, `int`, `uint`, `float`, `text` | the next value, when it is of that kind and fits the result type |
| r[std-serde.read.bytes] Bytes | `bytes(expected: string) -> Result[List[u8], Self::Error]` | the next byte string, in the format's representation |
| r[std-serde.read.list] List | `begin_list()`, then `next_item()` before each item | `next_item` is `true` when an item follows, and `false` after the last |
| r[std-serde.read.map-scalar-keys] Map | `begin_map()`, then `next_map_key()` before each entry | `next_map_key` is the entry's `MapKeyValue`, or `.None` after the last |
| r[std-serde.read.data-record.local-ref] Data record | `begin_data(facts, v)`, then the calls for its members, then `end_data()` | `begin_data` is the index of the one struct variant; its default calls `begin_variant`, and `end_data`'s default calls `end_variant` |
| r[std-serde.read.enum-record] Enum record | `begin_variant(facts, choices)`, then the calls for its payload, then `end_variant()` | `begin_variant` is the index in `choices` of the variant read |
| r[std-serde.read.required-newtype-variant] Newtype variant | `begin_variant(facts, choices)`, `begin_newtype_variant()`, then the direct payload value, then `end_variant()` | `begin_variant` selects the variant; `begin_newtype_variant` is required, so each format must position the reader at the direct payload or return its own error |
| r[std-serde.read.tuple-variant] Tuple variant | `begin_variant(facts, choices)`, `begin_tuple_variant(len)`, then `next_item()` before each direct payload value, then `end_variant()` | `begin_variant` selects the variant; `begin_tuple_variant` positions a payload of exactly `len` items |
| r[std-serde.read.invalid] `invalid` | `invalid(expected)` | the format's error for the value just read, which does not fit `expected` |
| r[std-serde.read.absent] `is_absent` | `is_absent()` | `true` when the member that `member(m)` just positioned has no value at all, which reads nothing; the trait's default body gives `false` |
| r[std-serde.read.keyed] `keyed` | `keyed()` | `true` for a reader that names a record's members itself through `next_field`; the trait's default body gives `false` |
| r[std-serde.read.next-field.inline] `next_field` | `next_field(members, id, facts, guess)` | the index in `members` of the member that the record's next key names, or `.None` after its last key; a key that names no ordinary unskipped member is retained for inline members, or skipped when there are none; the trait's default body is `invalid("keyed record")` |
| r[std-serde.read.absent-field] `absent_field` | `absent_field(m, facts)` | nothing; after it, `is_absent` and `is_null` are true and any other read is the format's missing-member error |
| r[std-serde.read.duplicate-field] `duplicate_field` | `duplicate_field()` | the format's error for a key that names a member an earlier key of the same record named; the trait's default body gives `invalid("unique key")` |
| r[std-serde.read.skip] `skip` | `skip()` | nothing: it reads one value of any kind and drops it; the trait's default body reads the value through `peek` and the calls of its kind |

1. r[std-serde.read.one-value] A `deserialize` call reads exactly one value.
2. r[std-serde.read.expected] Each scalar call's `expected` names the type being read, as `"u8"`. A format's error for a value of another kind may report it.
3. r[std-serde.read.member.local-ref] A `member(m: &Member)` call positions the next value of that member, which the format may report as absent.
4. r[std-serde.read.variant-choice-metadata] `choices` holds the `VariantInfo` of every variant offered to `begin_variant`, in declaration order.
5. r[std-serde.read.tuple-variant-default] `Deserializer`'s default `begin_tuple_variant` rejects the value through `invalid("tuple variant")`, so a format must opt in to tuple variants.
6. r[std-serde.read.next-field.args] `next_field`'s `id` is the record's member directory id, [`annot.structure.members.id`](../lang/14-annotations.md#r-annot.structure.members.id), so every record of one type passes the same `id`. `guess` is the index of the member after the one the previous key named, or 0 before the first key.

7. r[std-serde.read.bytes-default] `Deserializer.bytes` defaults to reading a list of `u8` values, rejecting an item outside `0..=255`.
8. r[std-serde.read.bytes-skip] The default `skip` consumes a native `Bytes` value through `bytes("value")`.

9. r[std-serde.read.data-args.local-ref] `begin_data(&mut self, facts: Facts, v: &VariantInfo) -> Result[usize, Self::Error]` borrows the struct's one variant.
10. r[std-serde.read.data-retained] A format that keeps borrowed data metadata clones it itself.
11. r[std-serde.read.data-default] The default `begin_data` calls `begin_variant(facts, [(*v).clone()])`, offering one owned variant to the existing variant entry point.

```text type-fragment
use std.encoding.Deserializer

fn read_text_or_empty[R < Deserializer](input: &mut R) -> Result[string, R::Error]:
    match input.peek()?:
        .Text => input.text("string")
        _ => .Ok("")
```

> **Note.** `peek` lets a value that holds any kind, such as a `Json`,
> read itself. A format that is not self-describing may return an error
> from `peek`.

> **Why.** `skip` is serde's `IgnoredAny`: a hand-written key loop passes
> a key it does not know with no type to read its value into.

## Derived Implementations

The [templates](../lang/14-annotations.md#templates) drive a format's
writer or reader with a value's members. For the `Session` of
[Serialization](../lang/14-annotations.md#serialization):

| Value | `Serializer` calls of derived `serialize` |
| --- | --- |
| `Session { user: "ada", token: "t", expires_at: 9 }` | `begin_data`, `member` for `user`, `text("ada")`, `member` for `token`, `text("t")`, `member` for `expires_at`, `int(9)`, `end_data()` |

1. r[std-serde.derive.serialize.template] `std.encoding` declares the template of `Serialize`, which `@derive(Serialize)` instantiates.
2. r[std-serde.derive.serialize.data-and-enum-forms.inline] Derived `serialize` writes every included walked member in declaration order. Inline and rest members follow [Inline Members](#inline-members). A struct uses `begin_data`, `member(m)` before each ordinary value, and `end_data`. A unit, named, or mixed positional-and-named enum variant uses `begin_variant`, `member(m)` before each value, and `end_variant`. A pure positional variant uses this derivation's included positional-member count. Zero uses the unit record form, one uses `begin_newtype_variant`, and more uses `begin_tuple_variant` with that count. Every enum form ends with `end_variant`.
3. r[std-serde.derive.deserialize.template] `std.encoding` declares the template of `Deserialize`, which `@derive(Deserialize)` instantiates.
4. r[std-serde.derive.deserialize.data-and-enum-forms.inline] Derived `deserialize` offers a struct's sole variant to `begin_data`. It reads ordinary unskipped built members in declaration order through `member(m)`, then calls `end_data`. For enums, it offers all variants to `begin_variant` and selects the same included-member form as serialization. It reads unskipped built members in declaration order and calls `end_variant`. Records call `member(m)` before each value. Newtypes read their direct value. Tuples call `next_item()` before each direct value.
5. r[std-serde.derive.deserialize.keyed-order.inline] When `keyed()` is `true`, structs and enum records read unskipped built members in `next_field` order instead of using declaration order and `member(m)`. After the last key, they visit ordinary unskipped built members that no key named, in declaration order. They call `absent_field(m, facts)` before reading each such member.
6. r[std-serde.derive.deserialize.keyed-duplicate] When `next_field` names a member that an earlier key of the same record named, derived `deserialize` returns `duplicate_field()`'s error and reads nothing more.
7. r[std-serde.derive.deserialize.keyed-default] For keyed readers, ask `is_absent()` after naming a member or offering it through `absent_field`, instead of after `member(m)`. An absent defaulted member then takes its declared default.
8. r[std-serde.derive.deserialize.unskipped-default] After `member(m)`, derived deserialization asks `is_absent()` for an unskipped defaulted member, using its declared default instead of `deserialize` when absent.
9. r[std-serde.derive.omitted] A member omitted with `= pass` is not written. Reading fills it with its declared default, as [`annot.omit.default`](../lang/14-annotations.md#r-annot.omit.default) states.
10. r[std-serde.derive.shared] Shared constructor data is not a member, so it is neither written nor read.

```text complete std/serde/derived-implementations/serde-derive-call-order.hd
use std.encoding.{Serialize, Deserialize}
use std.meta.Structure

struct Cache:
    hits: i64

struct Session:
    pub user: string
    token: string
    cache: Cache = Cache { hits: 0 }

impl Serialize for Session by Structure:
    cache = pass

impl Deserialize for Session by Structure:
    cache = pass
```

> **Note.** The two blocks above leave `cache` out of every format. Their
> member lines agree, so they get no
> [`derivation-line-drift`](../lang/14-annotations.md#r-annot.line.drift.lint)
> warning.

### Member Names

A member's **wire name** is its name in a document format.
The following field uses the key `total`.

```hd complete
use std.encoding.{Serialize, rename}

@derive(Serialize)
struct Bill:
    @rename("total")
    total_cents: i64
```

1. r[std-serde.rename.fact] `std.encoding` exports the field fact `Rename` with the public field `name: string`.
2. r[std-serde.rename.constructor] `rename(name: string) -> Rename` constructs a fact with that name.
3. r[std-serde.member-name.precedence] A member's wire name uses its `Rename.name` first, its container's `RenameAll` style second, and its source name otherwise. Only named members that supply their own keys participate in the [static duplicate check](../lang/14-annotations.md#r-annot.serde.unique-wire-name). This excludes omitted, skipped, flattened and rest members. A name known only at run time keeps the format's run-time duplicate check.
4. r[std-serde.rename.metadata] `Member.name` retains the source member name, and document formats read `Rename` from `Member.facts`.

5. r[std-serde.member-name.helper.local-ref] `member_name(member: &Member, container: Facts) -> string` returns that member's wire name.
6. r[std-serde.member-name.formats] Standard serializers and deserializers use `member_name` for document or capture-group names.
7. r[std-serde.rename-all.styles] `RenameCase` is an `Eq` and `Debug` enum with the eight style variants in the table.
8. r[std-serde.rename-all.fact] `RenameAll` is a data-type and enum fact with the public field `style: RenameCase`.
9. r[std-serde.rename-all.constructor] `rename_all(style: RenameCase) -> RenameAll` constructs the fact.
10. r[std-serde.rename-all.conversion] Style conversion follows the table, applying ASCII case changes to a member's written name.
11. r[std-serde.rename-all.container] A standard format's container facts are the current record's or enum's per-derivation facts supplied to `begin_variant`.
12. r[std-serde.rename-all.map-key-values] A `RenameAll` style does not change a map key's scalar value or text.

| `RenameCase` variant | Style | Conversion | `order_id` becomes |
| --- | --- | --- | --- |
| `Lowercase` | `lowercase` | Keep the name | `order_id` |
| `Uppercase` | `UPPERCASE` | Uppercase ASCII letters | `ORDER_ID` |
| `PascalCase` | `PascalCase` | Remove underscores and uppercase each word's first character in ASCII | `OrderId` |
| `CamelCase` | `camelCase` | PascalCase, then lowercase its first character in ASCII | `orderId` |
| `SnakeCase` | `snake_case` | Keep the name | `order_id` |
| `ScreamingSnakeCase` | `SCREAMING_SNAKE_CASE` | Uppercase ASCII letters | `ORDER_ID` |
| `KebabCase` | `kebab-case` | Replace underscores with hyphens | `order-id` |
| `ScreamingKebabCase` | `SCREAMING-KEBAB-CASE` | Uppercase ASCII letters and replace underscores with hyphens | `ORDER-ID` |

For example, `@rename_all(.CamelCase)` on `OrderPaid` gives the member
`order_id` the wire name `orderId`; a field's explicit `@rename` wins.

> **Why.** Document names belong to the serialization view; preserving the
> source name lets other adapters, such as environment readers, name fields
> independently.

### Enum Names And Tagging

An enum's `EnumTagging` fact selects how a document format represents its
variants. With no fact, the format keeps its ordinary externally tagged form.

```hd complete
use std.encoding.{Serialize, tag}

@derive(Serialize)
@tag("kind")
enum Event:
    Start
    Stop
```

1. r[std-serde.rename.variant-fact] `Rename` is also a variant fact. A variant's wire name uses `Rename.name` first, the enum's `RenameAll` style second, and its source name otherwise. A style converts a PascalCase variant at ASCII word boundaries as shown in the table.
2. r[std-serde.rename.variant-helper] `variant_name(variant: &VariantInfo, container: Facts) -> string` returns the variant's wire name without changing `VariantInfo.name`.
3. r[std-serde.enum-tagging.fact] `EnumTagging` is an enum fact with variants `Internal(tag: string)`, `Adjacent(tag: string, content: string)`, and `Untagged`.
4. r[std-serde.enum-tagging.constructors] `tag(tag: string, content: string? = .None) -> EnumTagging` gives `Internal(tag)` when `content` is absent and `Adjacent(tag, content)` when it is present; `untagged() -> EnumTagging` gives `Untagged`.
5. r[std-serde.enum-tagging.static-names] A tagging fact is written with `tag`, `untagged`, or an `EnumTagging` variant directly. A written `tag` or `content` argument and an internal-form member `Rename.name` are string literals. Another computed tagging fact or name is an error at that expression. Error: `enum-tag-name-not-static`.
6. r[std-serde.enum-tagging.declaration-fact] Serialization and deserialization read tagging only from enum declaration facts after the no-trait metadata block. A direct `EnumTagging` value in a `Serialize` or `Deserialize` derivation's `Self` facts is an error at that value. A per-trait `Self = [...]` replacement removing declaration tagging is an error at the replacement. Error: `enum-tagging-not-on-declaration`.
7. r[std-serde.enum-tagging.computed-list] Tagging hidden in a computed fact list is unchecked and has unspecified behavior. This applies to no-trait metadata blocks and to `Serialize` and `Deserialize` derivation blocks.
8. r[std-serde.enum-tagging.adjacent-distinct] An adjacent form's tag and content names differ. Equal names are an error at `content`. Error: `enum-tag-name-conflict`.
9. r[std-serde.enum-tagging.internal-shapes] Internal tagging accepts a unit, named-record, or mixed named-and-positional record variant, and a newtype variant whose payload is a struct or `Map[string, V]`. A tuple variant, or a newtype over a scalar, list, tuple, non-string-key map, or unresolved generic, is an error at the variant or payload type. Error: `invalid-internal-tagged-variant`.
10. r[std-serde.enum-tagging.internal-name-conflict] An internal tag differs from every statically known member wire name. A collision is an error at the member. Error: `enum-tag-name-conflict`.
11. r[std-serde.enum-tagging.view-name-conflict] A directly written per-trait `RenameAll` that changes an effective payload-member wire name makes that name differ from the declaration tagging's tag and adjacent content names. A collision is an error at that per-trait fact. Error: `enum-tag-name-conflict`.
12. r[std-serde.enum-tagging.view-rename-all-static] On an enum with declaration tagging, a directly written per-trait `RenameAll.style` names a `RenameCase` variant directly. A computed style is an error at the style expression. Error: `enum-tag-name-not-static`.
13. r[std-serde.enum-tagging.internal-all-variants] Internal-shape and name checks cover every declared variant, whether or not a program constructs or reads it.
14. r[std-serde.enum-tagging.untagged-order] Derived untagged deserialization tries variants in declaration order. Before each attempt the reader saves a checkpoint with `mark()`. On failure, `reset(saved)` restores the position, frames and path before the next attempt. The first successful candidate wins and calls `release(saved)`. Nested attempts resolve their marks in reverse order.
15. r[std-serde.enum-tagging.untagged-failure] When no untagged candidate succeeds, deserialization returns one `invalid("variant")` error at the enum's original input position. It does not select or aggregate a candidate error.

| Variant source | `Lowercase` | `Uppercase` | `PascalCase` | `CamelCase` | `SnakeCase` | `ScreamingSnakeCase` | `KebabCase` | `ScreamingKebabCase` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `UnitValue` | `unitvalue` | `UNITVALUE` | `UnitValue` | `unitValue` | `unit_value` | `UNIT_VALUE` | `unit-value` | `UNIT-VALUE` |

> **Why.** Static checks remove the internally tagged forms whose JSON
> representation would otherwise be ambiguous or fail only for a reached
> variant. Copying an ordinary generic deserializer value gives retry a
> format-neutral checkpoint without adding a public protocol.

### Inline Members

`flatten()` puts an inner object's entries in its outer record;
`rest()` gathers the keys that named members did not claim.
A record may declare `extra: Map[string, string]` with `@rest()`,
and an embedded `inner: Inner` with `@flatten()`.

```hd complete
use std.encoding.{Serialize, flatten}

@derive(Serialize)
struct Inner:
    name: string

@derive(Serialize)
struct Record:
    @flatten()
    inner: Inner
```

1. r[std-serde.flatten.fact] `std.encoding` declares the field fact `Flatten` and its constructor `flatten() -> Flatten`.
2. r[std-serde.flatten.object] A flattened member writes its object's entries directly into the containing record, without the member's own wire name.
3. r[std-serde.flatten.read] Reading a flattened record claims its named keys from the containing record's remaining entries.
4. r[std-serde.flatten.map] A flattened map reads the remaining entries without claiming their names, allowing later flattened records to read them as serde does.
5. r[std-serde.flatten.enum-forms] A flattened enum keeps its external, internal, adjacent, or untagged representation, with its outer object inlined.
6. r[std-serde.flatten.enum-unit] A flattened externally tagged unit variant writes one entry whose key is the variant name and whose value is null.
7. r[std-serde.flatten.null] A flattened null writes no entries.
8. r[std-serde.flatten.optional] Reading a flattened optional attempts its payload and returns `None` if that attempt fails, as serde does.
9. r[std-serde.flatten.scalar-error] Flattening a non-null scalar or a list fails through the format's invalid-value error.
10. r[std-serde.rest.fact] `std.encoding` declares the field fact `Rest` and its constructor `rest() -> Rest` for a map member.
11. r[std-serde.rest.read] Reading gathers unknown keys during the same record visit, then reads flattened members before the rest map takes remaining entries.
12. r[std-serde.rest.write] Writing emits the rest map's entries after all named and flattened members, regardless of declaration order.
13. r[std-serde.inline.protocol] `Deserializer.prepare_fields(members, facts)` prepares a record directory once; its default succeeds without reading.
14. r[std-serde.inline.read-hook] `Deserializer.inline_field[F](rest: bool)` reads an inline member from retained entries; its default returns `invalid("inline object")`.
15. r[std-serde.inline.optional-hook] `Deserialize.deserialize_inline` defaults to `deserialize`; the optional implementation attempts its payload and converts a failure to `None`.
16. r[std-serde.inline.writer-error] `Serializer.invalid(message)` returns the writer's error; its default panics with that message and category `explicit-panic`.
17. r[std-serde.inline.flatten-error-hook] `Serializer.invalid_flatten()` returns the format's flatten error; its default calls `invalid("can only flatten structs and maps")`.
18. r[std-serde.inline.duplicate-key-hook] `Serializer.duplicate_key(key)` returns the format's collision error; its default calls `invalid("a unique object key")`.
19. r[std-serde.inline.shape-hook] `Serialize.inline_shape[W < Serializer](variant: usize?) -> InlineShape?` defaults to `None`; a derived implementation describes its static accepted keys.
20. r[std-serde.inline.fields-hook] `Serialize.inline_fields[W < Serializer](variant: usize?) -> InlineFields` supplies static names and flattened child factories; the default supplies neither.
21. r[std-serde.inline.shape-identity] `InlineShape` identifies an instantiated type and optional variant, and supplies its field factory; `InlineFactory` maps an optional variant to an optional shape.
22. r[std-serde.inline.key-hook] `Serializer.inline_keys(factory, variant)` returns optional reserved keys, caching each reached type and variant for that writer; its default returns `Ok(None)`.
23. r[std-serde.inline.path-enter] `Serializer.enter_inline(member, inherit)` opens an opaque source-member path scope, inheriting the previous scope only when `inherit` is `true`.
24. r[std-serde.inline.path-leave] `Serializer.leave_inline()` closes that scope after serialization and completion checks, including on error; the default path hooks do nothing.
25. r[std-serde.inline.key-delegation] Optional and reference `Serialize` implementations delegate `inline_shape` to their payload type.
26. r[std-serde.inline.key-demand] `Serializer.needs_inline_keys()` defaults to false; a format requesting static key reservations returns true, allowing the concrete serializer to construct its factory lazily.


> **Why.** The field facts use ordinary member callbacks, leaving
> variadic `Walker.rest` unchanged. The reference is
> [serde flatten](https://serde.rs/attr-flatten.html).
> The hd empty tuple remains a list, so flattening it fails;
> an empty struct is an empty object.


### Scalar Forms

`unix_seconds()` selects an integer representation for a timestamp in
one serde derivation, leaving its ordinary text representation unchanged.
Use a newtype for a different type-level representation.

```hd complete
use std.encoding.{Serialize, unix_seconds}
use std.time.Timestamp

@derive(Serialize)
struct LogEntry:
    @unix_seconds()
    at: Timestamp
```

1. r[std-serde.scalar.unix-seconds] `std.encoding` declares the typed timestamp field fact `UnixSeconds`, constructed by `unix_seconds() -> UnixSeconds`.
2. r[std-serde.scalar.write] The fact writes signed Unix seconds, rounding milliseconds to the nearest integer with halfway values away from zero.
3. r[std-serde.scalar.read] Reading requires an `i64` second count whose product with 1000 fits the timestamp's millisecond representation.
4. r[std-serde.scalar.read-error] An out-of-range second count returns the reader's invalid-value error with expected type `"Unix seconds"`.
5. r[std-serde.scalar.local] The fact affects only fields visible to the `Serialize` or `Deserialize` derivation that carries it.
6. r[std-serde.scalar.optional] On an optional timestamp the fact applies to a present payload; an absent payload keeps the ordinary optional representation.
7. r[std-serde.scalar.write-hook] `Serialize.serialize_field(out, facts)` defaults to `serialize(out)`; the derived writer calls it for a member carrying derivation facts.
8. r[std-serde.scalar.read-hook] `Deserialize.deserialize_field(input, facts)` defaults to `deserialize(input)`; the derived reader calls it for a member carrying derivation facts.

> **Why.** Field hooks preserve borrowed-value serialization without
> requiring runtime type identity for every serializable value.
> Integer rounding follows
> [serde_with TimestampSeconds](https://docs.rs/serde_with/latest/serde_with/struct.TimestampSeconds.html).


## Map Keys

`MapKey` converts a map key to and from a format-neutral scalar:

```text complete std/serde/map-keys/serde-map-key-round-trip.hd
use std.encoding.{MapKey, MapKeyValue}

struct Language:
    code: string

impl MapKey for Language:
    fn to_key(&self) -> MapKeyValue: MapKeyValue.Text(self.code)
    fn from_key(value: MapKeyValue) -> Language?:
        match value:
            .Text(code) => .Some(Language { code: code })
            _ => .None
```

1. r[std-serde.map-key.value] `MapKeyValue` is the public enum `Bool(bool)`, `Int(i64)`, `Uint(u64)`, and `Text(string)`.
2. r[std-serde.map-key.trait] `MapKey` declares `to_key(&self) -> MapKeyValue` and `from_key(value: MapKeyValue) -> Self?`.
3. r[std-serde.map-key.format-neutral] A serializer receives the scalar from `to_key`, and a deserializer gives `from_key` the scalar it read.
4. r[std-serde.map-key.writer-default] `Serializer.map_key` defaults to `key` with the scalar's canonical text.
5. r[std-serde.map-key.reader-default] `Deserializer.next_map_key` defaults to wrapping `next_key`'s text in `MapKeyValue.Text`.
6. r[std-serde.map-key.builtins] `string`, every integer type, `char`, and `bool` implement `MapKey` with their matching scalar kind.
7. r[std-serde.map-key.user-text] A user implementation uses `Text` for its public text representation and accepts that representation from `Text`.
8. r[std-serde.map-key.derive-template] `std.encoding` declares the template of `MapKey`, which `@derive(MapKey)` instantiates.
9. r[std-serde.map-key.derive-shapes] Derived `MapKey` accepts a payload-free enum or an empty struct and uses the selected variant or struct name as `Text`.
10. r[std-serde.map-key.derive-payload-reject] Derived `MapKey` rejects an enum variant or struct that has a member.
11. r[std-serde.map-key.no-standard-impl] Floats, lists, and other user data types have no standard `MapKey` implementation.

> **Why.** The scalar enum gives a binary format native integer and boolean
> keys without adding one key-writer protocol per format.

### Absent Optional Members

The typed `SkipNone` fact omits an optional member only when it is absent.
For example, `.None` omits the `note` key below.

```hd complete
use std.encoding.{Serialize, skip_none}

@derive(Serialize)
struct Entry:
    @skip_none()
    note: string?
```

1. r[std-serde.skip-none.fact.phantom] `std.encoding` exports the member-typed field fact `SkipNone[F]` for the field type `F`. It has no value field; `F` records only which member type the fact may annotate.
2. r[std-serde.skip-none.constructor] `skip_none[T]() -> SkipNone[T?]` constructs the fact for an optional field, checked by [`annot.typed-fact.check`](../lang/14-annotations.md#r-annot.typed-fact.check).
3. r[std-serde.skip-none.absence.default] `Serialize` declares `is_absent(&self) -> bool`, whose default body returns `false`.
4. r[std-serde.skip-none.absence.optional] The standard `Serialize` implementation for `T?` overrides `is_absent` to return `true` exactly for `.None`.
5. r[std-serde.skip-none.named-omit.v2] Derived serialization omits a named member with a `SkipNone[F]` fact when statically dispatched `Serialize.is_absent()` returns `true`. It calls neither the value's serializer nor the format's `member`.
6. r[std-serde.skip-none.present] A marked `.Some(value)` is written normally, including `.Some(.None)` as a present member whose value is null.
7. r[std-serde.skip-none.read] `SkipNone` does not change deserialization, so absent keys follow the ordinary optional and declared-default rules.
8. r[std-serde.skip-none.ordinary] An unmarked optional member still writes `.None` as null.
9. r[std-serde.skip-none.positional-error] A positional enum payload member with a known `SkipNone` fact is an error under a derived `Serialize`. Error: `member-not-derivable`.

> **Why.** The fact is data-free, and the member's already-required
> `Serialize` implementation answers the absence query before the format sees
> the member. Every serializer receives the same view without an indirect
> predicate call or confusion between a present null and an absent optional.

> **Why.** A named member's key identifies which optional value is absent.
> A positional payload has no key, so omitting a value would make every
> later position ambiguous to a reader.

### Skipped Members

The `Skip` field fact omits a member from its serde view.
The cache below stays out of documents.

```hd complete
use std.encoding.{Serialize, skip}

@derive(Serialize)
struct Item:
    name: string
    @skip()
    cached: usize = 0
```

1. r[std-serde.skip.fact] `std.encoding` exports the field fact `Skip` with no fields.
2. r[std-serde.skip.constructor] `skip() -> Skip` constructs the fact.
3. r[std-serde.skip.write] Derived serialization omits a member with `Skip` without calling its serializer or the format's `member` method for it.
4. r[std-serde.skip.named-read-default] Derived deserialization fills a skipped named member from its declared default without positioning or decoding its input, even when a key is present.
5. r[std-serde.skip.positional-read-default] Derived deserialization fills a skipped positional payload member with `T::default()`, where `T` is that member's type, without positioning or decoding its input.
6. r[std-serde.skip.impl-fact] The walker of derived serialization and the source of derived deserialization carry `skips::[Skip]()`. So [`annot.impl-fact.skips`](../lang/14-annotations.md#r-annot.impl-fact.skips) omits a member whose known facts hold `Skip`.
7. r[std-serde.skip.no-bound] A skipped field's type need not implement `Serialize` or `Deserialize`.
8. r[std-serde.skip.named-no-default] Under a derived `Deserialize`, a skipped named member without a declared default is an error at the opt-in. Error: `omitted-member-without-default`.
9. r[std-serde.skip.positional-no-default] Under a derived `Deserialize`, a skipped positional payload member whose type does not implement `Default` is an error at the opt-in. The diagnostic hint names the required `Default` implementation. Error: `omitted-member-without-default`.
10. r[std-serde.skip.named-unknown-fact] A `Skip` that only an opaque fact list or a spread attaches to a named member is read when the program runs. The member keeps both bounds, and reading it without a declared default returns a deserializer error naming the member.
11. r[std-serde.skip.positional-opaque-error] Derived `Serialize` and `Deserialize` reject positional payload members with an opaque fact list or spread. The compiler cannot determine whether they contain a shape-changing `Skip` or `SkipNone`. Error: `member-not-derivable`.
12. r[std-serde.skip.positional-form] A known `Skip` excludes the positional member when counting members to select unit, newtype or tuple form. It also excludes that member from a tuple's `len`.

> **Why.** A skipped member is never written or read, so its type owes
> serde nothing. Saying so on the walker and source keeps the rule in
> library code.

### Regular Walks

A format can write a value directly when it knows the walk ahead of time.
`Serialize.regular()` says so for a type:

```text mixed std/serde/map-keys/serde-regular-answers-per-type.hd
use std.encoding.json.encode

@derive(Serialize)
struct Point:
    x: i32
    y: i32

_ := encode(Point { x: 1, y: 2 })   # Point::regular() is true: TextWriter alone writes it
```

1. r[std-serde.regular] `Serialize` declares `regular() -> bool`, `false` by default. It is `true` only when every value of the type makes a **regular walk**.
2. r[std-serde.regular.walk] A regular walk writes one value. Each map or member value follows a key unique within its object. Each end follows its begin.
3. r[std-serde.regular.std.total-values] The scalars, `Json`, `Duration`, `Timestamp`, and `Date` answer `true`. `T?`, the references, `List[T]`, and `Set[T]` answer `T::regular()`.
4. r[std-serde.regular.std.pairs] `Result[T, E]` answers `T::regular() && E::regular()`. `Map[K, V]` answers `K::distinct() && V::regular()`.
5. r[std-serde.regular.derive] A derived implementation answers `true` when the type and its variants have no facts and every walked member type is regular. Each walked member may carry only a single `Rename` or no facts. The effective keys must be distinct within each record or named variant.
6. r[std-serde.regular.distinct] `MapKey` declares `distinct() -> bool`, `false` by default: whether two different keys always give different scalars. The standard and derived implementations answer `true`.
7. r[std-serde.regular.instant-range] `Instant` answers `false` because its millisecond serialization can return a range error.
8. r[std-serde.regular.recursive] A recursive type asks its own `regular()` again; that call is `true` by [`annot.bound.recursive.flag`](../lang/14-annotations.md#r-annot.bound.recursive.flag).

> **Why.** A rename can change a key without affecting the structure of
> the walk. If computed keys collide, the format still needs its checking
> writer to report the duplicate.

## Parsed Text Leaves

`read_parsed` implements a text-shaped `Deserialize` leaf using its existing
`Parse` implementation, as a visitor using Serde's `FromStr` pattern does.
A handwritten leaf can delegate to `read_parsed` inside `deserialize`.

```hd complete
use std.encoding.{Deserializer, read_parsed}

fn port[R < Deserializer](input: &mut R) -> Result[u16, R::Error]:
    read_parsed(input, "Port")
```

1. r[std-serde.read-parsed.decl] `std.encoding` exports `read_parsed[T < Parse, R < Deserializer](input: &mut R, expected: string) -> Result[T, R::Error]`.
2. r[std-serde.read-parsed.text] It reads exactly one text value through `input.text(expected)` and calls `T::parse` once on that text.
3. r[std-serde.read-parsed.success] A successful parse returns its value unchanged.
4. r[std-serde.read-parsed.failure] A failed parse returns `input.invalid(expected)`; a failed text read propagates its original reader error.
5. r[std-serde.read-parsed.format] The helper introduces no numeric or other scalar representation; the caller retains an independent `Serialize` implementation.

> **Why.** Text leaves need no extra derivation or format-specific parser.
> The existing deserializer retains its error type and input position.

## Standard Implementations

`std.encoding` implements both traits for these types:

| Rule | Type | `serialize` writes | `deserialize` reads, with `expected` |
| --- | --- | --- | --- |
| r[std-serde.std.bool] Boolean | `bool` | `bool` | `bool`, `"bool"` |
| r[std-serde.std.text] String | `string` | `text` | `text`, `"string"` |
| r[std-serde.std.char] Character | `char` | `text` of that one character | `text` of exactly one character, `"char"` |
| r[std-serde.std.signed] Signed integers | `i8`, `i16`, `i32`, and `i64` | `int` | `int` within the type's range, the type's name |
| r[std-serde.std.unsigned] Unsigned integers | `u8`, `u16`, `u32`, `u64`, and `usize` | `uint` | `uint` within the type's range, the type's name |
| r[std-serde.std.float] Floats | `f32` and `f64` | `float` of the value as an `f64` | `float`, the type's name |
| r[std-serde.std.optional] Optional | `T?`, where `T` implements the trait | `null` for `.None`, and the payload for `.Some` | `.None` when `is_null` is `true`, and `.Some` of what `T` reads otherwise |
| r[std-serde.std.result] Result | `Result[T, E]`, where `T` and `E` implement the trait | a newtype variant named `Ok` with the `T` payload, or one named `Err` with the `E` payload | the corresponding newtype variant and direct payload |
| r[std-serde.std.list] List | `List[T]`, where `T` implements the trait | a list of the items, in order | a list, item by item |
| r[std-serde.std.map-key-entries] Map | `Map[K, V]`, where `K` implements `Eq`, `Hash`, and `MapKey`, and `V` implements the trait | a map of the scalar-keyed entries, in the map's [iteration order](../lang/04-type-system.md#r-types.map.order.deterministic) | a map, entry by entry, in its order |
| r[std-serde.std.set-elements] Set | `Set[T]`, where `T` implements the trait | a list of the elements, in the set's [iteration order](collections.md#r-std-collections.set.iter) | a list, element by element; a repeated element keeps one entry |
| r[std-serde.std.tuple] Tuple | a tuple type whose members implement the trait | a list of the members, in order | a list with one item per member, in order |
| r[std-serde.std.counted-reference] Counted reference | `*T` and `*mut T`, where `T` implements the trait | what `T` writes for the value the reference refers to | a new object that holds what `T` reads |

1. r[std-serde.std.range] A value that its scalar call reads but the type cannot hold is the reader's `invalid(expected)` error. That is an integer outside the type's range, a `char` text of another length, or an `f32` past its finite range. The range of `usize` is the target's, by [`types.usize.width`](../lang/04-type-system.md#r-types.usize.width), so on the Wasm32 target it is that of `u32`.
2. r[std-serde.std.float-read] An `f32` reads the nearest `f32` to the `f64` it reads.
3. r[std-serde.std.tuple-length] A tuple reads exactly one list item per member. Too few items or any remaining items give the reader's `invalid(expected)` error. JSON reports it at the list path or the first extra item's path.
4. r[std-serde.std.tuple-rest] A rest element is one member of type `List[T]`, by [`annot.walk.rest.default`](../lang/14-annotations.md#r-annot.walk.rest.default). So `(i32, List[i32]...)` writes `[1, [2, 3]]`, a list whose last item is the rest list.
5. r[std-serde.std.map-key-bound] A `Map[K, V]` implements a serde trait only when `K` implements `Eq`, `Hash`, and `MapKey` and `V` implements that serde trait.
6. r[std-serde.std.local-reference] `&T` and `&mut T` implement `Serialize` when `T` does, and write what `T` writes for the value they refer to. They do not implement `Deserialize`, since reading makes a new object, which only a counted reference refers to.
7. r[std-serde.std.reference.static] The reference implementations bound `T` by `'static`, since reading one keeps the value in a new object ([Generic Locality](../lang/13-values-and-references.md#generic-locality)).
8. r[std-serde.std.map-key-missing] Using a map key without `MapKey` where a serde trait is required is an error. Error: `unsatisfied-trait-bound`.

```text mixed std/serde/standard-implementations/serde-map-key-not-implemented.hd
use std.encoding.Serialize

@derive(Eq, Hash)
struct Point:
    x: i32
    y: i32

fn send[T < Serialize](value: T) -> void:
    pass

fn send_points(points: Map[Point, i32]) -> void:
    send(points)  # error: unsatisfied-trait-bound
```

> **Note.** `T??` loses a layer: `.Some(.None)` writes `null`, which reads
> back as `.None`.

> **Why.** A format decides whether a key scalar is native or text. The
> key type owns the conversion, so every format sees the same value.

See also: [Serialization](../lang/14-annotations.md#serialization), [Typed JSON](json.md#typed-json), [Time](time.md#serialization), [Boundary Encoding](../lang/10-modules.md#boundary-encoding).
