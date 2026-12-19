# Module `std.encoding.json`

JSON: the untyped `Json` value, its parser and writers, and typed `encode` and `decode`.

<a id="JsonObject"></a>
## `JsonObject`

```hd
pub struct JsonObject:
    # private fields omitted
```

The members of a JSON object, in insertion order.

`impl JsonObject`

<h3 id="JsonObject.new"><code>pub fn new() -&gt; JsonObject</code></h3>

Returns an object with no members.

<h3 id="JsonObject.len"><code>pub fn len(&amp;self) -&gt; usize</code></h3>

Returns the number of members.

<h3 id="JsonObject.is_empty"><code>pub fn is_empty(&amp;self) -&gt; bool</code></h3>

True exactly when the object has no members.

<h3 id="JsonObject.get"><code>pub fn get(&amp;self, key: string) -&gt; Json?</code></h3>

The value of `key`, or `.None` when the object has no such key.

<h3 id="JsonObject.contains_key"><code>pub fn contains_key(&amp;self, key: string) -&gt; bool</code></h3>

True exactly when the object has the key.

<h3 id="JsonObject.set"><code>pub fn set(&amp;mut self, key: string, value: Json) -&gt; void</code></h3>

Sets `key` to `value`. A new key goes last, and an existing key keeps its place.

<h3 id="JsonObject.remove"><code>pub fn remove(&amp;mut self, key: string) -&gt; Json?</code></h3>

Removes `key` and returns its value, or `.None` when the object has no such key. The other members keep their order.

<h3 id="JsonObject.keys"><code>pub fn keys(&amp;self) -&gt; List[string]</code></h3>

The keys, in insertion order.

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

`impl Number`

<h3 id="Number.from_i64"><code>pub fn from_i64(value: i64) -&gt; Number</code></h3>

Returns the integer `value` as a `Number`.

<h3 id="Number.from_u64"><code>pub fn from_u64(value: u64) -&gt; Number</code></h3>

Returns the integer `value` as a `Number`.

<h3 id="Number.from_f64"><code>pub fn from_f64(value: f64) -&gt; Number?</code></h3>

Returns the float `value` as a `Number`, or `.None` for a NaN or an infinity.

<h3 id="Number.as_i64"><code>pub fn as_i64(&amp;self) -&gt; i64?</code></h3>

The integer when it is in the `i64` range, and `.None` for a float.

<h3 id="Number.as_u64"><code>pub fn as_u64(&amp;self) -&gt; u64?</code></h3>

The integer when it is from zero up, and `.None` for a negative integer or a float.

<h3 id="Number.as_f64"><code>pub fn as_f64(&amp;self) -&gt; f64?</code></h3>

`.Some` of the float, or of the integer converted to the nearest `f64`.

<a id="JsonStream"></a>
## `JsonStream`

```hd
pub struct JsonStream[R < Read]:
    # private fields omitted
```

The JSON texts of a `Read` source, separated by optional whitespace; `next!` decodes the next one.

`impl JsonStream`

<h3 id="JsonStream.next"><code>pub fn next![T &lt; Deserialize](&amp;mut self) -&gt; Result[T, StreamError]?</code></h3>

Returns the next value as a `T`, its error, or `.None` at the end of the source or after an error.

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

`impl Json`

<h3 id="Json.pretty"><code>pub fn pretty(&amp;self, indent: usize = 2) -&gt; string</code></h3>

The pretty text of the value: each item of an array and each entry of an object on its own line, indented by `indent` spaces for each level of nesting (two by default).

<h3 id="Json.get"><code>pub fn get(&amp;self, key: string) -&gt; Json?</code></h3>

The value of `key` when the value is an `Object` with that key.

<h3 id="Json.at"><code>pub fn at(&amp;self, index: usize) -&gt; Json?</code></h3>

The item at `index` when the value is an `Array` and `index` is from 0 up to its length.

<h3 id="Json.as_text"><code>pub fn as_text(&amp;self) -&gt; string?</code></h3>

The string of a `Text` value.

<h3 id="Json.as_bool"><code>pub fn as_bool(&amp;self) -&gt; bool?</code></h3>

The value of a `Bool`.

<h3 id="Json.is_null"><code>pub fn is_null(&amp;self) -&gt; bool</code></h3>

`true` exactly for `Null`.

<h3 id="Json.as_i64"><code>pub fn as_i64(&amp;self) -&gt; i64?</code></h3>

The integer of a `Number` that is an integer in the `i64` range; a float, even `1.0`, gives `.None`.

<h3 id="Json.as_u64"><code>pub fn as_u64(&amp;self) -&gt; u64?</code></h3>

The integer of a `Number` that is an integer from zero up in the `u64` range; a float gives `.None`.

<h3 id="Json.as_f64"><code>pub fn as_f64(&amp;self) -&gt; f64?</code></h3>

The `f64` of any `Number`, an integer converted to the nearest `f64`.

<h3 id="Json.pointer"><code>pub fn pointer(&amp;self, path: string) -&gt; Json?</code></h3>

The value at the JSON Pointer `path` (RFC 6901), such as `/db/pool/0`, or `.None` when no value is there.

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

<a id="StreamError"></a>
## `StreamError`

```hd
pub enum StreamError:
    Read(error: IoError)
    Json(error: JsonError)
```

The error of a JSON stream: a read of its source failed, or a value did not decode.

<a id="parse"></a>
## `parse`

```hd
pub fn parse(text: string) -> Result[Json, JsonError]
```

Reads one JSON text, strictly as RFC 8259 defines it, and returns `.Ok` of the value or `.Err` of the first error.

<a id="to_json"></a>
## `to_json`

```hd
pub fn to_json[T < Serialize](value: T) -> Result[Json, JsonWriteError]
```

The `Json` that `value`'s `serialize` writes, or its first write error.

<a id="from_json"></a>
## `from_json`

```hd
pub fn from_json[T < Deserialize](value: Json) -> Result[T, JsonError]
```

The `T` that `T::deserialize` reads from `value`, or the first error it finds.

<a id="encode"></a>
## `encode`

```hd
pub fn encode[T < Serialize](value: T) -> Result[string, JsonWriteError]
```

The compact JSON text of `value`, or its first write error.

<a id="encode_pretty"></a>
## `encode_pretty`

```hd
pub fn encode_pretty[T < Serialize](value: T, indent: usize = 2) -> Result[string, JsonWriteError]
```

The pretty JSON text of `value`, with `indent` spaces per level (two by default), or its first write error.

<a id="decode"></a>
## `decode`

```hd
pub fn decode[T < Deserialize](text: string) -> Result[T, JsonError]
```

Reads a typed value from JSON text in one pass.

<a id="decode_stream"></a>
## `decode_stream`

```hd
pub fn decode_stream[R < Read](source: R) -> JsonStream[R]
```

Returns the cursor that decodes the JSON texts of `source` one at a time.

Reference: [std.encoding.json](https://herringtondarkholme.github.io/hd-lang/std/encoding/json.html)
