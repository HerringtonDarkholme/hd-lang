//! The explicit lint command. Selection and reporting reuse checking.

use std::ffi::OsString;
use std::process::ExitCode;

use crate::linter::{Level, Linter};

pub(crate) fn command(args: &[OsString]) -> ExitCode {
    let mut levels = Vec::new();
    let mut rest = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let text = args[i].to_string_lossy();
        let (flag, inline) = text
            .split_once('=')
            .map_or((text.as_ref(), None), |(k, v)| (k, Some(v)));
        let level = match flag {
            "--allow" => Some(Level::Allow),
            "--warn" => Some(Level::Warn),
            "--deny" => Some(Level::Deny),
            _ => None,
        };
        if let Some(level) = level {
            let name = if let Some(name) = inline {
                name.to_owned()
            } else {
                i += 1;
                let Some(name) = args.get(i) else {
                    return crate::fail(&format!("`{flag}` needs a lint name"));
                };
                name.to_string_lossy().into_owned()
            };
            levels.push((name, level));
        } else {
            rest.push(args[i].clone());
        }
        i += 1;
    }
    let named = !levels.is_empty();
    let linter = Linter::new(levels);
    // A wrong name is an error before any package is read. A package's own
    // levels are read with it.
    if named && let Err(error) = linter.policy(None) {
        return crate::fail(&error.message);
    }
    crate::check_cmd::lint_command(&rest, linter)
}
