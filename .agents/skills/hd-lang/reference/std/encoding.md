# Module `std.encoding`

Data formats: JSON, hex, base64, and the serialization traits they build on.

std.encoding.json  Read and write JSON text.
std.encoding.hex  Bytes as hexadecimal text, and back.
std.encoding.base64  Bytes as base64 text, and back.
std.encoding.DecodeError  pub enum DecodeError  Why hex or base64 text could not be decoded.
std.encoding.InlineFactory  pub type InlineFactory = fn(usize?) -> (InlineShape?)  Makes the key description of a type, or of one of its variants, for a format that checks flattened keys; for format authors.
std.encoding.InlineFields  pub struct InlineFields  The key names a flattened type contributes to its parent object, and the descriptions of its own flattened parts; for format authors.
std.encoding.InlineShape  pub struct InlineShape  A static description of the keys a derived type can write, used by formats to catch duplicate keys; for format authors.
std.encoding.Flatten  pub struct Flatten  The attribute value `@flatten()` makes: write the fields of a nested record or map directly inside its parent.
std.encoding.flatten  pub fn flatten() -> Flatten  Writes the entries of a nested struct or map directly inside the containing object, with no key of their own: write `@flatten()` above the field.
std.encoding.Rest  pub struct Rest  The attribute value `@rest()` makes: collect the keys no field claims into this map field.
std.encoding.rest  pub fn rest() -> Rest  Marks a map field that receives every key the other fields do not name, and writes them back out: write `@rest()` above the field.
std.encoding.UnixSeconds  pub struct UnixSeconds  The attribute value `@unix_seconds()` makes: write a timestamp field as whole seconds since 1970.
std.encoding.unix_seconds  pub fn unix_seconds() -> UnixSeconds  Writes a `Timestamp` field as signed whole Unix seconds, instead of as a date string: write `@unix_seconds()` above the field.
std.encoding.Rename  pub struct Rename  The attribute value `@rename("name")` makes: the name a field or enum variant has in the written form.
std.encoding.rename  pub fn rename(name: string) -> Rename  Names a field or variant in the written form: write `@rename("totalCents")` above the field.
std.encoding.SkipNone  pub struct SkipNone[F]  The attribute value `@skip_none()` makes: leave an optional field out of the output when it is `.None`.
std.encoding.skip_none  pub fn skip_none[T]() -> SkipNone[T?]  Leaves an optional field out of the written form when it is `.None`: write `@skip_none()` above the field.
std.encoding.Skip  pub struct Skip  The attribute value `@skip()` makes: leave a field out of the written form.
std.encoding.skip  pub fn skip() -> Skip  Leaves a field out of the written form, and gives it its default value when reading: write `@skip()` above the field.
std.encoding.RenameCase  pub enum RenameCase  The naming styles `std.encoding.serde.rename_all` can apply: `Lowercase`, `Uppercase`, `PascalCase`, `CamelCase`, `SnakeCase`, `ScreamingSnakeCase`, `KebabCase` and `ScreamingKebabCase`.
std.encoding.RenameAll  pub struct RenameAll  The attribute value `@rename_all(style)` makes: the naming style for all fields, or all variants, of a type.
std.encoding.rename_all  pub fn rename_all(style: RenameCase) -> RenameAll  Sets the naming style of every field of a struct, or every variant of an enum, in the written form: write `@rename_all(.CamelCase)` above the type.
std.encoding.EnumTagging  pub enum EnumTagging  How an enum is written: with its variant name inside the object (`Internal`), next to its payload (`Adjacent`), or not at all (`Untagged`).
std.encoding.tag  pub fn tag(tag: string, content: string? = .None) -> EnumTagging  Writes the variant name under the key `tag`, together with the payload fields: write `@tag("type")` above the enum.
std.encoding.untagged  pub fn untagged() -> EnumTagging  Writes only the payload with no variant name: write `@untagged()` above the enum.
std.encoding.member_name  pub fn member_name(member: &Member, container: Facts) -> string  Returns the name a member has in the written form, applying `std.encoding.rename`, then `std.encoding.rename_all`, then its hd name.
std.encoding.Serialize  pub trait Serialize  A type that can be written by every format, such as JSON.
std.encoding.Deserialize  pub trait Deserialize  A type that can be read by every format, such as JSON.
std.encoding.read_parsed  pub fn read_parsed[T < Parse, R < Deserializer]( input: &mut R, expected: string, ) -> Result[T, R::Error]  Reads a text value and converts it with `T`'s `Parse` implementation; a failed parse becomes the format's error.
std.encoding.MapKeyValue  pub enum MapKeyValue  The kinds of value a format can keep as a map key: a `Bool`, an `Int`, a `Uint` or a `Text`.
std.encoding.MapKey  pub trait MapKey  A type that can be the key of a map in a written document.
std.encoding.Serializer  pub trait Serializer  The writing side of a format.
std.encoding.ValueKind  pub enum ValueKind  The kind of the next value in a document that describes its own contents: `Null`, `Bool`, `Int`, `Uint`, `Float`, `Text`, `List`, `Map` or `Bytes`.
std.encoding.Deserializer  pub trait Deserializer  The reading side of a format.
