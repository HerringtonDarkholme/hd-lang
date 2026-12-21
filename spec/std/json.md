# Json

Status: standard library specification draft.

This chapter defines `std.encoding.json`, which `lib/std` writes in ordinary hd
over the language tier:

- the value type `Json`, and `Number`, which keeps 64-bit integers exact;
- `parse`, a strict [RFC 8259](https://www.rfc-editor.org/rfc/rfc8259) parser;
- `JsonError`, the error that `parse` and `decode` return;
- the compact `Display` text of a `Json`, and its `pretty` method;
- the typed part: JSON as a format over opt-in serialization, with
  `to_json`, `from_json`, `encode`, `encode_pretty`, and `decode`.

Nothing in it is language tier.

1. r[std-json.import.core] `std.encoding.json` declares `Json`, `Number`, `JsonError`, and `parse`. None is a prelude name; code imports them, as in `use std.encoding.json.parse`.
2. r[std-json.import.format] `std.encoding.json` also declares `to_json`, `from_json`, `encode`, and `decode`. None is a prelude name either.
3. r[std-json.import.pretty] `std.encoding.json` also declares `encode_pretty`, which is not a prelude name.
4. r[std-json.no-panic] None of these functions panics.

```text type-fragment
use std.encoding.json.{Json, JsonError, parse}

fn read(text: string) -> Result[Json, JsonError]:
    parse(text)   # a bad text is an .Err: no call here panics
```

## Json Values

A `Json` is one of six kinds:

```text type-fragment
pub enum Json:
    Null
    Bool(value: bool)
    Number(value: Number)
    Text(value: string)
    Array(items: List[Json])
    Object(fields: JsonObject)
```

1. r[std-json.value.decl] `std.encoding.json` declares the enum `Json` with exactly the variants above.
2. r[std-json.value.object-type] An `Object` holds a [`JsonObject`](#json-objects), which keeps its members in insertion order. It is not a `Map`, whose [iteration order](../lang/04-type-system.md#r-types.map.order.unspecified) is unspecified.
3. r[std-json.value.eq] `Json` implements `Eq`. Two values are equal when they are the same variant with equal contents.
4. r[std-json.value.eq.array] Arrays are equal when they have equal items in the same order.
5. r[std-json.value.eq.object] Objects are equal when they have the same keys with equal values. Their order does not matter.
6. r[std-json.value.debug] `Json`, `Number`, and `JsonError` implement `Debug`, as [`std-format.debug.std-types`](format.md#r-std-format.debug.std-types) requires.

The accessors read one kind and give `.None` for any other:

| Rule | Method | Result |
| --- | --- | --- |
| r[std-json.value.accessors.get] `get` | `pub fn get(&self, key: string) -> Json?` | the value of `key` when `self` is an `Object` with that key |
| r[std-json.value.accessors.at-index] `at` | `pub fn at(&self, index: usize) -> Json?` | the item at `index` when `self` is an `Array` and `index` is from 0 up to its length |
| r[std-json.value.accessors.text] `as_text` | `pub fn as_text(&self) -> string?` | the string of a `Text` |
| r[std-json.value.accessors.bool] `as_bool` | `pub fn as_bool(&self) -> bool?` | the value of a `Bool` |
| r[std-json.value.accessors.null] `is_null` | `pub fn is_null(&self) -> bool` | `true` exactly for `Null` |
| r[std-json.value.accessors.i64] `as_i64` | `pub fn as_i64(&self) -> i64?` | what [`Number.as_i64`](#r-std-json.number.accessors.i64) gives for a `Number` |
| r[std-json.value.accessors.u64] `as_u64` | `pub fn as_u64(&self) -> u64?` | what [`Number.as_u64`](#r-std-json.number.accessors.u64) gives for a `Number` |
| r[std-json.value.accessors.f64] `as_f64` | `pub fn as_f64(&self) -> f64?` | what [`Number.as_f64`](#r-std-json.number.accessors.f64) gives for a `Number` |

1. r[std-json.value.accessors] These methods are declared on `Json` in `std.encoding.json`. A negative `index` gives `.None`.
2. r[std-json.value.accessors.integer-exact] `as_i64` and `as_u64` give `.None` for a float, even one with no fraction, such as `1.0`, as an integer type's `from_json` does.

| `Json` | `as_i64()` | `as_u64()` | `as_f64()` |
| --- | --- | --- | --- |
| `-3` | `.Some(-3)` | `.None` | `.Some(-3.0)` |
| `18446744073709551615` | `.None` | `.Some(18446744073709551615)` | `.Some` of the nearest `f64`, 2^64 |
| `2.0` | `.None` | `.None` | `.Some(2.0)` |
| `"2"` | `.None` | `.None` | `.None` |

```text type-fragment
use std.encoding.json.Json

fn count(value: Json) -> i64:
    value.as_i64().unwrap_or(0)   # 0 for 2.0: a float is not an integer
```

> **Note.** There is no accessor for the `Number` itself: `match value:
> .Number(n) => ...` gives it. The accessors take no default. Chain them with `and_then`
> ([Option](option.md)), or reach a nested value with `pointer`.

### JSON Pointer

`pointer` reaches a nested value in one call, by a JSON Pointer
([RFC 6901](https://www.rfc-editor.org/rfc/rfc6901)):

| Rule | Method | Result |
| --- | --- | --- |
| r[std-json.pointer] `pointer` | `pub fn pointer(&self, path: string) -> Json?` | the value that `path` points to from `self`, or `.None` when there is none |

1. r[std-json.pointer.syntax] The path `""` points to `self`. Any other path starts with `/`, and each `/` begins one token, which runs to the next `/` or the end. A path that does not start with `/` gives `.None`.
2. r[std-json.pointer.escapes] In a token, `~1` reads as `/` and `~0` as `~`, from the left. Any other `~` stays as written, as in `serde_json`.
3. r[std-json.pointer.step] Each token steps into the current value: an `Object`'s member whose key is the token, or an `Array`'s item. Any other value, or a key that is not there, gives `.None`.
4. r[std-json.pointer.index] An `Array` token is base-ten digits with no sign and no leading zero, and its value must be below the array's length. Any other token, `-` among them, gives `.None`.

| `pointer` of `{"db":{"pool":[5,6]},"a/b":1,"m~n":2,"":3}` | Result |
| --- | --- |
| `""` | `.Some` of the whole value |
| `"/db/pool/1"` | `.Some(6)` |
| `"/a~1b"`, `"/m~0n"` | `.Some(1)`, `.Some(2)` |
| `"/"` | `.Some(3)`: the key `""` |
| `"/db/pool/01"`, `"/db/pool/2"`, `"/db/pool/-"` | `.None` |
| `"db"` | `.None`: no leading `/` |

```text type-fragment
use std.encoding.json.{JsonError, parse}

fn pool_max(text: string) -> Result[i64, JsonError]:
    doc := parse(text)?
    .Ok(doc.pointer("/db/pool/max").and_then(fn(found): found.as_i64()).unwrap_or(10))
```

> **Why.** RFC 6901 is the one path syntax JSON tools share, and
> `serde_json` and Go's JSON Pointer packages read it. A `.None` for any
> miss keeps one call for the common lookup, as `get` does.

## Json Objects

`JsonObject` is the type of an `Object`'s members. Insertion order is part
of its contract, so a config file parsed and written again keeps its keys
where they were.

| Rule | Method | Result |
| --- | --- | --- |
| r[std-json.object.new-value] `new` | `pub fn new() -> JsonObject` | an object with no members |
| r[std-json.object.len] `len` | `pub fn len(&self) -> usize` | the number of members; `is_empty` is `len() == 0` |
| r[std-json.object.get] `get` | `pub fn get(&self, key: string) -> Json?` | the value of `key`, or `.None`; `contains_key` is `true` for a key that has a member |
| r[std-json.object.set-ref] `set` | `pub fn set(&mut self, key: string, value: Json) -> void` | a new key becomes the last member, and an existing key keeps its place with the new value |
| r[std-json.object.remove-ref] `remove` | `pub fn remove(&mut self, key: string) -> Json?` | removes the member `key` and gives its value, or `.None` when there is no such key; the other members keep their order |
| r[std-json.object.keys] `keys` | `pub fn keys(&self) -> List[string]` | the keys, in insertion order |

1. r[std-json.object.decl-struct] `std.encoding.json` declares the struct `JsonObject`, with private fields and the methods above. `JsonObject` implements `Iterable[(string, Json)]`, `Eq`, and `Debug`.
2. r[std-json.object.order] `keys`, iteration, and `Debug` give the members in insertion order.
3. r[std-json.object.eq] Two `JsonObject`s are equal when they have the same keys with equal values, in any order.
4. r[std-json.object.value] A `JsonObject` is a value. Copying it, or a `Json` that holds it, copies its members, so `set` and `remove` change only the place they are called on.

```text type-fragment
use std.encoding.json.{Json, JsonObject}

fn build() -> Json:
    let mut fields = JsonObject::new()
    fields.set("name", Json.Text("hd"))
    fields.set("id", Json.Null)
    fields.set("name", Json.Bool(true))   # keeps its place: keys() is ["name", "id"]
    Json.Object(fields)
```

## Numbers

A `Number` is a JSON number whose representation is private. It follows
Rust's `serde_json::Number`: integers in the `i64` and `u64` ranges are
exact, and every other number is an `f64`.

```text type-fragment
use std.encoding.json.Number

fn big() -> Number:
    Number::from_u64(18446744073709551615)

fn half() -> Number?:
    Number::from_f64(0.5)
```

1. r[std-json.number.decl-struct] `std.encoding.json` declares the struct `Number`, a value with no public member.
2. r[std-json.number.repr] A `Number` holds an integer below zero, an integer from zero up, or a finite `f64`. One integer has one representation, whichever constructor made it.

| Rule | Function | Result |
| --- | --- | --- |
| r[std-json.number.constructors.i64] `from_i64` | `pub fn from_i64(value: i64) -> Number` | the integer `value` |
| r[std-json.number.constructors.u64] `from_u64` | `pub fn from_u64(value: u64) -> Number` | the integer `value` |
| r[std-json.number.constructors.f64] `from_f64` | `pub fn from_f64(value: f64) -> Number?` | the float `value`, or `.None` for a NaN or an infinity |

1. r[std-json.number.constructors] These three are static functions of `Number`, called as `Number::from_i64(value)`.

| Rule | Method | Result |
| --- | --- | --- |
| r[std-json.number.accessors.i64] `as_i64` | `pub fn as_i64(&self) -> i64?` | the integer when it is in the `i64` range, and `.None` for a float |
| r[std-json.number.accessors.u64] `as_u64` | `pub fn as_u64(&self) -> u64?` | the integer when it is from zero up, and `.None` for a negative integer or a float |
| r[std-json.number.accessors.f64] `as_f64` | `pub fn as_f64(&self) -> f64?` | `.Some` of the float, or of the integer converted to the nearest `f64` |

1. r[std-json.number.accessors] These three are methods of `Number`. `as_f64` gives `.Some` for every `Number`, so no `.None` result means a number is out of range.

### Number Equality

1. r[std-json.number.eq] `Number` implements `Eq`, with the rule of `serde_json`. Two numbers are equal when both are integers with the same value, or both are floats that are equal as `f64` values.
2. r[std-json.number.eq.mixed] An integer is never equal to a float, so `1` and `1.0` differ.
3. r[std-json.number.eq.zero] The floats `0.0` and `-0.0` are equal, as `f64` values are.

```text type-fragment
use std.encoding.json.Number

fn is_integer_two(n: Number) -> bool:
    n == Number::from_i64(2)   # false when n is the float 2.0
```

### Number Text

1. r[std-json.number.display] `Number` implements `Display`. An integer prints in base ten, as [`types.display.int`](../lang/04-type-system.md#r-types.display.int) gives, and a float prints as `f64` does ([`types.display.float`](../lang/04-type-system.md#r-types.display.float)).

```text type-fragment
use std.encoding.json.Number

fn show(n: Number) -> string:
    "$n"   # an integer prints in base ten, a float as an f64
```

> **Note.** The text of a finite float is always valid JSON. It has a
> decimal point or an exponent, as `1.0` and `1e+21`, and negative zero is
> `-0.0` ([`types.display.fixed`](../lang/04-type-system.md#r-types.display.fixed)).

> **Why.** `serde_json` keeps three representations for the same reason.
> A `u64` above `i64::MAX` and an `i64` below zero must survive a round
> trip that an `f64` would round. A JSON number is a decimal text, so a
> library that read every number as an `f64` would lose the low bits of an
> identifier.

## Parsing

`parse` reads one JSON text:

```text type-fragment
use std.encoding.json.{parse, Json, JsonError}

fn title(text: string) -> string:
    match parse(text):
        .Ok(value) => value.get("title").and_then(fn(found): found.as_text()).unwrap_or("")
        .Err(error) => "$error"
```

| Rule | Function | Result |
| --- | --- | --- |
| r[std-json.parse] `parse` | `pub fn parse(text: string) -> Result[Json, JsonError]` | `.Ok` of the value that `text` writes, or `.Err` of the first error |

### Grammar

1. r[std-json.parse.grammar] `parse` accepts exactly the texts that the grammar of RFC 8259 gives for a JSON text, with any value at the top.
2. r[std-json.parse.whitespace] Whitespace is a space, a tab, a line feed, or a carriage return. It may stand before and after the value, and between any two tokens.
3. r[std-json.parse.strict] The grammar has no extension: no comment, no trailing comma, no single-quoted string, no `NaN` or `Infinity`, and no byte order mark.
4. r[std-json.parse.end] Only whitespace may follow the value. The first other character is an `UnexpectedCharacter` error.
5. r[std-json.parse.depth] An array or object nested inside 128 others is an error, and one nested inside 127 is not. The error is `NestingTooDeep`, at its opening bracket.
6. r[std-json.parse.literals] The words `true`, `false`, and `null` are lowercase only.

```text type-fragment
use std.encoding.json.parse

fn accepts(text: string) -> bool:
    match parse(text):
        .Ok(_) => true
        .Err(_) => false

fn checks() -> List[bool]:
    [accepts("[1, 2]"), accepts("[1, 2,]"), accepts("[1, /* c */ 2]")]
    # [true, false, false]: no trailing comma, no comment
```

### Objects

1. r[std-json.parse.object.source-order] The members of a parsed object are in the order of their first occurrence in the text.
2. r[std-json.parse.object.duplicate-last] When a key occurs more than once, the object has one entry for it. Its value is the last one, and its place is the first one's.
3. r[std-json.parse.object.key] A key is a string, and its escapes are decoded as a string's are.

```text type-fragment
use std.encoding.json.parse

fn last_wins() -> string:
    match parse("{\"b\": 1, \"a\": 2, \"b\": 3}"):
        .Ok(value) => "${value}"   # {"b":3,"a":2}: first place, last value
        .Err(_) => "error"
```

### Strings

1. r[std-json.parse.string.escapes] An escape is a backslash and one of the following, and any other letter after a backslash is an `InvalidEscape` error.

| Escape | Value |
| --- | --- |
| `\"`, `\\`, `\/` | the character after the backslash |
| `\b`, `\f`, `\n`, `\r`, `\t` | U+0008, U+000C, U+000A, U+000D, U+0009 |
| `\u` and four hex digits | the UTF-16 code unit of those digits, in either case |

1. r[std-json.parse.string.hex] A `\u` not followed by four hex digits is an `InvalidEscape` error at its backslash. When the text ends first, the error is `UnexpectedEnd`.
2. r[std-json.parse.string.surrogates] A high surrogate escape, from `\ud800` to `\udbff`, must be followed at once by a low surrogate escape, from `\udc00` to `\udfff`. The pair is one scalar value.
3. r[std-json.parse.string.lone-surrogate] A surrogate escape with no partner is a `LoneSurrogate` error at the backslash of the first escape of the pair.
4. r[std-json.parse.string.control] A raw character below U+0020 inside a string is a `ControlCharacter` error. A raw DEL (U+007F) and every other scalar value stand for themselves.
5. r[std-json.parse.string.nul] `\u0000` is valid, and the string then holds U+0000.

```text type-fragment
use std.encoding.json.parse

fn decoded() -> string:
    match parse("\"a\\u0041\\n\""):
        .Ok(value) => value.as_text().unwrap_or("")   # "aA" and a line feed
        .Err(_) => ""
```

### Number Syntax

1. r[std-json.parse.number.grammar] A number is `-`, then `0` or a nonzero digit and digits, then an optional fraction, then an optional exponent. A character that breaks this is an `UnexpectedCharacter` error, or `UnexpectedEnd` at the end of the text.
2. r[std-json.parse.number.integer] An integer in the `i64` range or in the `u64` range is exact, as `Number.as_i64` or `Number.as_u64` reads it.
3. r[std-json.parse.number.negative-zero] `-0` is the float `-0.0`, as in `serde_json`, and `0` is the integer zero.
4. r[std-json.parse.number.float-via-parse] A number with a fraction or an exponent, or an integer outside both ranges, is the float that [`text.parse::[f64]()`](num.md#r-std-num.parse-f64.decimal-value) gives for its text.
5. r[std-json.parse.number.nonfinite-parse-result] A float past the finite `f64` range, which `f64` parsing gives as an infinity, is a `NumberOutOfRange` error. The error sits at the number's first character, once its grammar is read to the end.

| Text | `parse` gives |
| --- | --- |
| `"1.5"` | `.Ok` of the float `1.5` |
| `"18446744073709551616"` | `.Ok` of the float 2^64, one past the `u64` range |
| `"1e-400"` | `.Ok` of the float `0.0` |
| `"1e400"` | `.Err(NumberOutOfRange(0))` |

> **Why.** `serde_json` reads numbers the same way. An integer in range is
> exact, and every other number is the nearest `f64`. A number past the
> `f64` range is an error, since a `Number` holds no infinity
> ([`std-json.number.repr`](#r-std-json.number.repr)).

```text type-fragment
use std.encoding.json.parse

fn read_number(text: string) -> string:
    match parse(text):
        .Ok(.Number(n)) => "$n"
        _ => "not a number"

fn demos() -> List[string]:
    [read_number("1.5"), read_number("-0"), read_number("18446744073709551616")]
    # ["1.5", "-0.0", "18446744073709552000.0"]
```

### Error Order

1. r[std-json.parse.error-order] `parse` reads the text from the left. Its error is the first position at which no continuation is valid, with the kind that the position gives.

| Text | `parse` gives |
| --- | --- |
| `""` | `.Err(UnexpectedEnd(0))` |
| `"[1,]"` | `.Err(UnexpectedCharacter(3))` |
| `"01"` | `.Err(UnexpectedCharacter(1))` |
| `"\"\\ud800\""` | `.Err(LoneSurrogate(1))` |
| `"1e400"` | `.Err(NumberOutOfRange(0))` |
| `"1.x"` | `.Err(UnexpectedCharacter(2))` |

```text type-fragment
use std.encoding.json.parse

fn first_error(text: string) -> string:
    match parse(text):
        .Ok(_) => "ok"
        .Err(error) => "$error"

fn demo() -> string:
    first_error("[1,]")   # unexpected character at position 3
```

## JSON Errors

A failed parse reports one of seven errors, each at a position. A failed
decode reports a parse error, or one of four errors at a path:

```text type-fragment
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

1. r[std-json.error.variants.v2] `std.encoding.json` declares the enum `JsonError` with the eleven variants above. The first seven are parse errors, and the last four are decode errors.
2. r[std-json.error.position-bytes] JSON error `position` counts UTF-8 bytes from zero, following [`slice`](../lang/10-modules.md#r-module.string.byte-offsets) and [`std-encoding.error.position-bytes`](encoding.md#r-std-encoding.error.position-bytes).
3. r[std-json.error.traits] `JsonError` implements `Eq`, `Debug`, and `Display`.

| Rule | Variant | Position |
| --- | --- | --- |
| r[std-json.error.kind.end] `UnexpectedEnd` | the text stops before the value is complete | the length of the text |
| r[std-json.error.kind.character] `UnexpectedCharacter` | a character that the grammar does not allow there | that character |
| r[std-json.error.kind.escape] `InvalidEscape` | a backslash escape that is not in the table, or a `\u` without four hex digits | the backslash |
| r[std-json.error.kind.surrogate] `LoneSurrogate` | a surrogate escape with no partner | the backslash of the first escape |
| r[std-json.error.kind.control] `ControlCharacter` | a raw character below U+0020 in a string | that character |
| r[std-json.error.kind.range] `NumberOutOfRange` | a number past the finite `f64` range | its first character |
| r[std-json.error.kind.depth] `NestingTooDeep` | an array or object past 128 levels | its opening bracket |

> **Note.** A position is a valid `slice` bound, so
> `text.slice(0, position)` is the text before the error, even after a
> non-ASCII character.

### Decode Errors

A decode error names the value that failed by its path from the root, as
`$.users[2].name`:

| Rule | When |
| --- | --- |
| r[std-json.error.kind.type] `WrongType` | a value of another kind than the type reads, or a number outside the type's range; `expected` names what the type reads |
| r[std-json.error.kind.missing] `MissingField` | an object without the key of a member whose type does not read `null`; `path` ends with that key |
| r[std-json.error.kind.duplicate] `DuplicateField` | a field whose representation requires one occurrence appears more than once; `path` ends with that field |
| r[std-json.error.kind.variant] `UnknownVariant` | a variant name that the enum does not declare; `path` is the enum value's, and `name` is the name read |

1. r[std-json.error.path] A `path` is `$`, then one segment per step from the root value. A segment is `.key` for an object's member or a variant's payload, and `[index]` for an array item.
2. r[std-json.error.path.index] An index is written in base ten, counted from 0.
3. r[std-json.error.path.key] A key is written as it is, with no quotes and no escapes.
4. r[std-json.error.display.path] The `Display` text of a decode error contains its `path`.

The `expected` of a `WrongType` depends on the type that reads the value:

| Rule | Type | `expected` |
| --- | --- | --- |
| r[std-json.error.expected.scalar] Scalars | `bool`, `char`, `string`, and each integer and float type | the type's name, as `"u8"` |
| r[std-json.error.expected.array] Lists | `List[T]` | `"array"` |
| r[std-json.error.expected.object-map-key] Objects | `Map[K, V]` whose key implements `MapKey`, a derived struct, and a derived variant's payload | `"object"` |
| r[std-json.error.expected.map-key] Map keys | a key that `K::from_key` refuses | `"map key"` |
| r[std-json.error.expected.variant] Enums | a derived enum | `"variant"` |

> **Note.** A path is for people to read. A key that holds `.` or `[`
> makes it ambiguous, as in `serde_path_to_error`.

```text type-fragment
use std.encoding.json.{decode, JsonError}
use std.encoding.{Serialize, Deserialize}

@derive(Serialize, Deserialize)
struct User:
    name: string
    age: i32

fn load(text: string) -> Result[User, JsonError]:
    decode::[User](text)

fn report(text: string) -> string:
    match load(text):
        .Ok(user) => user.name
        .Err(error) => "$error"   # "{\"name\": \"ada\"}" misses $.age
```

## Writing

A `Json` writes as JSON text in two layouts, compact and pretty:

```text type-fragment
use std.encoding.json.{parse, Json}

fn show(value: Json) -> string:
    "${value}"   # {"a":[1,2]}

fn show_pretty(value: Json) -> string:
    value.pretty()
```

| Rule | Method | Result |
| --- | --- | --- |
| r[std-json.value.pretty.indent-width] `pretty` | `pub fn pretty(&self, indent: usize = 2) -> string` | the pretty text of `self` |

> **Why.** Text output of a value is a method, as `to_rfc3339()` and
> `to_fixed(n)` are. One spelling is enough, so there is no free
> `pretty` function.

### Compact Text

1. r[std-json.display.compact] `Json` implements `Display`. Its text has no whitespace outside strings: `[1,2]` and `{"a":1}`.
2. r[std-json.display.kinds] `Null` prints as `null`, a `Bool` as `true` or `false`, and a `Number` as [`std-json.number.display`](#r-std-json.number.display) gives.
3. r[std-json.display.containers] An `Array` prints its items in order, and an `Object` prints its members as `"key":value`, each list separated by `,`.
4. r[std-json.display.object-order] An `Object` prints its members in insertion order, in compact text and in `pretty` text. Printing a parsed object gives its keys in the text's order.
5. r[std-json.display.text] A `Text` and each key print in quotes. A quote, a backslash, and each character below U+0020 are escaped, and every other scalar value prints as itself.
6. r[std-json.display.escapes] The escapes are `\"`, `\\`, `\b`, `\f`, `\n`, `\r`, and `\t`, and `\u00` with two lowercase hex digits for the other controls. `/` is not escaped.

```text type-fragment
use std.encoding.json.{Json, parse}

fn compact(value: Json) -> string:
    "$value"   # no whitespace outside strings: [1,2] and {"a":1}

fn demo() -> string:
    match parse("{ \"a\" : [ 1, 2 ] }"):
        .Ok(value) => compact(value)   # {"a":[1,2]}
        .Err(_) => "error"
```

> **Note.** The compact text of a value that `parse` read parses back to an
> equal value.

### Pretty Text

1. r[std-json.pretty.lines] `pretty` writes the compact text's tokens with each array item and each object entry on its own line.
2. r[std-json.pretty.indent-width] Each line is indented by `indent` spaces for each level of nesting.
3. r[std-json.pretty.indent-zero] An `indent` of zero preserves line breaks and adds no indentation.
4. r[std-json.pretty.separator] An entry is `"key": value`, with one space after the colon. A comma follows every item or entry but the last, with no space before it.
5. r[std-json.pretty.empty] An empty array prints as `[]` and an empty object as `{}`, on one line.
6. r[std-json.pretty.scalar] A value that is not an array or an object prints as its compact text, with no line break.
7. r[std-json.pretty.no-trailing] The text ends with its last bracket, brace, or scalar: no trailing space, no final line break.

| `Json` | `pretty` text |
| --- | --- |
| `[1,2]` | `"[\n  1,\n  2\n]"` |
| `{"a":[]}` | `"{\n  \"a\": []\n}"` |

```text type-fragment
use std.encoding.json.parse

fn pretty_demo(text: string) -> string:
    match parse(text):
        .Ok(value) => value.pretty()
        .Err(_) => ""
```

## Typed JSON

JSON is a format that reads a type's
[serialization opt-in](../lang/14-annotations.md#serialization).
`to_json` writes any value that implements `Serialize` as a `Json`, and
`from_json` builds a `Deserialize` value from one. `encode` and `decode`
join them to JSON text:

```text complete std/json/typed-json/json-serde-private-round-trip.hd
use std.encoding.json.{encode, decode, JsonError, JsonWriteError}
use std.encoding.{Serialize, Deserialize}

@derive(Serialize, Deserialize)
struct Session:
    pub user: string
    token: string
    expires_at: i64

fn save(session: Session) -> Result[string, JsonWriteError]:
    encode(session)   # {"user":"ada","token":"t-81f2","expires_at":1700000000}

fn load(text: string) -> Result[Session, JsonError]:
    decode::[Session](text)
```

### Encode And Decode

| Rule | Function | Result |
| --- | --- | --- |
| r[std-json.to-json.fallible] `to_json` | `pub fn to_json[T < Serialize](value: T) -> Result[Json, JsonWriteError]` | `.Ok` of the `Json` that `value`'s `serialize` writes, or its first write error |
| r[std-json.from-json] `from_json` | `pub fn from_json[T < Deserialize](value: Json) -> Result[T, JsonError]` | the `T` that `T::deserialize` reads from `value`, or the first error it finds |
| r[std-json.encode.fallible] `encode` | `pub fn encode[T < Serialize](value: T) -> Result[string, JsonWriteError]` | `.Ok` of the [compact text](#compact-text) of its written `Json`, or the same write error |
| r[std-json.encode-pretty.indent-width] `encode_pretty` | `pub fn encode_pretty[T < Serialize](value: T, indent: usize = 2) -> Result[string, JsonWriteError]` | `.Ok` of the [pretty text](#pretty-text) of its written `Json`, or the same write error |
| r[std-json.decode.direct.v2] `decode` | `pub fn decode[T < Deserialize](text: string) -> Result[T, JsonError]` | the `T` that `T::deserialize` reads from the text in one pass |

1. r[std-json.decode.parse-error.v2] When `parse` fails, `decode` returns its parse error. `T::deserialize` may have run on the text before the error.
2. r[std-json.from-json.errors.v2] `from_json` returns only the decode errors: `WrongType`, `MissingField`, `DuplicateField`, and `UnknownVariant`.
3. r[std-json.from-json.root] Each path that `from_json` reports starts at the value it reads, whose path is `$`.
4. r[std-json.encode.serialize] `encode` or `to_json` of a type that does not implement `Serialize` is an error. Error: `unsatisfied-trait-bound`.
5. r[std-json.decode.deserialize] `decode` or `from_json` into a type that does not implement `Deserialize` is an error. Error: `unsatisfied-trait-bound`.
6. r[std-json.decode.no-tree] `decode` reads typed values without constructing an intermediate `Json` tree.
7. r[std-json.decode.first-error] When the text holds several typed errors, `decode` returns the first one in text order.
8. r[std-json.decode.keyed] `decode`'s reader is keyed ([`std-serde.read.keyed`](serde.md#r-std-serde.read.keyed)): a derived `Deserialize` reads a record's keys in the order the text has them.
9. r[std-json.derive.duplicate-field] When `decode` reads a record whose key repeats an earlier key of the same object, the result is `DuplicateField` at that member's path. `parse` and `from_json` keep the last value, since `Json` has one entry per key.
10. r[std-json.derive.variant-object-one-key] An externally tagged variant object that `decode` reads has one key; a second key is `WrongType` at the object, expecting `variant`.
11. r[std-json.from-json.variant-enclosing-consumed] While a variant is open, reading its enclosing value again is a `WrongType` error.

```text mixed std/json/typed-json/json-encode-not-derived.hd|std/json/typed-json/json-decode-not-derived.hd
use std.encoding.json.{encode, decode, JsonError, JsonWriteError}

struct Plain:
    id: i32

fn show(value: Plain) -> string:
    encode(value)  # error: unsatisfied-trait-bound

fn load(text: string) -> Result[Plain, JsonError]:
    decode::[Plain](text)  # error: unsatisfied-trait-bound
```

> **Why.** JSON declares no trait of its own, so a type's one opt-in
> serves JSON and every other format alike, as `serde_json` reads serde's
> `Serialize`.

```text type-fragment
use std.encoding.json.{encode_pretty, JsonWriteError}
use std.encoding.Serialize

@derive(Serialize)
struct Point:
    x: i32
    y: i32

fn show(point: Point) -> Result[string, JsonWriteError]:
    encode_pretty(point)   # "{\n  \"x\": 3,\n  \"y\": 4\n}" for Point { x: 3, y: 4 }
```

> **Note.** `encode_pretty` differs from `encode` only in whitespace
> outside strings: the keys, their order, and the escapes are the same.

### Standard Implementations

JSON writes and reads each standard implementation of
[Serde](serde.md#standard-implementations) as below:

| Rule | Type | `to_json` gives | `from_json` reads |
| --- | --- | --- | --- |
| r[std-json.std.json] Json | `Json` | the value itself | any value, as itself |
| r[std-json.std.bool] Boolean | `bool` | a `Bool` | a `Bool` |
| r[std-json.std.text] String | `string` | a `Text` | a `Text` |
| r[std-json.std.char] Character | `char` | a `Text` of that one character | a `Text` of exactly one character |
| r[std-json.std.integer] Integers | `i8`, `i16`, `i32`, `i64`, `u8`, `u16`, `u32`, `u64`, and `usize` | the exact integer, as `Number::from_i64` or `Number::from_u64` gives it | a `Number` that is an integer in the type's range |
| r[std-json.std.float] Floats | `f32` and `f64` | the `Number` of the value as an `f64` | any `Number`, as `as_f64` gives it |
| r[std-json.std.optional] Optional | `T?`, where `T` implements the trait | `null` for `.None`, and the payload's `Json` for `.Some` | `.None` from `null`, and `.Some` of what `T` reads from any other value |
| r[std-json.std.result] Result | `Result[T, E]`, where `T` and `E` implement the trait | an `Object` with one key: `Ok` or `Err`, and the direct payload as its value | the same one-key object, with its value read as the corresponding payload type |
| r[std-json.std.list] List | `List[T]`, where `T` implements the trait | an `Array` of the items' values, in order | an `Array`, item by item |
| r[std-json.std.map-scalar-keys] Map | `Map[K, V]`, where `K` implements `Eq`, `Hash`, and `MapKey`, and `V` implements the trait | an `Object` of the entries' values, in the map's iteration order | an `Object`, entry by entry, in its key order |

1. r[std-json.std.bytes-write] JSON writes the serde byte-string kind as text using the padded standard base64 encoding of RFC 4648 section 4.
2. r[std-json.std.bytes-read] JSON reads the byte-string kind from canonical padded standard base64 text; malformed encoding is the reader's `invalid(expected)` error.
3. r[std-json.std.bytes-list] A plain `List[u8]` still writes and reads as an array of numbers.


1. r[std-json.std.json.impls] `std.encoding.json` implements `Serialize` and `Deserialize` for `Json`. A `Json` reads through `peek`, so it takes any value.
2. r[std-json.std.integer.read] A float is never an integer, so `1.0` is a `WrongType` for every integer type. So is an integer outside the type's range.
3. r[std-json.std.float-special] A NaN or an infinity has no JSON number, so its `to_json` is `null`, as in `serde_json`.
4. r[std-json.std.float-read] An `f32` reads the nearest `f32` to the number's `f64`. A number past the finite `f32` range is a `WrongType`.
5. r[std-json.std.wrong-kind] Any other kind of value is a `WrongType`, with the `expected` that [Decode Errors](#decode-errors) gives.
6. r[std-json.std.item-path] An error inside a list item gets the segment `[index]`, and one inside a map value gets `.key`.
7. r[std-json.std.map-key-write] JSON writes every `MapKeyValue` as an object-key string: lowercase booleans, decimal integers, a character, or `Text` unchanged.
8. r[std-json.std.map-key-read] JSON offers an object key to `MapKey.from_key` as `MapKeyValue.Text`.
9. r[std-json.std.map-key-bool] A boolean key reads only the exact text `true` or `false`.
10. r[std-json.std.map-key-char] A character key reads text containing exactly one Unicode scalar value.
11. r[std-json.std.map-key-integer-grammar] An integer key accepts JSON integer text without whitespace, `+`, or a leading zero before another digit.
12. r[std-json.std.map-key-integer-range] An integer key must fit its requested integer type.
13. r[std-json.std.map-key-wrong-type] A refused key is `WrongType` with expected `"map key"` at that key's path.

```text type-fragment
use std.encoding.json.{encode, decode, JsonError, JsonWriteError}

fn round_trip(names: List[string]) -> Result[List[string], JsonError]:
    decode::[List[string]](encode(names).expect("string lists are writable"))
```

> **Note.** `T??` loses a layer: `.Some(.None)` writes `null`, which reads
> back as `.None`. A NaN writes `null`, which no float reads.

> **Note.** A format-neutral integer key stays numeric until JSON writes its
> object-key string. A future binary format may keep the integer scalar.

### Derived Serialize

JSON writes a struct whose `Serialize` is derived as an object with ordinary
member keys, flattened entries, and rest entries. It writes an enum in the externally tagged form, the
variant's name with its members:

```text complete std/json/typed-json/json-typed-enum.hd
use std.encoding.json.encode
use std.encoding.{Serialize, Deserialize}

@derive(Serialize, Deserialize)
enum Shape:
    Circle(u32)
    Rect(width: i32, height: i32)
    Point(i32, i32)
    Mixed(i32, label: string)
    Empty
```

| Value | `encode` text |
| --- | --- |
| `Shape.Circle(7)` | `{"Circle":7}` |
| `Shape.Rect(2, 3)` | `{"Rect":{"width":2,"height":3}}` |
| `Shape.Point(4, 5)` | `{"Point":[4,5]}` |
| `Shape.Mixed(9, label="pin")` | `{"Mixed":{"_0":9,"label":"pin"}}` |
| `Shape.Empty` | `"Empty"` |

1. r[std-json.derive.to-json.data-included-members.inline] A struct gives an `Object` with one key per ordinary included member in declaration order, inline entries from flattened members, and rest entries last. An ordinary key is its [wire name](serde.md#member-names), and its value is the member's `Json`.
2. r[std-json.derive.to-json.included-enum-form] An enum uses the externally tagged form selected by the members included in its serde view. A variant with no included positional member and no named member gives its name as `Text`. One included positional member and no named member gives an `Object` whose one key is the variant name and whose value is that member's `Json`. Several included positional members and no named member give that object with an `Array` payload in declaration order. A named or mixed variant gives that object with an `Object` payload.
3. r[std-json.derive.to-json.unit-form] A unit variant gives the `Text` of its name.
4. r[std-json.derive.to-json.object-positional-wire-name] In the object payload of a mixed variant, a positional member's key is its wire name, defaulting to `_0`, `_1`, and so on.
5. r[std-json.derive.to-json.embedded-wire-name.default] An embedded member without `flatten()` is one key using its wire name, defaulting to its type's final name, with the part's `Json` as value.
6. r[std-json.derive.to-json.shared] Shared constructor data is not a member, so it is not written.
7. r[std-json.derive.to-json.private] A private member is written like any other, since the opt-in covers it.

> **Note.** A member omitted with `= pass` in a derivation block writes no
> key, as [Omitted Members](../lang/14-annotations.md#omitted-members)
> states. The serde view also applies its [member names](serde.md#member-names),
> [absent optional members](serde.md#absent-optional-members), and
> [skipped members](serde.md#skipped-members),
> [inline members](serde.md#inline-members), and [scalar forms](serde.md#scalar-forms).

> **Why.** The externally tagged form is `serde`'s default. It needs no tag
> key that could clash with a member's name.

### Tagged Enum Forms

The variant names in every JSON enum form are the
[wire names](serde.md#enum-names-and-tagging) selected by the serde view.
For an enum with no `EnumTagging` fact, the externally tagged rules above
and below are unchanged.

```hd complete
use std.encoding.{Serialize, untagged}
use std.encoding.json.encode

@derive(Serialize)
@untagged
enum Port:
    Number(u16)
    Name(string)

fn port_text() -> string:
    encode(Port.Number(443)).unwrap()  # 443 without a variant name
```

1. r[std-json.derive.variant-wire-name] External, internal, and adjacent JSON forms write and match a variant's wire name.
2. r[std-json.derive.internal.write] An internally tagged unit variant writes an object whose first member is `tag: variant-wire-name`. A named record merges its included member keys after that tag member. A newtype struct or `Map[string, V]` merges the payload object's entries after the tag member.
3. r[std-json.derive.internal.dynamic-tag-duplicate-error] A map payload entry whose key equals the internal tag key returns `JsonWriteError.DuplicateKey` at that wire key.
4. r[std-json.derive.internal.read] Internal deserialization requires an object, selects the variant from the tag member, and reads named members from the same object. A newtype struct or `Map[string, V]` reads the same object while its member or entry traversal omits the tag member.
5. r[std-json.derive.internal.duplicate-tag-read] Internal deserialization rejects an object in which the tag key occurs more than once with `DuplicateField(path-to-tag)`.
6. r[std-json.derive.internal.payload-object-error] An internally tagged newtype whose `Serialize` implementation writes a non-object returns `JsonWriteError.InvalidTaggedPayload` at the containing value's wire path.
7. r[std-json.derive.adjacent.write] An adjacently tagged variant writes an object whose first member is `tag: variant-wire-name`. A unit variant has no content member. Every other variant writes its ordinary payload value under `content` as the second member.
8. r[std-json.derive.adjacent.read] Adjacent deserialization requires an object, selects the variant from the tag member, and reads a non-unit variant from the content member. A missing or wrong member follows the ordinary JSON decode-error and path rules.
9. r[std-json.derive.untagged.write] An untagged unit variant writes `null` and a newtype writes its payload value. A tuple writes its payload array and a named record writes its payload object. No variant name is written.
10. r[std-json.derive.untagged.read] Untagged deserialization tries the same four payload shapes under [`std-serde.enum-tagging.untagged-order`](serde.md#r-std-serde.enum-tagging.untagged-order). Both the tree reader and direct text reader restore their complete value, offset, frame, and path state after a failed candidate.
11. r[std-json.derive.untagged.failure] When no candidate accepts the value, JSON returns `WrongType(original-path, "variant")`.
12. r[std-json.derive.tagged.order] JSON preserves the tag-first and content-second object order in `to_json`, `encode`, and `encode_pretty`; `from_json` and `decode` accept object members in any order.
13. r[std-json.derive.adjacent.duplicate-read] `decode` rejects an adjacently tagged object in which the tag key or the content key occurs more than once with `DuplicateField` at that key's path.

> **Note.** Direct `decode` observes repeated tag keys before the untyped
> parser's ordinary duplicate-last normalization. JSON writing rejects
> the collision before producing an object.

### Write Errors

```hd complete
use std.encoding.json.JsonWriteError

fn duplicate_name() -> JsonWriteError:
    JsonWriteError.DuplicateKey("\$.name")
```

1. r[std-json.write-error.declaration] `JsonWriteError` is an error enum with `DuplicateKey(path: string)`, `InvalidTaggedPayload(path: string)`, `InvalidFlatten(path: string)` and `InvalidCall(path: string, expected: string)`.
2. r[std-json.write-error.traits] `JsonWriteError` implements structural `Eq`, `Debug` and `Display`.
3. r[std-json.write-error.duplicate] Writing a repeated object key returns `DuplicateKey` at that key's wire path.
4. r[std-json.write-error.protocol] An invalid writer call sequence returns `InvalidCall` at its wire path, with what the writer expected.
5. r[std-json.write-error.protocol-cases] Invalid sequences include zero or multiple root values, missing or stale keys, keys outside objects, unmatched or mismatched ends, and unfinished containers.
6. r[std-json.write-error.first] A writer retains its first error even when a handwritten serializer discards callback results.
7. r[std-json.write-error.equivalence] `to_json`, `encode` and `encode_pretty` return the same write error and path for the same serialization call sequence.
8. r[std-json.write-error.paths] A write-error path starts with `$` and uses the existing wire member and item-index path notation.
9. r[std-json.write-error.duplicate-display] `DuplicateKey(path)` displays `duplicate JSON key at PATH`.
10. r[std-json.write-error.tagged-display] `InvalidTaggedPayload(path)` displays `internally tagged payload must write an object at PATH`.
11. r[std-json.write-error.flatten-display] `InvalidFlatten(path)` displays `PATH: can only flatten structs and maps`.
12. r[std-json.write-error.call-display] `InvalidCall(path, expected)` displays `invalid serialization call at PATH: expected EXPECTED`.
13. r[std-json.write-error.rest-collision] A rest key colliding with an ordinary member's wire name returns `DuplicateKey`, even when that member is omitted.
14. r[std-json.write-error.absent-flatten] An absent flattened member reserves its derived static keys, including nested flattening and renames; a rest collision returns `DuplicateKey`.
15. r[std-json.write-error.dynamic-flatten] An absent flattened map or a target without derived key metadata reserves no static keys; emitted duplicate keys remain errors.
16. r[std-json.write-error.flatten] Flattening a non-null scalar or list returns `InvalidFlatten`, retaining the containing object's wire prefix followed by flattened source names separated by `: `.


> **Why.** A JSON write reports values and calls that cannot round-trip;
> silently dropping a root value or writing a duplicate key loses data.
> Errors are values, as in `serde_json` and Go's `encoding/json`.

### Derived Deserialize

JSON reads the form that it writes for a derived `Serialize`:

| Text read as a `Shape` | Result |
| --- | --- |
| `"Empty"` or `{"Empty":{}}` | `.Ok(Shape.Empty)` |
| `{"Circle":7}` | `.Ok(Shape.Circle(7))` |
| `{"Point":[4,5]}` | `.Ok(Shape.Point(4, 5))` |
| `{"Rect":{"height":3,"width":2,"z":0}}` | `.Ok(Shape.Rect(2, 3))` |
| `"Rect"` | `.Err(MissingField("$.Rect.width"))` |
| `"Hexagon"` | `.Err(UnknownVariant("$", "Hexagon"))` |
| `{"Rect":3}` | `.Err(WrongType("$.Rect", "object"))` |
| `{"Point":[4]}` | `.Err(WrongType("$.Point", "array of 2 items"))` |
| `{"Point":{"_0":4,"_1":5}}` | `.Err(WrongType("$.Point", "array of 2 items"))` |
| `{"Rect":{},"Empty":{}}` | `.Err(WrongType("$", "variant"))` |

1. r[std-json.derive.from-json.inverse] A derived `Deserialize` reads the form that a derived `Serialize` writes for the same type.
2. r[std-json.derive.from-json.data] A struct reads an `Object`. Any other value is a `WrongType`.
3. r[std-json.derive.from-json.member-wire-name] It reads each built member in declaration order from its wire key, ending on the first error with that wire name's path segment.
4. r[std-json.derive.from-json.unknown] A key that names no member is ignored.
5. r[std-json.derive.from-json.missing] A missing key reads as `null`: the member's type reads `Json.Null`. When that read fails, the error is a `MissingField` at the path of the missing key.
6. r[std-json.derive.from-json.default] A missing key of a member that declares a default gives that default, and the member is not read, so it is never a `MissingField`. The serde reader reports the key absent through [`is_absent`](serde.md#r-std-serde.read.absent).
7. r[std-json.derive.from-json.null-present] A key whose value is `null` is not missing: the member reads `Json.Null` even when it declares a default, so a `T?` member gets `.None`.
8. r[std-json.derive.from-json.enum] An enum accepts a `Text` or a single-key `Object`. The text or key names the variant. Other enum inputs give `WrongType`.
9. r[std-json.derive.from-json.name-only] A `Text` reads as an `Object` whose one key is that text and whose value is an empty `Object`.
10. r[std-json.derive.from-json.unknown-variant] A name that is not a variant of the enum is an `UnknownVariant` at the enum value's path.
11. r[std-json.derive.from-json.included-payload-form] A variant payload has the form selected by the members included in its serde view. A variant with no included positional member and no named member reads the name-only form. One included positional member and no named member reads its direct value. Several included positional members and no named member read an `Array` of exactly that included length.

    A named or mixed variant reads an `Object`. A wrong payload shape or tuple length is a `WrongType` at the variant-name path segment. Object members read as a struct's do under that segment.

```text type-fragment
use std.encoding.json.{decode, JsonError}
use std.encoding.{Serialize, Deserialize}

@derive(Serialize, Deserialize)
enum Shape:
    Circle(u32)
    Rect(width: i32, height: i32)
    Point(i32, i32)
    Mixed(i32, label: string)
    Empty

fn read(text: string) -> Result[Shape, JsonError]:
    decode::[Shape](text)

fn shape_of(text: string) -> string:
    match read(text):
        .Ok(Shape.Empty) => "empty"
        .Ok(_) => "a shape with members"
        .Err(error) => "$error"
```

A missing key takes the member's declared default first. With no default,
a `T?` member reads `.None`, and any other member is a `MissingField`:

| Text read as a `Server` | Result |
| --- | --- |
| `{"host":"db1"}` | `.Ok(Server { host: "db1", port: 8080, banner: .Some("hi"), note: .None })` |
| `{"host":"db1","port":5432,"banner":null}` | `port` 5432, `banner` `.None` |
| `{"port":5432}` | `.Err(MissingField("$.host"))` |
| `{"host":"db1","port":null}` | `.Err(WrongType("$.port", "u16"))` |

```text type-fragment
use std.encoding.json.{decode, JsonError}
use std.encoding.Deserialize

@derive(Deserialize)
struct Server:
    host: string
    port: u16 = 8080
    banner: string? = .Some("hi")
    note: string?

fn load(text: string) -> Result[Server, JsonError]:
    decode::[Server](text)   # {"host":"db1"} gives port 8080
```

> **Note.** A missing `T?` member reads as `.None` unless it declares a default.
> A missing `Json` member reads as `null`.
> Members of other standard types must be present or declare defaults.

> **Why.** Ignoring unknown keys by default lets a reader accept output from a newer writer, as in `serde`.
> A missing optional reads as absent, as with `serde`'s `Option`.
> Declared defaults fill missing keys, like `#[serde(default)]` or Go's `json.Unmarshal` into a prefilled struct.
> A configuration file can therefore omit values the type already supplies.
>
> An explicit `null` is a value, so the reader reads it.

## Decoding A Stream

`decode_stream` reads JSON texts one after another from a
[`Read`](io.md#reading-in-chunks) source, as `jq` reads its input, so a
program holds one value at a time:

```text complete
use std.console.{ConsoleInput, stdin}
use std.encoding.json.{Json, StreamError, decode_stream}

fn count_values!() -> usize $ ConsoleInput:
    let mut values = decode_stream(stdin())
    let count: usize = 0
    while true:
        let next: Result[Json, StreamError]? = values.next!()
        match next:
            .Some(.Ok(_)) => count = count + 1
            _ => break
    count
```

```text type-fragment
pub enum StreamError:
    Read(error: IoError)
    Json(error: JsonError)

pub fn decode_stream[R < Read](source: R) -> JsonStream[R]
```

1. r[std-json.stream.decl] `std.encoding.json` declares `decode_stream`, `JsonStream[R < Read]` with private fields, and `StreamError`. Code imports them, as in `use std.encoding.json.{StreamError, decode_stream}`.
2. r[std-json.stream.next] `next![T < Deserialize](&mut self) -> Result[T, StreamError]?` reads the next JSON text from the source and decodes it as `decode::[T]` would. It returns `.None` once only whitespace is left.
3. r[std-json.stream.separators] Optional JSON whitespace separates texts. A container or string ends at its closing byte. Other values end at the next whitespace or structural byte, or at the end of the source.
4. r[std-json.stream.chunks] How the source splits its bytes into chunks changes no result.
5. r[std-json.stream.error] `StreamError` implements `Debug`, `Eq`, and `Display`. `Read(error)` is a failed read of the source, and `Json(error)` a value that did not decode.
6. r[std-json.stream.position] A syntax error's `position` counts bytes from the start of the source. A source ending inside a value gives `UnexpectedEnd` at the source's length. Invalid UTF-8 gives `UnexpectedCharacter` at the first bad byte.
7. r[std-json.stream.after-error] After `next!` returns an error, every later `next!` returns `.None`.
8. r[std-json.stream.cost] The stream holds one chunk of the source and the bytes of one value. Each byte is scanned once to find where its value ends and once to decode it.

> **Why.** A filter over a long stream, such as `jq`'s inputs, must not
> hold the whole input. Go's `json.Decoder` and serde_json's
> `StreamDeserializer` frame each value first; ending after an error is
> serde_json's rule, since the stream's position is lost.

See also: [Encoding](encoding.md#decode-errors), [Io](io.md), [Num](num.md#integer-parsing), [Collections](collections.md#map-methods), [Numeric Display](../lang/04-type-system.md#numeric-display), [Map Lookup And Order](../lang/04-type-system.md#lookup-and-order), [Serialization](../lang/14-annotations.md#serialization), [Serde](serde.md), [Derived Hashing](hash.md#derived-hashing).
