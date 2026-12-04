#![forbid(unsafe_code)]

pub mod paths;
pub use paths::{PathKind, PathTable, ShardedInterner, StablePath};
