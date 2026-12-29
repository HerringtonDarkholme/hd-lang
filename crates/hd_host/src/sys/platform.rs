//! `Sys`: the platform's name, architecture, host name and CPU count,
//! each behind its own grant entry.

use hd_run::Grants;

use crate::abi::HostError;
use crate::codec::{Enc, Wire, encode};

/// `Sys.<name>`'s result: the value, `.NotGranted` outside the grant, or
/// `.Unsupported` when the platform cannot tell.
#[must_use]
pub fn sys(name: &str, grants: &Grants) -> Enc {
    match name {
        "os" => sys_read(name, grants, || {
            Some(
                match std::env::consts::OS {
                    "solaris" | "illumos" => "sunos",
                    other => other,
                }
                .to_owned(),
            )
        }),
        "arch" => sys_read(name, grants, || {
            Some(
                match std::env::consts::ARCH {
                    "powerpc" => "ppc",
                    "powerpc64" => "ppc64",
                    "loongarch64" => "loong64",
                    other => other,
                }
                .to_owned(),
            )
        }),
        // The name `hostname(1)` prints.
        #[cfg(unix)]
        "hostname" => sys_read(name, grants, || {
            Some(
                rustix::system::uname()
                    .nodename()
                    .to_string_lossy()
                    .into_owned(),
            )
        }),
        #[cfg(windows)]
        "hostname" => sys_read(name, grants, || {
            hostname::get()
                .ok()
                .map(|name| name.to_string_lossy().into_owned())
        }),
        "cpu_count" => sys_read(name, grants, || {
            std::thread::available_parallelism()
                .ok()
                .map(|n| u32::try_from(n.get()).unwrap_or(u32::MAX))
        }),
        _ => unreachable!("registered Sys method"),
    }
}

pub fn sys_read<T: Wire>(name: &str, grants: &Grants, read: impl FnOnce() -> Option<T>) -> Enc {
    let result = if grants.covers_name("Sys", name) {
        read().ok_or_else(|| HostError::Unsupported {
            name: name.to_owned(),
        })
    } else {
        Err(HostError::NotGranted {
            subject: name.to_owned(),
        })
    };
    encode(&result)
}

/// Location facts obey the same grant-first contract as the other Sys reads.
pub(crate) fn location(name: &str, host: &mut crate::host::Host) -> Enc {
    sys_read(name, &host.grants, || {
        let text = match name {
            "current_dir" => {
                crate::host::working_directory(host.environment.as_ref(), &mut host.process_cwd)
                    .ok()?
                    .to_string_lossy()
                    .into_owned()
            }
            "current_exe" => std::env::current_exe().ok()?.to_string_lossy().into_owned(),
            _ => {
                unreachable!("ruled out: sys::call routes only the two generated location methods")
            }
        };
        Some(crate::abi::Path(text))
    })
}

/// One grant-first lexical OS operation. No filesystem lookup or Env grant.
pub(crate) fn absolute(path: &str, host: &mut crate::host::Host) -> Enc {
    let result = if host.grants.covers_name("Sys", "absolute") {
        let input = std::path::Path::new(path);
        let resolved = if input.is_absolute() || input.as_os_str().is_empty() {
            std::path::absolute(input)
        } else {
            crate::host::working_directory(host.environment.as_ref(), &mut host.process_cwd)
                .and_then(|cwd| absolute_at(input, cwd))
        };
        resolved
            .map(|path| crate::abi::Path(path.to_string_lossy().into_owned()))
            .map_err(|error| HostError::Other {
                message: error.to_string(),
            })
    } else {
        Err(HostError::NotGranted {
            subject: "absolute".to_owned(),
        })
    };
    encode(&result)
}

// Rust std::path::absolute uses GetFullPathNameW on Windows. Prepending the
// logical instance cwd only for local paths preserves other drives' OS cwd.
// Cost: O(input + cwd + returned path bytes), no traversal or native recursion.
fn absolute_at(
    path: &std::path::Path,
    cwd: &std::path::Path,
) -> std::io::Result<std::path::PathBuf> {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let mut input = path.components();
        if let Some(Component::Prefix(prefix)) = input.next()
            && let Prefix::Disk(drive) = prefix.kind()
            && !path.has_root()
        {
            let mut directory = cwd.components();
            let same_drive = matches!(directory.next(), Some(Component::Prefix(base)) if matches!(base.kind(), Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) if letter.eq_ignore_ascii_case(&drive)));
            let prepared = if same_drive {
                // Keep the input's drive spelling, while substituting
                // the instance's directory for the OS process directory.
                let mut prepared = std::path::PathBuf::from(prefix.as_os_str());
                prepared.push(directory.as_path());
                prepared.push(input.as_path());
                prepared
            } else {
                path.to_path_buf()
            };
            return std::path::absolute(prepared);
        }
    }
    std::path::absolute(cwd.join(path))
}
