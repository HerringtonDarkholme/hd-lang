# Module `std.error`

Define errors, inspect their causes and prepare a report to print.

std.error.Error  pub trait Error < Display & Inspectable  The trait of every error: a message you can show, and an optional cause.
std.error.ErrorReport  pub struct ErrorReport  A snapshot of an error's message and the messages of its causes.
std.error.report_of  pub fn report_of(error: &dyn Error) -> ErrorReport  Returns the report of `error`: its message and the messages of its causes.
std.error.message  pub fn message(text: string) -> *dyn Error  Returns an error whose message is `text` and that has no cause.
