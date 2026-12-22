# Module `std.encoding.json`

Read and write JSON text.

## Decoding into a type

Use `std.encoding.json.decode` and `std.encoding.json.encode` when you know the shape of a configuration
file or network message.

- Mark a struct with `@derive(Serialize, Deserialize)`. Lists, maps,
  numbers, strings and options work as they are.
- Call `decode::[T](text)` to read a value of type `T`. A `std.encoding.json.JsonError`
  locates malformed text, a missing field or a value of the wrong type.
- Call `encode(value)` to write JSON text.

## Exploring unknown data

Call `std.encoding.json.parse` to get a `std.encoding.json.Json` value. Inspect it with `get`, `std.encoding.json.Json.at`
or `std.encoding.json.Json.pointer`.

## Files and streams

For a file, pass the text from `std.fs.read_text` to `std.encoding.json.decode`.
Use `std.encoding.json.decode_stream` to read a sequence of values from a file or socket.

## Examples

```hd
use std.encoding.{Deserialize, Serialize}
use std.encoding.json.{JsonError, decode, encode, parse}

@derive(Serialize, Deserialize, Debug, Eq)
struct Server:
    host: string
    port: u16 = 8080

# Typed: the shape you expect becomes a type; a field with a default may be missing.
server := decode::[Server]("{\"host\": \"example.com\"}").unwrap()
assert_equal(server, Server { host: "example.com", port: 8080 })
assert_equal(encode(&server), .Ok("{\"host\":\"example.com\",\"port\":8080}"))

# A missing field or a wrong type is an error that says where.
assert_equal(decode::[Server]("{\"port\": 1}"), .Err(JsonError.MissingField("$.host")))
assert_equal(decode::[Server]("{\"host\": 1}"), .Err(JsonError.WrongType("$.host", "string")))

# Unknown shape: look inside the untyped value.
doc := parse("{\"items\": [{\"id\": 7}]}").unwrap()
assert_equal(doc.pointer("/items/0/id").and_then(fn(id): id.as_i64()), .Some(7))
```

## `JsonObject`

```hd
pub struct JsonObject:
    # private fields omitted
```

The members of a JSON object, in the order they were added.

Use it to build an `Object` value by hand. Setting a key that exists
replaces its value and keeps its place. To read from an object you got from
`std.encoding.json.parse`, `std.encoding.json.Json.get` is shorter.

### Examples

```hd
use std.encoding.json.{Json, JsonObject, Number}

let mut fields = JsonObject::new()
fields.set("id", Json.Number(Number::from_i64(7)))
fields.set("ok", Json.Bool(true))
assert_equal(fields.len(), 2)
assert_equal(Json.Object(fields).to_string(), "{\"id\":7,\"ok\":true}")
```

### `JsonObject.new`

```hd
pub fn new() -> JsonObject
```

Returns an object with no members.

### `JsonObject.len`

```hd
pub fn len(&self) -> usize
```

Returns how many members the object has.

### `JsonObject.is_empty`

```hd
pub fn is_empty(&self) -> bool
```

Tells whether the object has no members.

### `JsonObject.get`

```hd
pub fn get(&self, key: string) -> Json?
```

Returns the value stored under `key`, or `.None` when the object has no
such key.

#### Examples

```hd
use std.encoding.json.{Json, JsonObject}

let mut fields = JsonObject::new()
fields.set("a", Json.Null)
assert_equal(fields.get("a"), .Some(Json.Null))
assert_equal(fields.get("b"), .None)
```

### `JsonObject.contains_key`

```hd
pub fn contains_key(&self, key: string) -> bool
```

Tells whether the object has a member named `key`.

### `JsonObject.set`

```hd
pub fn set(&mut self, key: string, value: Json) -> void
```

Stores `value` under `key`.

A new key goes at the end. An existing key keeps its place and gets the
new value.

#### Examples

```hd
use std.encoding.json.{Json, JsonObject}

let mut fields = JsonObject::new()
fields.set("a", Json.Bool(true))
fields.set("a", Json.Bool(false))
assert_equal(fields.len(), 1)
assert_equal(fields.get("a"), .Some(Json.Bool(false)))
```

### `JsonObject.remove`

```hd
pub fn remove(&mut self, key: string) -> Json?
```

Removes the member named `key` and returns its value, or returns `.None`
when there is none.

The other members keep their order.

#### Examples

```hd
use std.encoding.json.{Json, JsonObject}

let mut fields = JsonObject::new()
fields.set("a", Json.Null)
assert_equal(fields.remove("a"), .Some(Json.Null))
assert_equal(fields.remove("a"), .None)
```

### `JsonObject.keys`

```hd
pub fn keys(&self) -> List[string]
```

Returns the member names in the order they were added.

#### Examples

```hd
use std.encoding.json.{Json, JsonObject}

let mut fields = JsonObject::new()
fields.set("b", Json.Null)
fields.set("a", Json.Null)
assert_equal(&fields.keys(), &["b", "a"])
```

- `impl Iterable[(string, Json)] for JsonObject`
- `impl Eq for JsonObject`
- `impl Debug for JsonObject`

## `JsonObjectIter`

```hd
pub struct JsonObjectIter:
    # private fields omitted
```

A cursor over the members of a JSON object, in insertion order.

- `impl Iterator[(string, Json)] for JsonObjectIter`

## `Number`

```hd
pub struct Number:
    # private fields omitted
```

A JSON number that stays exact for whole numbers up to 64 bits.

Integers in the `i64` or `u64` range keep every digit, which an `f64` would
not for large ids. Every other number is held as an `f64`. Read it with
`as_i64`, `as_u64` or `as_f64`, and build one with `std.encoding.json.Number.from_i64`, `std.encoding.json.Number.from_u64` or
`std.encoding.json.Number.from_f64`.

### Examples

```hd
use std.encoding.json.Number

big := Number::from_u64(18446744073709551615)
assert_equal(big.as_u64(), .Some(18446744073709551615))
assert_equal(big.as_i64(), .None)
```

### `Number.from_i64`

```hd
pub fn from_i64(value: i64) -> Number
```

Returns the integer `value` as a `std.encoding.json.Number`.

### `Number.from_u64`

```hd
pub fn from_u64(value: u64) -> Number
```

Returns the integer `value` as a `std.encoding.json.Number`.

### `Number.from_f64`

```hd
pub fn from_f64(value: f64) -> Number?
```

Returns the float `value` as a `std.encoding.json.Number`, or `.None` for NaN or an
infinity, which JSON cannot write.

#### Examples

```hd
use std.encoding.json.Number

assert(Number::from_f64(1.5).is_some())
assert(Number::from_f64(1.0 / 0.0).is_none())
```

### `Number.as_i64`

```hd
pub fn as_i64(&self) -> i64?
```

Returns the number as an `i64` when it is a whole number in that range, or `.None` for a float or a number out of range.

### `Number.as_u64`

```hd
pub fn as_u64(&self) -> u64?
```

Returns the number as a `u64` when it is a whole number from zero up, or `.None` for a negative number or a float.

### `Number.as_f64`

```hd
pub fn as_f64(&self) -> f64?
```

Returns the number as an `f64`; a whole number is converted to the nearest float.

- `impl Display for Number`
- `impl Debug for Number`
- `impl Eq for Number` (derived)

## `JsonStream`

```hd
pub struct JsonStream[R < Read]:
    # private fields omitted
```

A reader that decodes consecutive JSON values from a source; `std.encoding.json.decode_stream` makes one.

Values may be separated by whitespace or nothing.

### `JsonStream.next`

```hd
pub fn next![T < Deserialize](&mut self) -> Result[T, StreamError]?
```

Decodes the next value as a `T`.

It returns `.None` when the source has no more values. After an error it
returns that error once, and then `.None` for good.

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

A JSON value of any shape: `Null`, `Bool`, `std.encoding.json.Number`, `Text`, `Array` or
`Object`.

Use it when the structure of the JSON is not fixed, or when you build JSON
by hand. When the shape is known, decode into your own struct with `std.encoding.json.decode`
instead. `std.encoding.json.parse` gives a `Json`; look inside with `get`, `std.encoding.json.Json.at`, `std.encoding.json.Json.pointer` and
the `as_` methods, which return `.None` for the wrong kind. Printing it
gives compact JSON text.

### Examples

```hd
use std.encoding.Deserialize
use std.encoding.json.{decode, parse}

text := "{\"name\": \"Ada\", \"tags\": [\"a\", \"b\"], \"age\": 36}"

# Untyped: look inside without declaring a type.
value := parse(text).unwrap()
assert_equal(value.get("name").and_then(fn(name): name.as_text()), .Some("Ada"))
assert_equal(value.get("age").and_then(fn(age): age.as_i64()), .Some(36))
assert_equal(value.get("tags").and_then(fn(tags): tags.at(1)).and_then(fn(tag): tag.as_text()), .Some("b"))
assert_equal(value.get("missing"), .None)

# Typed: the same text into a struct, when the shape is known.
@derive(Deserialize)
struct Person:
    name: string
    age: i32

assert_equal(decode::[Person](text).unwrap().age, 36)
```

### `Json.pretty`

```hd
pub fn pretty(&self, indent: usize = 2) -> string
```

Returns the value as indented, multi-line JSON text for people to read.

Each array item and object member goes on its own line, indented by
`indent` spaces per level (two by default). To print a typed value this
way, use `std.encoding.json.encode_pretty`. Plain `to_string` gives compact text.

#### Examples

```hd
use std.encoding.json.parse

value := parse("{\"a\":[1,2]}").unwrap()
assert_equal(value.pretty(), "{\n  \"a\": [\n    1,\n    2\n  ]\n}")
assert_equal(value.to_string(), "{\"a\":[1,2]}")
```

### `Json.get`

```hd
pub fn get(&self, key: string) -> Json?
```

Returns the member named `key` when the value is an `Object` that has
one, or `.None` otherwise.

Chain calls to go deeper; any step that does not match gives `.None`.

#### Examples

```hd
use std.encoding.json.parse

value := parse("{\"db\": {\"port\": 5432}}").unwrap()
port := value.get("db").and_then(fn(db): db.get("port")).and_then(fn(port): port.as_i64())
assert_equal(port, .Some(5432))
```

### `Json.at`

```hd
pub fn at(&self, index: usize) -> Json?
```

Returns the item at `index` when the value is an `Array` long enough, or
`.None` otherwise.

#### Examples

```hd
use std.encoding.json.parse

value := parse("[10, 20]").unwrap()
assert_equal(value.at(1).and_then(fn(item): item.as_i64()), .Some(20))
assert_equal(value.at(2), .None)
```

### `Json.as_text`

```hd
pub fn as_text(&self) -> string?
```

Returns the string of a `Text` value, or `.None` for any other kind.

### `Json.as_bool`

```hd
pub fn as_bool(&self) -> bool?
```

Returns the value of a `Bool`, or `.None` for any other kind.

### `Json.is_null`

```hd
pub fn is_null(&self) -> bool
```

Tells whether the value is `Null`.

### `Json.as_i64`

```hd
pub fn as_i64(&self) -> i64?
```

Returns a `std.encoding.json.Number` that is a whole number in the `i64` range, or `.None`
otherwise.

A float gives `.None` even when it looks whole, so `1.0` is not an
integer.

#### Examples

```hd
use std.encoding.json.parse

assert_equal(parse("42").unwrap().as_i64(), .Some(42))
assert_equal(parse("1.0").unwrap().as_i64(), .None)
assert_equal(parse("\"42\"").unwrap().as_i64(), .None)
```

### `Json.as_u64`

```hd
pub fn as_u64(&self) -> u64?
```

Returns a `std.encoding.json.Number` that is a whole number from zero up in the `u64` range, or `.None` otherwise.

### `Json.as_f64`

```hd
pub fn as_f64(&self) -> f64?
```

Returns any `std.encoding.json.Number` as an `f64`, or `.None` for another kind.

#### Examples

```hd
use std.encoding.json.parse

assert_equal(parse("2.5").unwrap().as_f64(), .Some(2.5))
assert_equal(parse("3").unwrap().as_f64(), .Some(3.0))
```

### `Json.pointer`

```hd
pub fn pointer(&self, path: string) -> Json?
```

Returns the value at a JSON Pointer such as `/db/pool/0`, or `.None`
when nothing is there.

Each `/`-separated part names an object key or an array index. An empty
path is the whole value.

#### Examples

```hd
use std.encoding.json.parse

value := parse("{\"db\": {\"pool\": [5, 10]}}").unwrap()
assert_equal(value.pointer("/db/pool/1").and_then(fn(size): size.as_i64()), .Some(10))
assert_equal(value.pointer("/db/missing"), .None)
```

- `impl Display for Json`
- `impl Serialize for Json`
- `impl Deserialize for Json`
- `impl Debug for Json` (derived)
- `impl Eq for Json` (derived)

## `JsonError`

```hd
@error
pub enum JsonError:
    @error("unexpected end of text at position $position")
    UnexpectedEnd(position: usize)
    @error("unexpected character at position $position")
    UnexpectedCharacter(position: usize)
    @error("invalid escape at position $position")
    InvalidEscape(position: usize)
    @error("lone surrogate escape at position $position")
    LoneSurrogate(position: usize)
    @error("control character in a string at position $position")
    ControlCharacter(position: usize)
    @error("number out of range at position $position")
    NumberOutOfRange(position: usize)
    @error("nesting too deep at position $position")
    NestingTooDeep(position: usize)
    @error("expected $expected at $path")
    WrongType(path: string, expected: string)
    @error("missing field at $path")
    MissingField(path: string)
    @error("${duplicate_field_message(path)}")
    DuplicateField(path: string)
    @error("unknown variant \"$name\" at $path")
    UnknownVariant(path: string, name: string)
```

Why reading JSON failed.

Malformed text gives a parse error with the byte position: `UnexpectedEnd`,
`UnexpectedCharacter`, `InvalidEscape`, `LoneSurrogate`, `ControlCharacter`,
`NumberOutOfRange` or `NestingTooDeep` (arrays and objects nested deeper
than 128 levels). Text that is valid JSON but does not fit your type gives a
decode error with a path such as `$.users[2].name`: `WrongType`,
`MissingField`, `DuplicateField` or `UnknownVariant`. Printing the error
gives a one-line message.

### Examples

```hd
use std.encoding.json.{JsonError, decode}

assert_equal(decode::[i32]("[1"), .Err(JsonError.UnexpectedEnd(2)))
assert_equal(decode::[i32]("\"x\"").err().unwrap().to_string(), "expected i32 at $")
```

- `impl Display for JsonError`
- `impl Error for JsonError`
- `impl Debug for JsonError` (derived)
- `impl Eq for JsonError` (derived)

## `JsonWriteError`

```hd
@error
pub enum JsonWriteError:
    @error("duplicate JSON key at $path")
    DuplicateKey(path: string)
    @error("internally tagged payload must write an object at $path")
    InvalidTaggedPayload(path: string)
    @error("$path: can only flatten structs and maps")
    InvalidFlatten(path: string)
    @error("invalid serialization call at $path: expected $expected")
    InvalidCall(path: string, expected: string)
```

Why writing JSON failed: the value has no JSON form.

For example, two fields that write the same key give `DuplicateKey`, with the
path to it. Ordinary derived types do not fail.

- `impl Display for JsonWriteError`
- `impl Error for JsonWriteError`
- `impl Debug for JsonWriteError` (derived)
- `impl Eq for JsonWriteError` (derived)

## `StreamError`

```hd
@error
pub enum StreamError:
    @error("$error")
    Read(error: IoError)
    @error("$error")
    Json(error: JsonError)
```

Why a `std.encoding.json.JsonStream` stopped: reading the source failed (`std.io.Read`), or a value in it was not valid for the type (`std.encoding.json.Json`).

- `impl Display for StreamError`
- `impl Error for StreamError`
- `impl Debug for StreamError` (derived)
- `impl Eq for StreamError` (derived)

## `parse`

```hd
pub fn parse(text: string) -> Result[Json, JsonError]
```

Reads JSON text into an untyped `std.encoding.json.Json` value, or returns the first error.

Use it when you do not know the shape ahead of time, or only need a few
values from a large document. When the shape is known, `std.encoding.json.decode` into a
struct is clearer and checks the types. The text must be exactly one JSON
value, strictly as the standard defines it: no comments, no trailing commas,
no leading zeros, and nothing after the value except whitespace.

### Examples

```hd
use std.encoding.json.{JsonError, parse}

assert(parse("{\"a\": [1, 2, 3]}").is_ok())
assert_equal(parse("[1, 2,]"), .Err(JsonError.UnexpectedCharacter(6)))
assert_equal(parse(""), .Err(JsonError.UnexpectedEnd(0)))
```

## `to_json`

```hd
pub fn to_json[T < Serialize](value: T) -> Result[Json, JsonWriteError]
```

Converts a value to a `std.encoding.json.Json` tree, or returns the first write error.

Use it to build a larger document from typed parts, or to change a value
before writing it. To get text directly, use `std.encoding.json.encode`.

### Examples

```hd
use std.encoding.json.to_json

value := to_json([1, 2]).unwrap()
assert_equal(value.at(0).and_then(fn(item): item.as_i64()), .Some(1))
```

## `from_json`

```hd
pub fn from_json[T < Deserialize](value: Json) -> Result[T, JsonError]
```

Converts a `std.encoding.json.Json` tree to a value of type `T`, or returns the first error.

Use it after `std.encoding.json.parse` once you know the shape, or on a part of a document.

### Examples

```hd
use std.encoding.json.{from_json, parse}

value := parse("[1, 2, 3]").unwrap()
assert_equal(from_json::[List[i32]](value), .Ok([1, 2, 3]))
```

## `encode`

```hd
pub fn encode[T < Serialize](value: T) -> Result[string, JsonWriteError]
```

Writes `value` as compact JSON text, with no spaces.

Mark your own struct or enum with `@derive(Serialize)` to write it; lists,
maps, numbers, strings and options work as they are. Field names can be
changed with `@rename` and `@rename_all`. For text people will read, use
`std.encoding.json.encode_pretty`.

### Examples

```hd
use std.encoding.Serialize
use std.encoding.json.encode

@derive(Serialize)
struct Point:
    x: i32
    y: i32

assert_equal(encode(Point { x: 1, y: 2 }), .Ok("{\"x\":1,\"y\":2}"))
assert_equal(encode((1, "a")), .Ok("[1,\"a\"]"))
assert_equal(encode(["a", "b"]), .Ok("[\"a\",\"b\"]"))
```

## `encode_pretty`

```hd
pub fn encode_pretty[T < Serialize](value: T, indent: usize = 2) -> Result[string, JsonWriteError]
```

Writes `value` as indented, multi-line JSON text, `indent` spaces per level
(two by default).

Use it for files that people read or edit, such as a config. For messages
between programs, `std.encoding.json.encode` is smaller.

### Examples

```hd
use std.encoding.json.encode_pretty

assert_equal(encode_pretty([1, 2]), .Ok("[\n  1,\n  2\n]"))
```

## `decode`

```hd
pub fn decode[T < Deserialize](text: string) -> Result[T, JsonError]
```

Reads JSON text into a value of type `T`, or returns the first error.

Mark your own struct or enum with `@derive(Deserialize)` to read it; lists,
maps, numbers, strings and options work as they are. A missing field is an
error that names its path, unless it has a default value. A field in the
JSON that the type does not have is ignored. A number out of the range of
its type is a `WrongType` error. Name the type: `decode::[Server](text)`.

### Examples

```hd
use std.encoding.Deserialize
use std.encoding.json.{JsonError, decode}

@derive(Deserialize, Debug, Eq)
struct Point:
    x: i32
    y: i32

assert_equal(decode::[Point]("{\"x\": 1, \"y\": 2, \"z\": 3}"), .Ok(Point { x: 1, y: 2 }))
assert_equal(decode::[Point]("{\"x\": 1}"), .Err(JsonError.MissingField("$.y")))
assert_equal(decode::[Map[string, i32]]("{\"a\": 1}"), .Ok({"a": 1}))
assert_equal(decode::[(i32, string)]("[1]").is_err(), true)
assert_equal(decode::[List[i32]]("[1, 2]"), .Ok([1, 2]))
assert(decode::[u8]("300").is_err())
assert_equal(decode::[Option[i32]]("null"), .Ok(.None))
```

## `decode_stream`

```hd
pub fn decode_stream[R < Read](source: R) -> JsonStream[R]
```

Starts reading a source that holds many JSON values one after another.

Use it for newline-delimited JSON logs or a socket that sends several
messages, so you need not hold the whole input in memory. Call `std.encoding.json.JsonStream.next` on
the result for each value. For a single JSON text, use `std.encoding.json.decode`.

### Examples

```hd
use std.encoding.json.decode_stream
use std.io.Cursor

source := Cursor::new("{\"a\":1}\n{\"a\":2}".to_utf8())
let mut stream = decode_stream(source)
first := stream.next!::[Map[string, i32]]().unwrap().unwrap()
assert_equal(first[&"a"], 1)
second := stream.next!::[Map[string, i32]]().unwrap().unwrap()
assert_equal(second[&"a"], 2)
assert(stream.next!::[Map[string, i32]]().is_none())
```
