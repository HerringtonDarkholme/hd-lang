//! The Win32 calls of the Windows ownership check (#2569); the rule is
//! [`acl`](super::acl). A new directory or file gets the user as owner
//! and a protected DACL granting only the user, as Python's
//! `os.mkdir(path, 0o700)` does on Windows (`test_win32_mkdir_700`)
//! without its SYSTEM and Administrators ACEs.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    ERROR_LOCK_VIOLATION, ERROR_SUCCESS, GENERIC_WRITE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    GetSecurityInfo, SE_FILE_OBJECT, SetSecurityInfo,
};
use windows_sys::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, GetLengthSid, GetTokenInformation, OWNER_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_READ_ATTRIBUTES, LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx,
    READ_CONTROL, UnlockFileEx, WRITE_DAC, WRITE_OWNER,
};
use windows_sys::Win32::System::IO::OVERLAPPED;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use super::acl;

/// The running process's user SID.
#[allow(unsafe_code)]
#[must_use]
pub fn user() -> Option<Vec<u8>> {
    let mut token = null_mut();
    // SAFETY: a pseudo-handle that needs no closing, and an out pointer.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) } == 0 {
        return None;
    }
    // SAFETY: the call above opened `token`; it is closed once, on drop.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    // A `TOKEN_USER` and its SID of at most 68 bytes, pointer-aligned.
    let mut buffer = [0u64; 16];
    let mut len = 0;
    // SAFETY: `buffer` is writable for the 128 bytes passed.
    let read = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            128,
            &raw mut len,
        )
    };
    if read == 0 {
        return None;
    }
    // SAFETY: `buffer` now starts with a `TOKEN_USER` whose SID is in it.
    Some(unsafe { sid_bytes(buffer.as_ptr().cast::<TOKEN_USER>().read().User.Sid) })
}

/// A copy of the valid SID at `sid`.
#[allow(unsafe_code)]
unsafe fn sid_bytes(sid: PSID) -> Vec<u8> {
    // SAFETY: a valid SID is `GetLengthSid` bytes long.
    unsafe { std::slice::from_raw_parts(sid.cast::<u8>(), GetLengthSid(sid) as usize).to_vec() }
}

/// Whether `object`, opened with `READ_CONTROL`, is owned by `user` and
/// changeable by no one else ([`acl::owned_alone`]).
#[allow(unsafe_code)]
#[must_use]
pub fn owned_alone(object: &File, user: &[u8]) -> bool {
    let mut owner: PSID = null_mut();
    let mut dacl: *mut ACL = null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: an open handle and out pointers; on success `owner` and
    // `dacl` point into `descriptor`, freed below.
    let status = unsafe {
        GetSecurityInfo(
            object.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &raw mut owner,
            null_mut(),
            &raw mut dacl,
            null_mut(),
            &raw mut descriptor,
        )
    };
    if status != ERROR_SUCCESS {
        return false;
    }
    let alone = !owner.is_null() && {
        // SAFETY: `owner` is a valid SID and `dacl`, when not null, a
        // valid ACL of `AclSize` bytes, both inside `descriptor`.
        let dacl = (!dacl.is_null()).then(|| unsafe {
            std::slice::from_raw_parts(dacl.cast::<u8>(), usize::from((*dacl).AclSize))
        });
        // SAFETY: as above, `owner` is a valid SID inside `descriptor`.
        acl::owned_alone(&unsafe { sid_bytes(owner) }, dacl, user)
    };
    // SAFETY: `GetSecurityInfo` allocated `descriptor`; freed once.
    unsafe { LocalFree(descriptor) };
    alone
}

/// Makes `user` the owner of `object`, opened with `WRITE_DAC` and
/// `WRITE_OWNER`, and its DACL [`acl::dacl`], protected from inheritance.
#[allow(unsafe_code)]
fn restrict(object: &File, user: &[u8], inherit: bool) -> io::Result<()> {
    let dacl = acl::dacl(user, inherit).ok_or(io::ErrorKind::InvalidInput)?;
    // Win32 reads both 4-byte aligned; a SID and an ACL are whole words.
    let words = |b: &[u8]| -> Vec<u32> {
        b.as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_ne_bytes(*c))
            .collect()
    };
    let (owner, dacl) = (words(user), words(&dacl));
    // SAFETY: an open handle, and a valid SID and ACL that the call copies.
    let status = unsafe {
        SetSecurityInfo(
            object.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION
                | DACL_SECURITY_INFORMATION
                | PROTECTED_DACL_SECURITY_INFORMATION,
            owner.as_ptr().cast_mut().cast(),
            null_mut(),
            dacl.as_ptr().cast(),
            null(),
        )
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status.cast_signed()))
    }
}

/// Whether `dir` is a directory, no link, owned by `user` and changeable
/// by no one else; a missing one is made so first.
#[must_use]
pub fn private_dir(dir: &Path, user: &[u8]) -> bool {
    let created = dir
        .parent()
        .is_none_or(|p| std::fs::create_dir_all(p).is_ok())
        && std::fs::create_dir(dir).is_ok();
    let Ok(handle) = OpenOptions::new()
        .access_mode(READ_CONTROL | FILE_READ_ATTRIBUTES | WRITE_DAC | WRITE_OWNER)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(dir)
    else {
        return false;
    };
    (!created || restrict(&handle, user, true).is_ok())
        && handle
            .metadata()
            .is_ok_and(|m| m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
        && owned_alone(&handle, user)
}

/// Creates `path` new for writing, owned by `user` alone.
pub fn create_private(path: &Path, user: &[u8]) -> io::Result<File> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .access_mode(GENERIC_WRITE | WRITE_DAC | WRITE_OWNER)
        .open(path)?;
    restrict(&file, user, false)?;
    Ok(file)
}

/// The byte that a lock of a file takes: past the end of each file that `hd` locks, which
/// Windows allows.
fn locked_byte() -> OVERLAPPED {
    let mut at = OVERLAPPED::default();
    at.Anonymous.Anonymous.Offset = 1 << 30;
    at
}

/// Locks [`locked_byte`] of `file`, for it alone if `exclusive`, and with `waits` once
/// nobody is in its way.
#[allow(unsafe_code)]
pub(super) fn lock_byte(
    file: &File,
    exclusive: bool,
    waits: bool,
) -> Result<(), std::fs::TryLockError> {
    let mut at = locked_byte();
    let flags = (if exclusive {
        LOCKFILE_EXCLUSIVE_LOCK
    } else {
        0
    }) | (if waits { 0 } else { LOCKFILE_FAIL_IMMEDIATELY });
    // SAFETY: the handle is open for the call, and `at` outlives it: the handle is
    // synchronous, so the call is done when it returns.
    if unsafe { LockFileEx(file.as_raw_handle(), flags, 0, 1, 0, &raw mut at) } != 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    Err(
        if error.raw_os_error() == Some(ERROR_LOCK_VIOLATION.cast_signed()) {
            std::fs::TryLockError::WouldBlock
        } else {
            std::fs::TryLockError::Error(error)
        },
    )
}

/// Undoes [`lock_byte`].
#[allow(unsafe_code)]
pub(super) fn unlock_byte(file: &File) -> io::Result<()> {
    let mut at = locked_byte();
    // SAFETY: as in `lock_byte`.
    if unsafe { UnlockFileEx(file.as_raw_handle(), 0, 1, 0, &raw mut at) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
