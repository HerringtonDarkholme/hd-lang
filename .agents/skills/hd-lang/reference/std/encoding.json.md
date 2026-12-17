# Module `std.encoding.json`

JSON: the untyped `Json` value, its parser and writers, and typed `encode` and `decode`.

## Structs

- [`JsonObject`](#JsonObject): The members of a JSON object, in insertion order.
- [`JsonObjectIter`](#JsonObjectIter): A cursor over the members of a JSON object, in insertion order.
- [`Number`](#Number): A JSON number, exact for 64-bit integers: integers in the `i64` and `u64` ranges are exact, and every other number is an `f64`.
- [`JsonStream`](#JsonStream): The JSON texts of a `Read` source, separated by optional whitespace; `next!` decodes the next one.

## Enums

- [`Json`](#Json): A JSON value: `null`, `Bool`, `Number`, `Text`, `Array`, or `Object`.
- [`JsonError`](#JsonError): The error that `parse` and `decode` return: seven parse errors at a byte position, and four decode errors at a path.
- [`JsonWriteError`](#JsonWriteError): A value that cannot be represented by the JSON writer.
- [`StreamError`](#StreamError): The error of a JSON stream: a read of its source failed, or a value did not decode.

## Functions

- [`parse`](#parse): Reads one JSON text, strictly as RFC 8259 defines it, and returns `.Ok` of the value or `.Err` of the first error.
- [`to_json`](#to_json): The `Json` that `value`'s `serialize` writes, or its first write error.
- [`from_json`](#from_json): The `T` that `T::deserialize` reads from `value`, or the first error it finds.
- [`encode`](#encode): The compact JSON text of `value`, or its first write error.
- [`encode_pretty`](#encode_pretty): The pretty JSON text of `value`, with `indent` spaces per level (two by default), or its first write error.
- [`decode`](#decode): Reads a typed value from JSON text in one pass.
- [`decode_stream`](#decode_stream): Returns the cursor that decodes the JSON texts of `source` one at a time.

<a id="Json"></a>
## `Json`

```hd
pub enum Json:
    Null
    Bool(value: bool)
    Number(value: Number)
    Text(value: string)
    Array(items: List[Json])
    Object(fields: JsonObject)
```

A JSON value: `null`, `Bool`, `Number`, `Text`, `Array`, or `Object`.
See [std-json.value.decl](../../../spec/std/json.md#r-std-json.value.decl).

<a id="Json.pretty"></a>
### `Json.pretty`

```hd
pub fn pretty(&self, indent: usize = 2) -> string
```

The pretty text of the value: each item of an array and each entry of an object on its own line, indented by `indent` spaces for each level of nesting (two by default).
See [std-json.value.pretty.indent-width](../../../spec/std/json.md#r-std-json.value.pretty.indent-width).

<a id="Json.get"></a>
### `Json.get`

```hd
pub fn get(&self, key: string) -> Json?
```

The value of `key` when the value is an `Object` with that key.
See [std-json.value.accessors.get](../../../spec/std/json.md#r-std-json.value.accessors.get).

<a id="Json.at"></a>
### `Json.at`

```hd
pub fn at(&self, index: usize) -> Json?
```

The item at `index` when the value is an `Array` and `index` is from 0 up to its length.
See [std-json.value.accessors.at-index](../../../spec/std/json.md#r-std-json.value.accessors.at-index).

<a id="Json.as_text"></a>
### `Json.as_text`

```hd
pub fn as_text(&self) -> string?
```

The string of a `Text` value.
See [std-json.value.accessors.text](../../../spec/std/json.md#r-std-json.value.accessors.text).

<a id="Json.as_bool"></a>
### `Json.as_bool`

```hd
pub fn as_bool(&self) -> bool?
```

The value of a `Bool`.
See [std-json.value.accessors.bool](../../../spec/std/json.md#r-std-json.value.accessors.bool).

<a id="Json.is_null"></a>
### `Json.is_null`

```hd
pub fn is_null(&self) -> bool
```

`true` exactly for `Null`.
See [std-json.value.accessors.null](../../../spec/std/json.md#r-std-json.value.accessors.null).

<a id="Json.as_i64"></a>
### `Json.as_i64`

```hd
pub fn as_i64(&self) -> i64?
```

The integer of a `Number` that is an integer in the `i64` range; a float, even `1.0`, gives `.None`.
See [std-json.value.accessors.i64](../../../spec/std/json.md#r-std-json.value.accessors.i64).

<a id="Json.as_u64"></a>
### `Json.as_u64`

```hd
pub fn as_u64(&self) -> u64?
```

The integer of a `Number` that is an integer from zero up in the `u64` range; a float gives `.None`.
See [std-json.value.accessors.u64](../../../spec/std/json.md#r-std-json.value.accessors.u64).

<a id="Json.as_f64"></a>
### `Json.as_f64`

```hd
pub fn as_f64(&self) -> f64?
```

The `f64` of any `Number`, an integer converted to the nearest `f64`.
See [std-json.value.accessors.f64](../../../spec/std/json.md#r-std-json.value.accessors.f64).

<a id="Json.pointer"></a>
### `Json.pointer`

```hd
pub fn pointer(&self, path: string) -> Json?
```

The value at the JSON Pointer `path` (RFC 6901), such as `/db/pool/0`, or `.None` when no value is there.
See [std-json.pointer](../../../spec/std/json.md#r-std-json.pointer).

<a id="JsonObject"></a>
## `JsonObject`

```hd
pub struct JsonObject:
    # private fields omitted
```

The members of a JSON object, in insertion order.
See [std-json.object.decl-struct](../../../spec/std/json.md#r-std-json.object.decl-struct).

<a id="JsonObject.new"></a>
### `JsonObject.new`

```hd
pub fn new() -> JsonObject
```

Returns an object with no members.
See [std-json.object.new-value](../../../spec/std/json.md#r-std-json.object.new-value).

<a id="JsonObject.len"></a>
### `JsonObject.len`

```hd
pub fn len(&self) -> usize
```

Returns the number of members.
See [std-json.object.len](../../../spec/std/json.md#r-std-json.object.len).

<a id="JsonObject.is_empty"></a>
### `JsonObject.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

True exactly when the object has no members.
See [std-json.object.len](../../../spec/std/json.md#r-std-json.object.len).

<a id="JsonObject.get"></a>
### `JsonObject.get`

```hd
pub fn get(&self, key: string) -> Json?
```

The value of `key`, or `.None` when the object has no such key.
See [std-json.object.get](../../../spec/std/json.md#r-std-json.object.get).

<a id="JsonObject.contains_key"></a>
### `JsonObject.contains_key`

```hd
pub fn contains_key(&self, key: string) -> bool
```

True exactly when the object has the key.
See [std-json.object.get](../../../spec/std/json.md#r-std-json.object.get).

<a id="JsonObject.set"></a>
### `JsonObject.set`

```hd
pub fn set(&mut self, key: string, value: Json) -> void
```

Sets `key` to `value`. A new key goes last, and an existing key keeps its place.
See [std-json.object.set-ref](../../../spec/std/json.md#r-std-json.object.set-ref).

<a id="JsonObject.remove"></a>
### `JsonObject.remove`

```hd
pub fn remove(&mut self, key: string) -> Json?
```

Removes `key` and returns its value, or `.None` when the object has no such key. The other members keep their order.
See [std-json.object.remove-ref](../../../spec/std/json.md#r-std-json.object.remove-ref).

<a id="JsonObject.keys"></a>
### `JsonObject.keys`

```hd
pub fn keys(&self) -> List[string]
```

The keys, in insertion order.
See [std-json.object.order](../../../spec/std/json.md#r-std-json.object.order).

<a id="JsonObjectIter"></a>
## `JsonObjectIter`

```hd
pub struct JsonObjectIter:
    # private fields omitted
```

A cursor over the members of a JSON object, in insertion order.

<a id="Number"></a>
## `Number`

```hd
pub struct Number:
    # private fields omitted
```

A JSON number, exact for 64-bit integers: integers in the `i64` and `u64` ranges are exact, and every other number is an `f64`.
See [std-json.number.decl-struct](../../../spec/std/json.md#r-std-json.number.decl-struct).

<a id="Number.from_i64"></a>
### `Number.from_i64`

```hd
pub fn from_i64(value: i64) -> Number
```

Returns the integer `value` as a `Number`.
See [std-json.number.constructors.i64](../../../spec/std/json.md#r-std-json.number.constructors.i64).

<a id="Number.from_u64"></a>
### `Number.from_u64`

```hd
pub fn from_u64(value: u64) -> Number
```

Returns the integer `value` as a `Number`.
See [std-json.number.constructors.u64](../../../spec/std/json.md#r-std-json.number.constructors.u64).

<a id="Number.from_f64"></a>
### `Number.from_f64`

```hd
pub fn from_f64(value: f64) -> Number?
```

Returns the float `value` as a `Number`, or `.None` for a NaN or an infinity.
See [std-json.number.constructors.f64](../../../spec/std/json.md#r-std-json.number.constructors.f64).

<a id="Number.as_i64"></a>
### `Number.as_i64`

```hd
pub fn as_i64(&self) -> i64?
```

The integer when it is in the `i64` range, and `.None` for a float.
See [std-json.number.accessors.i64](../../../spec/std/json.md#r-std-json.number.accessors.i64).

<a id="Number.as_u64"></a>
### `Number.as_u64`

```hd
pub fn as_u64(&self) -> u64?
```

The integer when it is from zero up, and `.None` for a negative integer or a float.
See [std-json.number.accessors.u64](../../../spec/std/json.md#r-std-json.number.accessors.u64).

<a id="Number.as_f64"></a>
### `Number.as_f64`

```hd
pub fn as_f64(&self) -> f64?
```

`.Some` of the float, or of the integer converted to the nearest `f64`.
See [std-json.number.accessors.f64](../../../spec/std/json.md#r-std-json.number.accessors.f64).

<a id="JsonError"></a>
## `JsonError`

```hd
pub enum JsonError:
    UnexpectedEnd(position: usize)
    UnexpectedCharacter(position: usize)
    InvalidEscape(position: usize)
    LoneSurrogate(position: usize)
    ControlCharacter(position: usize)
    NumberOutOfRange(position: usize)
    NestingTooDeep(position: usize)
    WrongType(path: string, expected: string)
    MissingField(path: string)
    DuplicateField(path: string)
    UnknownVariant(path: string, name: string)
```

The error that `parse` and `decode` return: seven parse errors at a byte position, and four decode errors at a path.
See [std-json.error.variants.v2](../../../spec/std/json.md#r-std-json.error.variants.v2).

<a id="JsonWriteError"></a>
## `JsonWriteError`

```hd
pub enum JsonWriteError:
    DuplicateKey(path: string)
    InvalidTaggedPayload(path: string)
    InvalidFlatten(path: string)
    InvalidCall(path: string, expected: string)
```

A value that cannot be represented by the JSON writer.

<a id="parse"></a>
## `parse`

```hd
pub fn parse(text: string) -> Result[Json, JsonError]
```

Reads one JSON text, strictly as RFC 8259 defines it, and returns `.Ok` of the value or `.Err` of the first error.
See [std-json.parse](../../../spec/std/json.md#r-std-json.parse).

<a id="to_json"></a>
## `to_json`

```hd
pub fn to_json[T < Serialize](value: T) -> Result[Json, JsonWriteError]
```

The `Json` that `value`'s `serialize` writes, or its first write error.
See [std-json.to-json.fallible](../../../spec/std/json.md#r-std-json.to-json.fallible).

<a id="from_json"></a>
## `from_json`

```hd
pub fn from_json[T < Deserialize](value: Json) -> Result[T, JsonError]
```

The `T` that `T::deserialize` reads from `value`, or the first error it finds.
See [std-json.from-json](../../../spec/std/json.md#r-std-json.from-json).

<a id="encode"></a>
## `encode`

```hd
pub fn encode[T < Serialize](value: T) -> Result[string, JsonWriteError]
```

The compact JSON text of `value`, or its first write error.
See [std-json.encode.fallible](../../../spec/std/json.md#r-std-json.encode.fallible).

<a id="encode_pretty"></a>
## `encode_pretty`

```hd
pub fn encode_pretty[T < Serialize](value: T, indent: usize = 2) -> Result[string, JsonWriteError]
```

The pretty JSON text of `value`, with `indent` spaces per level (two by default), or its first write error.
See [std-json.encode-pretty.indent-width](../../../spec/std/json.md#r-std-json.encode-pretty.indent-width).

<a id="decode"></a>
## `decode`

```hd
pub fn decode[T < Deserialize](text: string) -> Result[T, JsonError]
```

Reads a typed value from JSON text in one pass.
See [std-json.decode.direct.v2](../../../spec/std/json.md#r-std-json.decode.direct.v2).

<a id="StreamError"></a>
## `StreamError`

```hd
pub enum StreamError:
    Read(error: IoError)
    Json(error: JsonError)
```

The error of a JSON stream: a read of its source failed, or a value did not decode.
See [std-json.stream.error](../../../spec/std/json.md#r-std-json.stream.error).

<a id="decode_stream"></a>
## `decode_stream`

```hd
pub fn decode_stream[R < Read](source: R) -> JsonStream[R]
```

Returns the cursor that decodes the JSON texts of `source` one at a time.
See [std-json.stream.decl](../../../spec/std/json.md#r-std-json.stream.decl).

<a id="JsonStream"></a>
## `JsonStream`

```hd
pub struct JsonStream[R < Read]:
    # private fields omitted
```

The JSON texts of a `Read` source, separated by optional whitespace; `next!` decodes the next one.
See [std-json.stream.decl](../../../spec/std/json.md#r-std-json.stream.decl).

<a id="JsonStream.next"></a>
### `JsonStream.next`

```hd
pub fn next![T < Deserialize](&mut self) -> Result[T, StreamError]?
```

Returns the next value as a `T`, its error, or `.None` at the end of the source or after an error.
See [std-json.stream.next](../../../spec/std/json.md#r-std-json.stream.next).

Reference: [std.encoding.json](spec/std/json.md)
