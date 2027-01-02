//! The JavaScript host (`host/*.ts`), plain JavaScript here (`build.rs`), so that the binary
//! is relocatable and no run pays Node's type stripping. The program `hd` writes it into its
//! cache and starts Node (`selfhost/src/unified/node.hd`), but on Windows, whose Job this
//! process has to own (`windows.rs`).

use hd_base::wire::{Reader, Writer};

#[cfg(target_os = "linux")]
pub(crate) mod owned;
#[cfg(windows)]
pub(crate) mod windows;

include!(concat!(env!("OUT_DIR"), "/host.rs"));

/// The target triple this `hd` runs on, whose folder holds a C provider.
pub(crate) const TARGET_TRIPLE: &str = env!("HD_TARGET_TRIPLE");

/// `node`: the oldest Node that the host runs on, and the host's hash, which names it.
pub(crate) fn host(r: &Reader<'_>) -> Result<Vec<u8>, String> {
    crate::asked::whole(r)?;
    let mut out = Writer::default();
    out.str(NODE_ENGINE);
    out.str(HOST_HASH);
    Ok(out.bytes)
}

/// `node files`: the host's files.
pub(crate) fn files(r: &Reader<'_>) -> Result<Vec<u8>, String> {
    crate::asked::whole(r)?;
    let mut out = Writer::default();
    out.len_of(HOST);
    for (name, text) in HOST {
        out.str(name);
        out.str(text);
    }
    Ok(out.bytes)
}

/// `signals`: with 1, hands each signal that this process hears on through a pipe, a byte
/// each, and gives the end to read; with 0, leaves them to who else waits for them.
#[cfg(unix)]
pub(crate) fn signals(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    use hd_run::signals::{Kind, Subscription, forward};
    use std::io::Write as _;
    use std::os::fd::IntoRawFd as _;
    static HANDED: std::sync::Mutex<Vec<Subscription>> = std::sync::Mutex::new(Vec::new());
    let on = crate::asked::flag(r);
    crate::asked::whole(r)?;
    let mut handed = crate::lock(&HANDED);
    handed.clear();
    if !on {
        return Ok(Vec::new());
    }
    let (reader, writer) = hd_base::process::pipe().map_err(|e| format!("signals: {e}"))?;
    *handed = forward(&Kind::ALL, move |kind| {
        // Nobody reads it once Node has ended.
        let _ = (&writer).write_all(&[kind as u8]);
    })?;
    Ok(reader.into_raw_fd().to_le_bytes().to_vec())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::HOST;

    /// The embedded host is plain JavaScript (#1697): its entry points are
    /// shipped, and no shipped module names a relative `.ts` module, which
    /// Node would strip on every run.
    #[test]
    fn ships_the_host_as_javascript() {
        let names: Vec<&str> = HOST.iter().map(|(name, _)| *name).collect();
        for entry in ["host.js", "run.cjs", "test.cjs", "node.cjs"] {
            assert!(names.contains(&entry), "{entry} is not shipped: {names:?}");
        }
        for (name, text) in HOST {
            assert!(
                Path::new(name)
                    .extension()
                    .is_some_and(|e| e == "js" || e == "cjs"),
                "{name} is not JavaScript"
            );
            for quote in ['"', '\''] {
                let suffix = format!(".ts{quote}");
                for (end, _) in text.match_indices(suffix.as_str()) {
                    let start = text[..end].rfind(quote).map_or(0, |i| i + 1);
                    let literal = &text[start..end];
                    assert!(
                        !literal.starts_with("./") && !literal.starts_with("../"),
                        "{name} names {literal}.ts"
                    );
                }
            }
        }
    }
}
