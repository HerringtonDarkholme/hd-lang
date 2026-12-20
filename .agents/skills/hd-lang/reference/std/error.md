# Module `std.error`

The error trait, the chain of causes behind an error, and a report to print.

Every error in hd implements [`Error`]: it has a message (its `Display`
text) and may name the error that caused it, its source. Declare your own
errors with `@error` on an enum, and let `?` convert one error into another
with `@from`. This module is for what you do with an error afterwards: walk
its chain of causes with [`dyn.chain`] and [`dyn.root_cause`], find a cause of a given
type with [`dyn.find`], and turn it into a printable [`ErrorReport`] with
[`report_of`]. Expected failures are `Result` values; use `panic` only for
states that cannot happen.

Most code never calls anything here. An `@error` enum and `?` are enough,
and `main` prints the report for you. Use [`message`] for a one-off error
with just a text.

## Examples

```hd
use std.error.{Error, message, report_of}

error := message("could not start")
assert_equal(error.to_string(), "could not start")
assert_equal(error.chain().len(), 1)
report := report_of(error)
assert_equal(report.message, "could not start")
assert(report.sources.is_empty())
```

<a id="ErrorReport"></a>
## `ErrorReport`

```hd
pub struct ErrorReport:
    pub message: string
    pub sources: List[string]
```

A snapshot of an error's message and the messages of its causes.

It holds only text, so it can cross a task or program boundary where the
error itself cannot. `Display` writes the message, then one `source:` line
per cause, which is what `main` prints for an error.

### Examples

```hd
use std.error.ErrorReport

report := ErrorReport { message: "load failed", sources: ["file not found"] }
assert_equal("$report", "load failed\nsource: file not found")
```

<a id="ErrorReport.message"></a>
### `ErrorReport.message`

```hd
pub message: string
```

The error's own message.

<a id="ErrorReport.sources"></a>
### `ErrorReport.sources`

```hd
pub sources: List[string]
```

The messages of the error's sources, in chain order.

<a id="Error"></a>
## `Error`

```hd
pub trait Error < Display & Inspectable:
    fn source(&self) -> (&dyn Error)?
```

The trait of every error: a message you can show, and an optional cause.

You do not implement it by hand. Put `@error` on an enum or struct and give
each variant a message with `@error("...")`; the message can use the
variant's fields, as in `"port $port is out of range"`. Mark a field with
`@from` to convert from another error with `?`, or `@source` to keep it as
the cause. [`Error.source`] returns that cause, or `.None`.

### Examples

```hd
use std.error.{Error, message}

error := message("disk full")
assert_equal(error.source().is_none(), true)
assert_equal("$error", "disk full")
```

<h3 id="Error.source"><code>fn source(&amp;self) -&gt; (&amp;dyn Error)?</code></h3>

The error this one wraps, borrowed from it, or `.None`.

<a id="report_of"></a>
## `report_of`

```hd
pub fn report_of(error: &dyn Error) -> ErrorReport
```

Returns the report of `error`: its message and the messages of its causes.

Use it to log an error or to send it somewhere as plain text.

### Examples

```hd
use std.error.report_of

@derive(Debug, Eq)
@error("disk full")
struct DiskFull:
    free: i64

@error
enum SaveError:
    @error("cannot save $path")
    Write(path: string, @source cause: DiskFull)

@error
enum SyncError:
    @error("sync failed")
    Save(@from cause: SaveError)

report := report_of(&SyncError.Save(SaveError.Write("notes.txt", DiskFull { free: 0 })))
assert_equal(report.to_string(), "sync failed\nsource: cannot save notes.txt\nsource: disk full")
assert_equal(report.message, "sync failed")
assert_equal(report.sources, ["cannot save notes.txt", "disk full"])
```

<a id="message"></a>
## `message`

```hd
pub fn message(text: string) -> *dyn Error
```

Returns an error whose message is `text` and that has no cause.

Use it in a script or `main` that only reports and stops, when a full
`@error` enum is more than you need. Return it as `Result[T, *dyn Error]`.

### Examples

```hd
use std.error.{Error, message}

fn check(ok: bool) -> Result[void, *dyn Error]:
    if !ok:
        return .Err(message("check failed"))
    .Ok(())

assert_equal(check(true).is_ok(), true)
assert_equal(check(false).unwrap_err().to_string(), "check failed")
```

Reference: [std.error](https://herringtondarkholme.github.io/hd-lang/std/error.html)
