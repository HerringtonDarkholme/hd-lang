//! One module per request. A handler is a pure function over an analysis
//! [`Snapshot`](crate::analysis::Snapshot) or a document's text and the
//! request's position; the [`Server`](crate::server::Server) finds the
//! snapshot and the document. Handlers never run the driver.

pub mod code_action;
pub mod completion;
pub mod definition;
pub mod diagnostics;
pub mod formatting;
pub mod hover;
pub mod symbols;
