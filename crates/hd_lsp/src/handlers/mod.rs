//! One module per request. A handler is a pure function over what an
//! analysis found ([`Found`](crate::analysis::Found)) or over a document's
//! text; the [`Server`](crate::server::Server) runs the analysis and finds
//! the document.

pub mod completion;
pub mod definition;
pub mod formatting;
pub mod hover;
pub mod references;
