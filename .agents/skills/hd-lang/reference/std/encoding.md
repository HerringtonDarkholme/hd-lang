# Module `std.encoding`

Data formats: JSON, hex, base64, and the serialization traits they build on.

Use `std.encoding` to turn data into text and back. `std.encoding.json`
reads and writes JSON. `std.encoding.hex` and `std.encoding.base64` write
bytes as text, for hashes, tokens and binary data inside text formats. A
type takes part in every format by implementing [`Serialize`] and
[`Deserialize`], which you usually get by writing
`@derive(Serialize, Deserialize)` on it. Field attributes such as
`@rename("totalCents")` and `@skip()` shape the written form. To read and
write files, use `std.fs`; to send values over HTTP as JSON, use `std.http`.

Most programs derive [`Serialize`] and [`Deserialize`] for their types and call
`std.encoding.json.decode` and `std.encoding.json.encode`. Use `Base64` and
`hex_encode` for bytes as text.

## Examples

```hd
use std.encoding.base64.Base64
use std.encoding.hex.{hex_decode, hex_encode}
use std.encoding.json.{decode, encode}

bytes := "hi!".to_utf8()
assert_equal(Base64.Standard.encode(&bytes), "aGkh")
assert_equal(hex_encode(&bytes), "686921")
assert_equal(hex_decode("686921"), .Ok(bytes.clone()))

assert_equal(encode(["a", "b"]), .Ok("[\"a\",\"b\"]"))
assert_equal(decode::[List[i32]]("[1, 2]"), .Ok([1, 2]))
```

## Structs

- [`InlineFields`](https://herringtondarkholme.github.io/hd-lang/std/encoding/struct.InlineFields.html): The key names a flattened type contributes to its parent object, and the descriptions of its own flattened parts; for format authors.
- [`InlineShape`](https://herringtondarkholme.github.io/hd-lang/std/encoding/struct.InlineShape.html): A static description of the keys a derived type can write, used by formats to catch duplicate keys; for format authors.
- [`Flatten`](https://herringtondarkholme.github.io/hd-lang/std/encoding/struct.Flatten.html): The attribute value `@flatten()` makes: write the fields of a nested record or map directly inside its parent.
- [`Rest`](https://herringtondarkholme.github.io/hd-lang/std/encoding/struct.Rest.html): The attribute value `@rest()` makes: collect the keys no field claims into this map field.
- [`UnixSeconds`](https://herringtondarkholme.github.io/hd-lang/std/encoding/struct.UnixSeconds.html): The attribute value `@unix_seconds()` makes: write a timestamp field as whole seconds since 1970.
- [`Rename`](https://herringtondarkholme.github.io/hd-lang/std/encoding/struct.Rename.html): The attribute value `@rename("name")` makes: the name a field or enum variant has in the written form.
- [`SkipNone`](https://herringtondarkholme.github.io/hd-lang/std/encoding/struct.SkipNone.html): The attribute value `@skip_none()` makes: leave an optional field out of the output when it is `.None`.
- [`Skip`](https://herringtondarkholme.github.io/hd-lang/std/encoding/struct.Skip.html): The attribute value `@skip()` makes: leave a field out of the written form.
- [`RenameAll`](https://herringtondarkholme.github.io/hd-lang/std/encoding/struct.RenameAll.html): The attribute value `@rename_all(style)` makes: the naming style for all fields, or all variants, of a type.

## Enums

- [`DecodeError`](https://herringtondarkholme.github.io/hd-lang/std/encoding/enum.DecodeError.html): Why hex or base64 text could not be decoded.
- [`RenameCase`](https://herringtondarkholme.github.io/hd-lang/std/encoding/enum.RenameCase.html): The naming styles [`rename_all`] can apply: `Lowercase`, `Uppercase`, `PascalCase`, `CamelCase`, `SnakeCase`, `ScreamingSnakeCase`, `KebabCase` and `ScreamingKebabCase`.
- [`EnumTagging`](https://herringtondarkholme.github.io/hd-lang/std/encoding/enum.EnumTagging.html): How an enum is written: with its variant name inside the object (`Internal`), next to its payload (`Adjacent`), or not at all (`Untagged`).
- [`MapKeyValue`](https://herringtondarkholme.github.io/hd-lang/std/encoding/enum.MapKeyValue.html): The kinds of value a format can keep as a map key: a `Bool`, an `Int`, a `Uint` or a `Text`.
- [`ValueKind`](https://herringtondarkholme.github.io/hd-lang/std/encoding/enum.ValueKind.html): The kind of the next value in a document that describes its own contents: `Null`, `Bool`, `Int`, `Uint`, `Float`, `Text`, `List`, `Map` or `Bytes`.

## Traits

- [`Serialize`](https://herringtondarkholme.github.io/hd-lang/std/encoding/trait.Serialize.html): A type that can be written by every format, such as JSON.
- [`Deserialize`](https://herringtondarkholme.github.io/hd-lang/std/encoding/trait.Deserialize.html): A type that can be read by every format, such as JSON.
- [`MapKey`](https://herringtondarkholme.github.io/hd-lang/std/encoding/trait.MapKey.html): A type that can be the key of a map in a written document.
- [`Serializer`](https://herringtondarkholme.github.io/hd-lang/std/encoding/trait.Serializer.html): The writing side of a format.
- [`Deserializer`](https://herringtondarkholme.github.io/hd-lang/std/encoding/trait.Deserializer.html): The reading side of a format.

## Type Aliases

- [`InlineFactory`](https://herringtondarkholme.github.io/hd-lang/std/encoding/type.InlineFactory.html): Makes the key description of a type, or of one of its variants, for a format that checks flattened keys; for format authors.

## Functions

- [`flatten`](https://herringtondarkholme.github.io/hd-lang/std/encoding/fn.flatten.html): Writes the entries of a nested struct or map directly inside the containing object, with no key of their own: write `@flatten()` above the field.
- [`rest`](https://herringtondarkholme.github.io/hd-lang/std/encoding/fn.rest.html): Marks a map field that receives every key the other fields do not name, and writes them back out: write `@rest()` above the field.
- [`unix_seconds`](https://herringtondarkholme.github.io/hd-lang/std/encoding/fn.unix_seconds.html): Writes a [`Timestamp`] field as signed whole Unix seconds, instead of as a date string: write `@unix_seconds()` above the field.
- [`rename`](https://herringtondarkholme.github.io/hd-lang/std/encoding/fn.rename.html): Names a field or variant in the written form: write `@rename("totalCents")` above the field.
- [`skip_none`](https://herringtondarkholme.github.io/hd-lang/std/encoding/fn.skip_none.html): Leaves an optional field out of the written form when it is `.None`: write `@skip_none()` above the field.
- [`skip`](https://herringtondarkholme.github.io/hd-lang/std/encoding/fn.skip.html): Leaves a field out of the written form, and gives it its default value when reading: write `@skip()` above the field.
- [`rename_all`](https://herringtondarkholme.github.io/hd-lang/std/encoding/fn.rename_all.html): Sets the naming style of every field of a struct, or every variant of an enum, in the written form: write `@rename_all(.CamelCase)` above the type.
- [`tag`](https://herringtondarkholme.github.io/hd-lang/std/encoding/fn.tag.html): Writes the variant name under the key `tag`, together with the payload fields: write `@tag("type")` above the enum.
- [`untagged`](https://herringtondarkholme.github.io/hd-lang/std/encoding/fn.untagged.html): Writes only the payload with no variant name: write `@untagged()` above the enum.
- [`member_name`](https://herringtondarkholme.github.io/hd-lang/std/encoding/fn.member_name.html): Returns the name a member has in the written form, applying [`rename`], then [`rename_all`], then its hd name.
- [`read_parsed`](https://herringtondarkholme.github.io/hd-lang/std/encoding/fn.read_parsed.html): Reads a text value and converts it with `T`'s [`Parse`] implementation; a failed parse becomes the format's error.

Reference: [std.encoding](https://herringtondarkholme.github.io/hd-lang/std/encoding.html)
