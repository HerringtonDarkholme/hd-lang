# Module `std.encoding`

Data formats: JSON, hex and base64, and the format-neutral serialization opt-in.

## Structs

- [`InlineFields`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#InlineFields)
- [`InlineShape`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#InlineShape)
- [`Flatten`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#Flatten): Inlines a member's object entries in its containing record.
- [`Rest`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#Rest): Collects the containing record's remaining keys in a map member.
- [`UnixSeconds`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#UnixSeconds): Selects signed whole Unix seconds for a timestamp field.
- [`Rename`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#Rename): A member's or variant's document name, independent of its hd source name.
- [`SkipNone`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#SkipNone): Omits an optional member when it is None.
- [`Skip`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#Skip): Omits a member from serialization and restores its declared default.
- [`RenameAll`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#RenameAll): The default naming style for a record's members or an enum's variants and members.

## Enums

- [`DecodeError`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#DecodeError): Why decoding failed: the kind, and the byte position.
- [`RenameCase`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#RenameCase): The eight document member-name styles.
- [`EnumTagging`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#EnumTagging): How an enum is represented on a document wire.
- [`MapKeyValue`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#MapKeyValue): The scalar kinds a serialization format may preserve for a map key.
- [`ValueKind`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#ValueKind): The kind of a single value a `Deserializer` offers.

## Traits

- [`Serialize`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#Serialize): A type that can write itself to a `Serializer`; the compiler knows it for the boundary rule.
- [`Deserialize`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#Deserialize): A type that can read itself from a `Deserializer`; the compiler knows it for the boundary rule.
- [`MapKey`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#MapKey): A value that a serialization format may use as a map key.
- [`Serializer`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#Serializer): The format side of writing: it receives a value's parts, or fails with an error of its own type.
- [`Deserializer`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#Deserializer): The format side of reading: it offers a value's parts, or fails with an error of its own type.

## Type Aliases

- [`InlineFactory`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#InlineFactory)

## Functions

- [`flatten`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#flatten): Marks a field whose object entries are written in its containing record.
- [`rest`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#rest): Marks a map field that receives keys not claimed by named members.
- [`unix_seconds`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#unix_seconds): A timestamp's scalar representation, scoped to one serde derivation.
- [`rename`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#rename): Names a member or variant on the document wire.
- [`skip_none`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#skip_none): Marks an optional member for omission when absent.
- [`skip`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#skip): Marks a member as skipped in this serde derivation.
- [`rename_all`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#rename_all): Configures the default document member-name style.
- [`tag`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#tag): Places the variant name under `tag`; `content` selects adjacent form when present.
- [`untagged`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#untagged): Writes only the variant payload and tries variants in declaration order when reading.
- [`member_name`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#member_name): Resolves a wire name: member rename, then container rename_all, then source name.
- [`read_parsed`](https://herringtondarkholme.github.io/hd-lang/std/encoding.html#read_parsed): Reads one text value through an existing Parse implementation.

Reference: [std.encoding](https://herringtondarkholme.github.io/hd-lang/std/encoding.html)
