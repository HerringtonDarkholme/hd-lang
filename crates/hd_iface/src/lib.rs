#![forbid(unsafe_code)]
//! `hd_iface`: a unit's interface, as hd's resolver
//! (`selfhost/src/resolve`) gives it and the Rust stages read it
//! (`crates/hd_iface/DESIGN.md` §4.9 to §4.13, `docs/compiler/data-structures.md`
//! §3.15): its tables and encodings, and impl tables for the solver.

pub mod iface;
pub mod known;
pub use iface::{Items, Names, Row, ty_parts};
pub use known::{KnownItems, PRELUDE};
