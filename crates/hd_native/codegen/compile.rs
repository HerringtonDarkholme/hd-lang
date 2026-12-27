//! Compiles what `translate.rs` wrote, over `rt.rs`, as library crates.
//!
//! They are crates of their own, and not modules of `hd_native`, since one
//! `rustc` holds 8 GB for the whole front stage and works on one thread for a third
//! of its time. A part takes under 1 GB, and the parts compile side by side.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::translate::Sources;

pub struct Compiler {
    pub rustc: String,
    /// What the build runs `rustc` through, such as sccache, if anything.
    pub wrapper: Option<String>,
    /// The directory of the libraries; each stage's sources have one in it.
    pub out: PathBuf,
    pub flags: Vec<String>,
    /// How many of them compile at a time.
    pub jobs: usize,
}

/// What every part uses.
const USES: &str =
    "use hd_native_rt::*;\nuse std::mem::transmute;\nuse std::ptr::{copy, write_bytes};\n";
const RT: &str = "native_rt";

impl Compiler {
    /// Compiles each of `stages`, by its name, to the library
    /// `hd_NAME_root` and those below it.
    pub fn compile(&self, stages: &[(&str, Sources)]) {
        self.library(RT, "rt.rs", include_str!("rt.rs"), &[]);
        for (stage, sources) in stages {
            for (index, bytes) in sources.data.iter().enumerate() {
                self.write(&format!("{stage}/data{index}"), bytes);
            }
        }
        self.each(stages, |(stage, sources)| {
            let text = format!("{USES}{}", sources.small);
            self.library(
                &format!("{stage}_small"),
                &format!("{stage}/small.rs"),
                &text,
                &[RT],
            );
        });
        let mut parts = Vec::new();
        for (stage, sources) in stages {
            parts.extend((sources.parts.iter().enumerate()).map(|part| (*stage, part)));
        }
        self.each(&parts, |(stage, (index, text))| {
            let small = format!("{stage}_small");
            let text = format!("{USES}use hd_{small}::*;\n{text}");
            let source = format!("{stage}/part{index}.rs");
            self.library(
                &format!("{stage}_part{index}"),
                &source,
                &text,
                &[RT, &small],
            );
        });
        self.each(stages, |(stage, sources)| {
            let mut text = format!("{USES}use hd_{stage}_small::*;\n{}", sources.root);
            let mut below = vec![RT.to_owned(), format!("{stage}_small")];
            for index in 0..sources.parts.len() {
                let part = format!("{stage}_part{index}");
                let _ = writeln!(text, "extern crate hd_{part};");
                below.push(part);
            }
            let below: Vec<&str> = below.iter().map(String::as_str).collect();
            self.library(
                &format!("{stage}_root"),
                &format!("{stage}/root.rs"),
                &text,
                &below,
            );
        });
    }

    /// Calls `run` with each of `items`, on as many threads as jobs, each of
    /// which takes the next one.
    fn each<T: Sync>(&self, items: &[T], run: impl Fn(&T) + Sync) {
        let next = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..self.jobs.min(items.len()) {
                scope.spawn(|| {
                    while let Some(item) = items.get(next.fetch_add(1, Ordering::Relaxed)) {
                        run(item);
                    }
                });
            }
        });
    }

    fn write(&self, name: &str, text: &[u8]) -> PathBuf {
        let path = self.out.join(name);
        let written = (path.parent().map_or(Ok(()), std::fs::create_dir_all))
            .and_then(|()| std::fs::write(&path, text));
        written.unwrap_or_else(|why| panic!("{}: {why}", path.display()));
        path
    }

    /// Compiles `text`, in the file `source`, to the library `hd_NAME`, over
    /// those `below`.
    fn library(&self, name: &str, source: &str, text: &str, below: &[&str]) {
        let source = self.write(source, text.as_bytes());
        self.rustc(&format!("hd_{name}"), &source, below, |command| {
            command.arg("--crate-type=rlib");
        });
    }

    /// Runs `rustc` on `source`, the crate `name` over those `below`.
    pub fn rustc(&self, name: &str, source: &Path, below: &[&str], more: impl Fn(&mut Command)) {
        let mut command = match &self.wrapper {
            Some(wrapper) => {
                let mut command = Command::new(wrapper);
                command.arg(&self.rustc);
                command
            }
            None => Command::new(&self.rustc),
        };
        command
            .args(["--edition=2024", "--cap-lints=allow", "--crate-name", name])
            // sccache keeps no run that does not say what it writes.
            .arg("--emit=dep-info,link")
            // Wasm's arithmetic wraps.
            .args(["-Coverflow-checks=no", "-Ccodegen-units=1"])
            .arg("--out-dir")
            .arg(&self.out)
            .arg("-L")
            .arg(&self.out)
            .arg(source);
        for name in below {
            let library = self.out.join(format!("libhd_{name}.rlib"));
            command.arg(format!("--extern=hd_{name}={}", library.display()));
        }
        command.args(&self.flags);
        more(&mut command);
        let status = command.status();
        let status = status.unwrap_or_else(|why| panic!("{command:?}: {why}"));
        assert!(status.success(), "{command:?} failed");
    }
}
