//! Native I/O categories used by filesystem and process providers.

use std::io::{self, ErrorKind};

/// The most bytes that one read of a pipe, a device or a socket asks for.
pub(crate) const CHUNK: usize = 65536;

/// Rust classifies most native failures directly. Preserve access-refusal
/// categories for Windows errors which std currently leaves unclassified;
/// do not translate platform messages or reproduce another host's errno names.
#[must_use]
pub fn error_kind(error: &io::Error) -> ErrorKind {
    #[cfg(windows)]
    if error.raw_os_error().is_some_and(|code| {
        use windows_sys::Win32::Foundation::{
            ERROR_CANT_ACCESS_FILE, ERROR_ELEVATION_REQUIRED, ERROR_PRIVILEGE_NOT_HELD,
        };
        u32::try_from(code).is_ok_and(|code| {
            matches!(
                code,
                ERROR_CANT_ACCESS_FILE | ERROR_ELEVATION_REQUIRED | ERROR_PRIVILEGE_NOT_HELD
            )
        })
    }) {
        return ErrorKind::PermissionDenied;
    }
    error.kind()
}

/// Preserve a native byte-stream error's category and contextual message.
/// Cost: one kind dispatch and the caller's already-formatted message.
#[must_use]
pub fn io_error(error: &io::Error, message: String) -> crate::abi::IoError {
    use crate::abi::IoError;
    match error_kind(error) {
        ErrorKind::UnexpectedEof => IoError::UnexpectedEof,
        ErrorKind::NotFound => IoError::NotFound { message },
        ErrorKind::PermissionDenied => IoError::PermissionDenied { message },
        ErrorKind::Interrupted => IoError::Interrupted { message },
        ErrorKind::WouldBlock => IoError::WouldBlock { message },
        ErrorKind::TimedOut => IoError::TimedOut { message },
        _ => IoError::Other { message },
    }
}
