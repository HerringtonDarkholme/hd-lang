#![forbid(unsafe_code)]
//! `hd_host_abi`: the host ABI's wire codecs, package host contract schema,
//! C provider tables, shared host messages, and operation handles
//! (`crates/hd_run_wasmtime/DESIGN.md` §16.4, §17.1, §17.2).
//!
//! The host call table is `selfhost/src/host_abi/table.hd`, and mirrors std's
//! capability traits in `lib/std`. `tests/abi_model.rs` runs the hd program
//! that writes every file of the ABI model: `host/gen/abi.json`, the JS
//! host's `host/gen/abi.ts` and `host/gen/messages.ts`, the shared Rust
//! texts `src/messages.rs`, the Rust wire types `src/wire/types.rs` (feature
//! `wire`), and the wasmtime host's `hd_run_wasmtime/src/abi.rs`.
//!
//! The generators of a package's JavaScript glue, Rust companion and C
//! header are hd too (`selfhost/src/host_abi`), and `hd_stages::host_abi`
//! asks them.

pub mod c;
pub mod messages;
pub mod schema;
#[cfg(feature = "wire")]
pub mod wire;

/// An operation handle (§17.2): 20 bits of slot, 11 of generation; never negative.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Handle(pub u32);

impl Handle {
    pub const SLOT_BITS: u32 = 20;
    pub const GEN_BITS: u32 = 11;
    #[must_use]
    pub fn new(slot: u32, generation: u32) -> Handle {
        assert!(slot < (1 << Self::SLOT_BITS), "slot over 20 bits");
        Handle(((generation & ((1 << Self::GEN_BITS) - 1)) << Self::SLOT_BITS) | slot)
    }
    #[must_use]
    pub fn slot(self) -> u32 {
        self.0 & ((1 << Self::SLOT_BITS) - 1)
    }
    #[must_use]
    pub fn generation(self) -> u32 {
        self.0 >> Self::SLOT_BITS
    }
}

#[cfg(test)]
mod tests {
    use super::Handle;

    #[test]
    fn handles_pack_slot_and_generation() {
        let h = Handle::new(0xF_FFFF, 0x7FF);
        assert_eq!(h.slot(), 0xF_FFFF);
        assert_eq!(h.generation(), 0x7FF);
        assert!(i32::try_from(h.0).is_ok(), "never negative");
    }
}
