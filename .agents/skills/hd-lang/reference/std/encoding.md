# Module `std.encoding`

Data formats: JSON, hex and base64, and the format-neutral serialization opt-in.

## Structs

- `InlineFields`
- `InlineShape`
- `Flatten`: Inlines a member's object entries in its containing record.
- `Rest`: Collects the containing record's remaining keys in a map member.
- `UnixSeconds`: Selects signed whole Unix seconds for a timestamp field.
- `Rename`: A member's or variant's document name, independent of its hd source name.
- `SkipNone`: Omits an optional member when it is None.
- `Skip`: Omits a member from serialization and restores its declared default.
- `RenameAll`: The default naming style for a record's members or an enum's variants and members.

## Enums

- `DecodeError`: Why decoding failed: the kind, and the byte position.
- `RenameCase`: The eight document member-name styles.
- `EnumTagging`: How an enum is represented on a document wire.
- `MapKeyValue`: The scalar kinds a serialization format may preserve for a map key.
- `ValueKind`: The kind of a single value a `Deserializer` offers.

## Traits

- `Serialize`: A type that can write itself to a `Serializer`; the compiler knows it for the boundary rule.
- `Deserialize`: A type that can read itself from a `Deserializer`; the compiler knows it for the boundary rule.
- `MapKey`: A value that a serialization format may use as a map key.
- `Serializer`: The format side of writing: it receives a value's parts, or fails with an error of its own type.
- `Deserializer`: The format side of reading: it offers a value's parts, or fails with an error of its own type.

## Type Aliases

- `InlineFactory`

## Functions

- `flatten`: Marks a field whose object entries are written in its containing record.
- `rest`: Marks a map field that receives keys not claimed by named members.
- `unix_seconds`: A timestamp's scalar representation, scoped to one serde derivation.
- `rename`: Names a member or variant on the document wire.
- `skip_none`: Marks an optional member for omission when absent.
- `skip`: Marks a member as skipped in this serde derivation.
- `rename_all`: Configures the default document member-name style.
- `tag`: Places the variant name under `tag`; `content` selects adjacent form when present.
- `untagged`: Writes only the variant payload and tries variants in declaration order when reading.
- `member_name`: Resolves a wire name: member rename, then container rename_all, then source name.
- `read_parsed`: Reads one text value through an existing Parse implementation.

