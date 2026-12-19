# Module `std.error`

Errors: the trait `Error`, its source chain, `ErrorReport`, and `Result.context`.

<a id="ErrorReport"></a>
## `ErrorReport`

```hd
pub struct ErrorReport:
    pub message: string
    pub sources: List[string]
```

A boundary-safe report of an error: its message and the messages of its sources.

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

The standard error trait: a displayable, inspectable failure that may name its source.

<h3 id="Error.source"><code>fn source(&amp;self) -&gt; (&amp;dyn Error)?</code></h3>

The error this one wraps, borrowed from it, or `.None`.

<a id="report_of"></a>
## `report_of`

```hd
pub fn report_of(error: &dyn Error) -> ErrorReport
```

Builds the boundary-safe report of `error`: its message, and its sources' messages.

<a id="message"></a>
## `message`

```hd
pub fn message(text: string) -> *dyn Error
```

Makes an error whose `Display` text is `text` and that has no source.

Reference: [std.error](https://herringtondarkholme.github.io/hd-lang/std/error.html)
