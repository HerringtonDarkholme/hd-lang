# Learn hd-lang in 10 Minutes

hd-lang is a statically typed, indentation-based language that compiles to
WebAssembly with values in linear memory and reference counting plus cycle
collection. It is designed for code that AI agents write and humans review:
types sit at the boundaries, dependencies are declared in signatures, and
suspension points are marked at every call.

This page is the syntax on one page, by example. Every `hd` block checks with
the compiler; `text` blocks are fragments that need the declarations around
them in a real program. Each topic links to its page of the
[tour](../tour/01-hello.md), where you run and change the code; the
[specification](../../spec/README.md) is the normative reference.

To run the examples on your machine, install `hd` (macOS and Linux; for
Windows, see [Install](COMMANDS.md#install)):

```sh
curl -fsSL https://raw.githubusercontent.com/HerringtonDarkholme/hd-lang/main/install.sh | sh
```

Or press **Run** in the [tour](../tour/01-hello.md) to run them in your browser.

## Hello

A file can start with plain top-level statements. `#` starts a comment.

```hd
# hello.hd
println("hello, hd-lang")
```

Blocks open with a header that ends in `:`, followed by an indented body or a
same-line body. `$ Console` is a requirement row: the function may print.

```hd
fn greet(name: string) -> void $ Console:
    println("hello, $name")

fn shout(name: string) -> void $ Console:
    println(name.upper())

greet("Ada")
```

A program that reads input or files makes bang calls, such as `read_line!()`,
and only a `!` function may make them, so its entry point is `main!`
([tour: suspension](../tour/16-suspension.md)):

```text
use std.console.{ConsoleInput, read_line}

pub fn main!() -> Result[void, ConsoleError] $ Console + ConsoleInput:
    let words: usize = 0
    while true:
        line := match read_line!()?:
            .Some(text) => text
            .None => break
        words = words + line.split_whitespace().count()
    $.use(Console).write_sync("words: $words\n")
```

## Bindings, Numbers, and Strings

`:=` binds a name that cannot be reassigned. `let` declares a variable that
can be ([tour: values and bindings](../tour/02-values-and-bindings.md)).

```hd
name := "Ada"
let attempts = +0
attempts = attempts + 1
```

Numbers have explicit widths: `i8` to `i64`, `u8` to `u64`, `usize` for
lengths and indices, `f32`, and `f64`. A plain integer literal takes its type
from its uses; with none, it is `usize`, or `i32` when written with a sign,
as `+5`. Conversions are calls, and none is implicit. Strings interpolate
`$name` and `${expression}`, are UTF-8 bytes, and slice with byte offsets
([tour: values and bindings](../tour/02-values-and-bindings.md)).

```text
use std.text.r

let big: i64 = 9000
narrow := i16(big)
mask := 0xFF_00
initial := 'A'
summary := "User ${user.name} has ${posts.len()} posts"
first := summary.slice(0, 4)
pattern := r"\d+ costs $5"
```

## Collections

`List[T]` and `Map[K, V]` come from the prelude, and tuples are built in.
Comprehensions put the clauses before `=>` and the produced value after it.
A list you will change is a `let mut` variable, and a list is a value, so
`b := a` copies it ([tour: collections](../tour/04-lists-maps-and-loops.md)).

```hd
names := ["Ada", "Grace", "Linus"]
scores := { "Ada": 10, "Grace": 12 }
let (x, y) = (10, 20)
long_names := [for name in &names if name.len() > 3 => *name]
total := scores.get(&"Ada").copied().unwrap_or(0)
let mut todos: List[string] = []
todos.push("buy milk")
```

## Functions

Parameters and results are typed, and the last expression is the value.
Parameters may have defaults, and calls may name arguments. Closures use the
same `fn` syntax, generic parameters go in square brackets, and a bound is
written with `<` ([tour: functions](../tour/03-functions.md),
[traits and generics](../tour/09-traits-and-generics.md)).

```hd
fn connect(host: string, port: i32 = 443) -> string:
    if host == "":
        return "no host"
    "$host:$port"

connect("localhost", port=8080)
inc := fn(x: i32) -> i32: x + 1

fn show[T < Display](value: T) -> string:
    value.to_string()
```

A pipe feeds a value into the next step, and `_` marks where it goes
([tour: functions and pipes](../tour/03-functions.md)):
`cents |> discounted(_, 10) |> format`.

### Inlining and cold paths

A URL validator calls its tiny prefix test on every request, while malformed
input is rare. Inlining changes that code layout, never program behavior.
Import `inline` or `cold` from `std.meta`. `@inline(.Always)` asks the
compiler to copy a copyable function at each direct call even past its normal
size and reference rules; an uncopyable function is an
`inline-always-uncopyable` error.
`@inline(.Never)` keeps a body out of its callers, and `@cold` additionally
routes each direct call through the function table. Bare `@inline` is
`@inline(.Auto)`.

```hd
use std.meta.{cold, inline}

@inline(.Always)
fn has_scheme(text: string) -> bool:
    text.starts_with("https://") || text.starts_with("http://")

@cold
fn malformed_url(text: string) -> string:
    "invalid URL: $text"

fn validate_url(text: string) -> Result[string, string]:
    if has_scheme(text): .Ok(text) else: .Err(malformed_url(text))
```

## Control Flow

The whole list: `if`, `match`, `for`, `while`, `break`, `continue`, and
`else` on a loop. There is no `loop`; write `while true:`. `if`, `match`, and
loops with `else` are expressions, and a `match` must be exhaustive
([tour: functions](../tour/03-functions.md),
[lists, maps, and loops](../tour/04-lists-maps-and-loops.md)).

```text
label := if score >= 90: "excellent" else: "passing"

found := for name in names:
    if name.starts_with("G"):
        break name
else:
    "nobody"
```

`if let` runs its body when a value matches one pattern, and `while let`
repeats while it does:

```text
if let .Some(nickname) = user.nickname:
    println("hi, $nickname")

while let .Some(job) = queue.pop():
    run(job)
```

`defer(action)` from `std.ops` registers a callback that runs when the
enclosing block exits.

## Data and Mutability

`struct` declares a record, which is a value: `b := a` copies it, and
changing one never changes the other. A field may have a default, and `...`
copies a value with changes. `let mut` marks a variable whose fields change
in place. Sharing is written: `&T` reads a value where it lives with no
copy, `&mut T` also writes it, and `&mut draft` lends a `let mut` variable
to a callee. If the callee [returns a reference](WORKING_WITH_DATA.md#returning-a-reference-through-a-box)
into the variable, the borrow lasts through the result’s last use.
`box(User { ... })` makes a new object that every holder of the reference
shares
([tour: structs](../tour/06-structs.md),
[references](../tour/07-references.md)).

```hd
struct User:
    id: string
    email: string
    nickname: string? = .None

fn normalize(user: &mut User) -> void:
    user.email = user.email.trim().lower()

fn label(user: &User) -> string:
    "${user.id} <${user.email}>"

let mut draft = User { id: "u2", email: " Grace@Example.com " }
normalize(&mut draft)
renamed := User { ...draft, nickname: "grace" }
println(label(&renamed))
```

## Enums, Optionals, and Errors

An `enum` is a closed set of variants, which may carry fields. `.Variant`
names one where the type is known. `==` on an enum needs `@derive(Eq)`
([tour: enums](../tour/08-enums-and-match.md)).

```hd
enum Shape:
    Circle(radius: f64)
    Rect(width: f64, height: f64)

fn area(shape: Shape) -> f64:
    match shape:
        .Circle(radius) => 3.14159 * radius * radius
        .Rect(width, height) => width * height
```

`T?` is `Option[T]`: `.Some(value)` or `.None`. `Result[T, E]` is
`.Ok(value)` or `.Err(error)`. Postfix `?` unwraps, or returns the `.None` or
`.Err` from the current function. `@error` writes an error enum's messages
and conversions ([tour: absence and failure](../tour/10-absence-and-failure.md),
[typed errors](../tour/11-typed-errors.md)).

```hd
@error
enum ConfigError:
    @error("config not found: $path")
    Missing(path: string)

fn read_config(path: string) -> Result[string, ConfigError]:
    .Err(ConfigError.Missing(path))

fn port(path: string) -> Result[string, ConfigError]:
    text := read_config(path)?
    .Ok(text.trim())
```

## Traits

A trait lists methods, and each implementation is explicit. A bound
dispatches statically; a trait value, `&dyn Trait` or `&mut dyn Trait`,
dispatches dynamically and is always written with its `&`. `@derive` writes
standard implementations ([tour: traits and generics](../tour/09-traits-and-generics.md),
[derivation](../tour/12-derivation.md)).

```text
trait Describe:
    fn describe(&self) -> string

impl Describe for User:
    fn describe(&self) -> string:
        self.email

@derive(Eq, Hash)
struct Point:
    x: i32
    y: i32
```

Typed derivation is ordinary library code over `std.meta`. Its `Field`,
`Variant`, `Members`, and `Key` values are read-only handles to per-type
metadata that lives for the whole program. Passing a handle copies the small
reference, not the member or variant metadata it names.

## Requirements and Suspension

A row after `$` lists the traits a function needs. `$.use` retrieves a
provider and `$.with` supplies one for a block, as a box around a new
object (`box(FixedClock { at: 42 })`), so a test installs a fake
([tour: requirements](../tour/15-requirements.md)). A name ending in `!`
can suspend, and so does every call to it
([tour: suspension](../tour/16-suspension.md)).

```text
trait Clock:
    fn now(&self) -> i64

fn stamp(message: string) -> string $ Clock:
    "${$.use(Clock).now()}: $message"

$.with(Clock=box(FixedClock { at: 42 })):
    println(stamp("ready"))
```

## Modules, Tests, and Packages

Each file is a module named by its path under `src/`, and declarations are
private unless marked `pub`. A folder's modules are private to the folder too:
its `mod.hd` re-exports what other code may use, as `pub use pkg.user.{types}`
in `src/user/mod.hd`. `use` roots are `pkg`, `std`, `dep`, `self`, and
`super` ([tour: modules](../tour/14-modules.md)). A file's tests live in a
`tests:` block ([tour: tests](../tour/13-tests.md)).

```text
use pkg.user.types.{User, UserId}

pub fn main!() -> Result[void, ConsoleError] $ Console:
    let mut console = $.use(Console)
    console.write_sync("starting\n")?
    .Ok(())

tests:
    it("stamps with the fixed clock"):
        $.with(Clock=box(FixedClock { at: 1 })):
            assert_equal(stamp("go"), "1: go", reason="uses the provider")
```

After `hd add ../money`, another package's public names are `dep.money`
([tour: modules and packages](../tour/14-modules.md),
[Packages And Dependencies](WORKING_WITH_DATA.md#packages-and-dependencies)):

```text
use dep.money.{of_cents, show}

pub fn main() -> void $ Console:
    println("total: ${show(of_cents(1250))}")
```

## The Prelude

These names need no `use` in any module ([Prelude](../../spec/lang/10-modules.md#prelude)):

| Kind | Names |
| --- | --- |
| Types | `bool`, `i8` to `i64`, `u8` to `u64`, `usize`, `f32`, `f64`, `char`, `string`, `void`, `never`, `List`, `Map`, `Any`, `AnyVal`, `AnyRef`, `Option`, `Result` |
| Traits | `Display`, `Debug`, `Eq`, `PartialOrd`, `Ord`, `Hash`, `Iterator`, `Iterable` |
| Other types | `Ordering`, `Console`, `ConsoleError`, `Suspend` |
| Functions | `println`, `panic`, `debug`, `dbg` |
| Tests only | `it`, `assert`, `assert_equal` |

Everything else is imported: `From`, `Error`, `Inspectable`, `block_on`,
`Hasher`, `Poll`, `PollContext`, `Waker`, `ConsoleInput`, `read_line`, and
the `fs`, `time`, and `text` helpers. `@derive`, `@error`, and the other intrinsic annotations need no
import.

## Common String Methods

A string is UTF-8 bytes, so `len()` counts bytes. The rest of the methods
are in the [text module](../../spec/std/text.md).

| Method | Result |
| --- | --- |
| `s.len()` | byte count, `usize` |
| `s.is_empty()` | `bool` |
| `s.chars()` | an iterator of `char`; `for c in s.chars()` |
| `s.lines()` | `Lines`, a lazy iterator without line endings |
| `s.split(",")` | `Split`, a lazy iterator keeping empty pieces |
| `s.split_whitespace()` | `SplitWhitespace`, a lazy iterator of words |
| `s.split_once("=")` | `(string, string)?` around the first match |
| `s.trim()`, `s.trim_start()`, `s.trim_end()` | `string` |
| `s.lower()`, `s.upper()` | `string` |
| `s.contains(t)`, `s.starts_with(t)`, `s.ends_with(t)` | `bool` |
| `s.find(t)` | byte offset, `usize?` |
| `s.replace(old, new)` | `string` |
| `s.strip_prefix(t)`, `s.strip_suffix(t)` | the rest, `string?` |
| `s.count(t)` | non-overlapping matches, `usize` |
| `s.pad_start(width)`, `s.pad_end(width)` | `string` |
| `s.repeat(n)` | `string` |

To build text in a loop, use a `StringBuilder` or `join`. Each copies
every byte once. `out = out + piece` copies all of `out` again on every
pass, as Go's `s += t` does.

```hd
use std.text.StringBuilder

fn csv(cells: List[string]) -> string:
    out := StringBuilder::new()
    for cell in cells:
        out.push(cell)
        out.push(";")
    out.build()
```

`cells.join(";")` builds the same text without the trailing separator.

A format spec after a `:` pads and formats one interpolated value, in Rust's
grammar: fill, align and width for any value, `+`, `0` and `,` for numbers,
`.N` digits after a float's point or a string's first N characters, and
`x`, `X`, `o`, `b` for integers. `$w` takes the width from a `usize`. A wrong
option is a build error, and an inline `if` inside `${}` needs parentheses
([format specs](../../spec/lang/05-expressions.md#format-specs)).

```hd
fn row(name: string, width: usize, ms: f64, size: u64) -> string:
    "${name:<$width} ${ms:>8.2} ms ${size:>12,} B"
```

## Format And Lint

`hd fmt` has one canonical style, like `gofmt`: four-space indentation, a
100-column width, and no style settings. It formats a package in place;
`hd fmt --check` writes nothing and lists files that differ.

`hd check`, `hd build`, `hd test`, the REPL, and the playground report errors
only. Run `hd lint` when you want optional advice. Lints default to their
registered level and can be selected explicitly, for example
`hd lint --deny redundant-let-mut` or `hd lint --allow unused-local-binding`.

## Where Next

- The [tour](../tour/01-hello.md) runs each topic in the browser.
- [Working With Data](WORKING_WITH_DATA.md) shows everyday jobs: JSON
  config, files, [reusable timeout and retry policies](WORKING_WITH_DATA.md#composing-reusable-policies),
  wiring a program, and packages.
- The [Language Overview](OVERVIEW.md) covers the purpose and priorities of
  the design.
- The [specification](../../spec/README.md) is the precise reference, starting
  with the [Type System](../../spec/lang/04-type-system.md) and
  [Requirements and Suspension](../../spec/lang/11-requirements-and-suspension.md).
