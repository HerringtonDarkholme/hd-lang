# Module `std.encoding.json`

Read and write JSON text.

std.encoding.json.Json  pub enum Json  A JSON value of any shape: `Null`, `Bool`, `std.encoding.json.Number`, `Text`, `Array` or `Object`.
std.encoding.json.JsonObject  pub struct JsonObject  The members of a JSON object, in the order they were added.
std.encoding.json.JsonObjectIter  pub struct JsonObjectIter  A cursor over the members of a JSON object, in insertion order.
std.encoding.json.Number  pub struct Number  A JSON number that stays exact for whole numbers up to 64 bits.
std.encoding.json.JsonError  pub enum JsonError  Why reading JSON failed.
std.encoding.json.JsonWriteError  pub enum JsonWriteError  Why writing JSON failed: the value has no JSON form.
std.encoding.json.parse  pub fn parse(text: string) -> Result[Json, JsonError]  Reads JSON text into an untyped `std.encoding.json.Json` value, or returns the first error.
std.encoding.json.to_json  pub fn to_json[T < Serialize](value: T) -> Result[Json, JsonWriteError]  Converts a value to a `std.encoding.json.Json` tree, or returns the first write error.
std.encoding.json.from_json  pub fn from_json[T < Deserialize](value: Json) -> Result[T, JsonError]  Converts a `std.encoding.json.Json` tree to a value of type `T`, or returns the first error.
std.encoding.json.encode  pub fn encode[T < Serialize](value: T) -> Result[string, JsonWriteError]  Writes `value` as compact JSON text, with no spaces.
std.encoding.json.encode_pretty  pub fn encode_pretty[T < Serialize](value: T, indent: usize = 2) -> Result[string, JsonWriteError]  Writes `value` as indented, multi-line JSON text, `indent` spaces per level (two by default).
std.encoding.json.decode  pub fn decode[T < Deserialize](text: string) -> Result[T, JsonError]  Reads JSON text into a value of type `T`, or returns the first error.
std.encoding.json.StreamError  pub enum StreamError  Why a `std.encoding.json.JsonStream` stopped: reading the source failed (`Read`), or a value in it was not valid for the type (`std.encoding.json.Json`).
std.encoding.json.decode_stream  pub fn decode_stream[R < Read](source: R) -> JsonStream[R]  Starts reading a source that holds many JSON values one after another.
std.encoding.json.JsonStream  pub struct JsonStream[R < Read]  A reader that decodes consecutive JSON values from a source; `std.encoding.json.decode_stream` makes one.
