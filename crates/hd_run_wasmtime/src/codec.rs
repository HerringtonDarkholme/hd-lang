//! The exchange-buffer encoding of `crates/hd_run_wasmtime/DESIGN.md`
//! §17.4: `hd_host_abi::wire`, which a durable engine reads too. A value
//! that does not decode is the `host-contract` panic (`report_stop`).

pub use hd_host_abi::wire::{Dec, DecodeError, Enc, Handle, Wire, encode, encode_in};
