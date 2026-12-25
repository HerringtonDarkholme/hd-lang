//! `hd_iface`'s integration tests as one binary. Each separate test binary is a
//! full debug link of the compiler, so one per crate is the cheap layout.

mod const_generics;
mod error_queries;
mod iface_codec;
mod known_items;
mod resolved;
mod show_ty;
mod source_queries;
mod trait_queries;
