//! QBE as a C library (`vendor/qbe/qbe.h`), whose only user is
//! `hd_engine::compile::qbe`. It is a crate of its own so that an edit of the
//! engine does not compile it again, as `-sys` crates are.
#![allow(unsafe_code)]

use std::ffi::{c_char, c_int};

/// The hash of QBE's sources. Machine code that is kept depends on them.
pub const SOURCES: &str = env!("HD_QBE_SOURCES");

pub const SECTIONS: usize = 6;

/// `QbeSym`.
#[repr(C)]
pub struct Sym {
    pub name: *const c_char,
    pub id: u32,
    pub section: u32,
    pub global: u32,
    pub frame: u32,
    pub offset: u64,
    pub size: u64,
}

/// `QbeRel`.
#[repr(C)]
pub struct Rel {
    pub offset: u64,
    pub add: i64,
    pub sym: u32,
    pub section: u16,
    pub kind: u16,
}

/// `QbeLoc`: code from an offset on, and the location in the Wasm that it is
/// of.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Loc {
    pub offset: u32,
    pub wasm: u32,
}

/// `QbeObj`.
#[repr(C)]
pub struct Obj {
    pub section: [*const u8; SECTIONS],
    pub size: [u64; SECTIONS],
    pub align: [u32; SECTIONS],
    pub sym: *const Sym,
    pub rel: *const Rel,
    pub loc: *const Loc,
    pub syms: usize,
    pub rels: usize,
    pub locs: usize,
    pub cold_loc: *const Loc,
    pub cold_locs: usize,
}

unsafe extern "C" {
    pub fn qbe_compile_words(
        target: *const c_char,
        il: *const u32,
        count: usize,
        obj: *mut Obj,
    ) -> c_int;
    pub fn qbe_error() -> *const c_char;
    pub fn qbe_done();
}
