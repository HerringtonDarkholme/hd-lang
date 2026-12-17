# Module `std.encoding`

Data formats: JSON, hex and base64, and the format-neutral serialization opt-in.

## Structs

- `InlineFields`
- `InlineShape`
- [`Flatten`](spec/std/serde.md): Inlines a member's object entries in its containing record.
- [`Rest`](spec/std/serde.md): Collects the containing record's remaining keys in a map member.
- [`UnixSeconds`](spec/std/serde.md): Selects signed whole Unix seconds for a timestamp field.
- [`Rename`](spec/std/serde.md#r-std-serde.rename.variant-fact): A member's or variant's document name, independent of its hd source name.
- [`SkipNone`](spec/std/serde.md#r-std-serde.skip-none.fact.phantom): Omits an optional member when it is None.
- [`Skip`](spec/std/serde.md#r-std-serde.skip.fact): Omits a member from serialization and restores its declared default.
- [`RenameAll`](spec/std/serde.md#r-std-serde.rename-all.fact): The default naming style for a record's members or an enum's variants and members.

## Enums

- [`DecodeError`](spec/std/encoding.md#r-std-encoding.error.declared): Why decoding failed: the kind, and the byte position.
- [`RenameCase`](spec/std/serde.md#r-std-serde.rename-all.styles): The eight document member-name styles.
- [`EnumTagging`](spec/std/serde.md#r-std-serde.enum-tagging.fact): How an enum is represented on a document wire.
- [`MapKeyValue`](spec/std/serde.md#r-std-serde.map-key.value): The scalar kinds a serialization format may preserve for a map key.
- [`ValueKind`](spec/std/serde.md): The kind of a single value a `Deserializer` offers.

## Traits

- [`Serialize`](spec/std/serde.md): A type that can write itself to a `Serializer`; the compiler knows it for the boundary rule.
- [`Deserialize`](spec/std/serde.md): A type that can read itself from a `Deserializer`; the compiler knows it for the boundary rule.
- [`MapKey`](spec/std/serde.md#r-std-serde.map-key.trait): A value that a serialization format may use as a map key.
- [`Serializer`](spec/std/serde.md): The format side of writing: it receives a value's parts, or fails with an error of its own type.
- [`Deserializer`](spec/std/serde.md): The format side of reading: it offers a value's parts, or fails with an error of its own type.

## Type Aliases

- `InlineFactory`

## Functions

- [`flatten`](spec/std/serde.md#r-std-serde.flatten.fact): Marks a field whose object entries are written in its containing record.
- [`rest`](spec/std/serde.md#r-std-serde.rest.fact): Marks a map field that receives keys not claimed by named members.
- [`unix_seconds`](spec/std/serde.md): A timestamp's scalar representation, scoped to one serde derivation.
- [`rename`](spec/std/serde.md#r-std-serde.rename.variant-fact): Names a member or variant on the document wire.
- [`skip_none`](spec/std/serde.md#r-std-serde.skip-none.constructor): Marks an optional member for omission when absent.
- [`skip`](spec/std/serde.md#r-std-serde.skip.constructor): Marks a member as skipped in this serde derivation.
- [`rename_all`](spec/std/serde.md#r-std-serde.rename-all.constructor): Configures the default document member-name style.
- [`tag`](spec/std/serde.md#r-std-serde.enum-tagging.constructors): Places the variant name under `tag`; `content` selects adjacent form when present.
- [`untagged`](spec/std/serde.md#r-std-serde.enum-tagging.constructors): Writes only the variant payload and tries variants in declaration order when reading.
- [`member_name`](spec/std/serde.md#r-std-serde.member-name.precedence): Resolves a wire name: member rename, then container rename_all, then source name.
- [`read_parsed`](spec/std/serde.md#r-std-serde.read-parsed.decl): Reads one text value through an existing Parse implementation.

