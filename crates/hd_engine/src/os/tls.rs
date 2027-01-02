//! TLS over a connected socket, by the system's own library: the C of `tls/`, which
//! std calls by name (`lib/std/rt/tls.hd`). `tls/tls.h` says what each function does.

use std::ffi::c_void;

unsafe extern "C" {
    pub fn hd_tls_connect(
        socket: isize,
        host: *const u8,
        host_len: usize,
        alpn: *const u8,
        alpn_len: usize,
        ca: *const u8,
        ca_len: usize,
        cert: *const u8,
        cert_len: usize,
        key: *const u8,
        key_len: usize,
    ) -> *mut c_void;
    pub fn hd_tls_accept(
        socket: isize,
        cert: *const u8,
        cert_len: usize,
        key: *const u8,
        key_len: usize,
    ) -> *mut c_void;
    pub fn hd_tls_read(tls: *mut c_void, to: *mut u8, len: usize) -> i64;
    pub fn hd_tls_write(tls: *mut c_void, from: *const u8, len: usize) -> i64;
    pub fn hd_tls_close(tls: *mut c_void);
}

/// The address of the function `name` of these. The linker of the system does not
/// know them: they are in this program, not in a library.
pub(super) fn function(name: &str) -> Option<usize> {
    Some(match name {
        "hd_tls_connect" => hd_tls_connect as *const () as usize,
        "hd_tls_accept" => hd_tls_accept as *const () as usize,
        "hd_tls_read" => hd_tls_read as *const () as usize,
        "hd_tls_write" => hd_tls_write as *const () as usize,
        "hd_tls_close" => hd_tls_close as *const () as usize,
        _ => return None,
    })
}
