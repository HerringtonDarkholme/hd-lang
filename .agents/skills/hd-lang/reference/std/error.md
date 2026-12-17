# Module `std.error`

Errors: the trait `Error`, its source chain, `ErrorReport`, and `Result.context`.

## Structs

- [`ErrorReport`](#ErrorReport): A boundary-safe report of an error: its message and the messages of its sources.

## Traits

- [`Error`](#Error): The standard error trait: a displayable, inspectable failure that may name its source.

## Functions

- [`report_of`](#report_of): Builds the boundary-safe report of `error`: its message, and its sources' messages.
- [`message`](#message): Makes an error whose `Display` text is `text` and that has no source.

<a id="Error"></a>
## `Error`

```hd
pub trait Error < Display & Inspectable:
    fn source(&self) -> (&dyn Error)?
```

The standard error trait: a displayable, inspectable failure that may name its source.
See [trait.error.module](spec/lang/09-traits.md#r-trait.error.module).

<a id="Error.source"></a>
### `Error.source`

```hd
fn source(&self) -> (&dyn Error)?
```

The error this one wraps, borrowed from it, or `.None`.
See [trait.error.reference-source](spec/lang/09-traits.md#r-trait.error.reference-source).

<a id="ErrorReport"></a>
## `ErrorReport`

```hd
pub struct ErrorReport:
    pub message: string
    pub sources: List[string]
```

A boundary-safe report of an error: its message and the messages of its sources.
See [std-error.report.sources-struct](spec/std/error.md#r-std-error.report.sources-struct).

<a id="ErrorReport.message"></a>
### `ErrorReport.message`

```hd
pub message: string
```

The error's own message.
See [std-error.report.message](spec/std/error.md#r-std-error.report.message).

<a id="ErrorReport.sources"></a>
### `ErrorReport.sources`

```hd
pub sources: List[string]
```

The messages of the error's sources, in chain order.
See [std-error.report.source-texts](spec/std/error.md#r-std-error.report.source-texts).

<a id="report_of"></a>
## `report_of`

```hd
pub fn report_of(error: &dyn Error) -> ErrorReport
```

Builds the boundary-safe report of `error`: its message, and its sources' messages.
See [std-error.report.of.reference-values](spec/std/error.md#r-std-error.report.of.reference-values).

<a id="message"></a>
## `message`

```hd
pub fn message(text: string) -> *dyn Error
```

Makes an error whose `Display` text is `text` and that has no source.
See [std-error.message.reference](spec/std/error.md#r-std-error.message.reference).

Reference: [std.error](spec/std/error.md)
