//! Local package version tags (`cli.release.*`). No build or publication.

use std::ffi::OsString;
use std::process::ExitCode;

use crate::{HD_FAILURE, disk, report::Reporter};

pub(crate) fn command(args: &[OsString]) -> ExitCode {
    let mut flags = crate::Flags::default();
    let mut words = Vec::new();
    let mut at = 0;
    while at < args.len() {
        match flags.take(args, &mut at, &[crate::Flag::Format]) {
            Ok(true) => {}
            Ok(false) => {
                words.push(args[at].to_string_lossy().into_owned());
                at += 1;
            }
            Err(error) => return crate::fail(&error),
        }
    }
    let mut rep = Reporter::stdout(flags.json);
    let [word] = words.as_slice() else {
        return rep.command_fail(
            "release",
            "`hd release` takes one version, as `hd release 1.2.3`",
        );
    };
    match hd_deps::is_version(word) {
        Ok(true) => {}
        Ok(false) => {
            return rep.command_fail(
                "release",
                "the version must be SemVer without a leading v or package prefix",
            );
        }
        Err(error) => return rep.fail(&error),
    }
    let cwd = match std::env::current_dir() {
        Ok(path) => path,
        Err(error) => return rep.fail(&error.to_string()),
    };
    let Some(root) = disk::package_root(&cwd) else {
        return rep.command_fail(
            "release",
            "`hd release` needs a package in a Git repository",
        );
    };
    // The existing tagged-manifest rule remains a check of the manifest alone.
    let text = match std::fs::read_to_string(root.join("hd.toml")) {
        Ok(text) => text,
        Err(error) => return rep.fail(&error.to_string()),
    };
    let manifest = match crate::disk::parse_manifest(&text) {
        Ok(read) => read.manifest,
        Err(error) => return rep.fail(&error.to_string()),
    };
    // cost: one scan of this manifest's requirements; no dependency or source fetch.
    if manifest
        .dependencies
        .iter()
        .chain(&manifest.dev_dependencies)
        .any(|r| r.path.is_some() && r.version.is_none())
    {
        rep.diag(&crate::report::Diag::error(
            Some(hd_diag::Code::InvalidRequirement),
            "a tagged version cannot require an unversioned path dependency",
        ));
        return rep.finish(HD_FAILURE);
    }
    match hd_deps::tag_package(&root, word) {
        Ok(_) => rep.finish(0),
        Err(error) => rep.fail(&error),
    }
}
