//! `resolve_trace` in a build without the Rust resolver, whose views it
//! prints: no run records one.

/// Never made: only the Rust resolver traces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolveTrace {}
