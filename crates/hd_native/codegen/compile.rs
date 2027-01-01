//! Compiles what `translate.rs` wrote, over `rt.rs`, as library crates.
//!
//! They are crates of their own, and not modules of `hd_native`, since one
//! `rustc` holds 8 GB for the whole front stage and works on one thread for a third
//! of its time. A part takes under 1 GB, and the parts compile side by side.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::translate::{Functions, Sources};

pub struct Compiler {
    /// The program that `rustc` runs under, as cargo's `build.rustc-wrapper`:
    /// a compiler cache gives a part whose text did not change.
    pub wrapper: Option<String>,
    pub rustc: String,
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
/// What makes a linker take LLVM's runtime for a stage that counts its
/// branches, whose own code only fills the counters. `rustc` asks for it where
/// the program itself counts, and `hd` may not.
const COUNTED: &str = "unsafe extern \"C\" { static __llvm_profile_runtime: i32; }
#[used] static COUNTED: Runtime = Runtime(&raw const __llvm_profile_runtime);
struct Runtime(*const i32);
unsafe impl Sync for Runtime {}
";

impl Compiler {
    /// Compiles each of `stages`, by its name, to the library
    /// `hd_NAME_root` and those below it.
    pub fn compile(&self, stages: &[(&str, Sources)]) {
        let counts = |flag: &String| flag.starts_with("-Cprofile-generate");
        let runtime = if self.flags.iter().any(counts) {
            COUNTED
        } else {
            ""
        };
        let runtime = format!("{}{runtime}", include_str!("rt.rs"));
        self.library(RT, "rt.rs", &runtime, &[]);
        for (stage, sources) in stages {
            for (index, bytes) in sources.data.iter().enumerate() {
                self.write(&format!("{stage}/data{index}"), bytes);
            }
        }
        self.each(stages, |(stage, sources)| {
            let name = format!("{stage}_small");
            self.functions(&name, stage, "small", USES, &sources.small, &[RT]);
        });
        let mut parts = Vec::new();
        for (stage, sources) in stages {
            parts.extend((sources.parts.iter().enumerate()).map(|part| (*stage, part)));
        }
        self.each(&parts, |(stage, (index, functions))| {
            let small = format!("{stage}_small");
            let uses = format!("{USES}use hd_{small}::*;\n");
            let (part, below) = (format!("part{index}"), [RT, &small]);
            let name = format!("{stage}_{part}");
            self.functions(&name, stage, &part, &uses, functions, &below);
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

    /// Whether the target is Windows: the last `--target`'s, or this machine.
    fn windows(&self) -> bool {
        let target = (self.flags.iter().rev()).find_map(|flag| flag.strip_prefix("--target="));
        target.map_or(cfg!(windows), |target| target.contains("windows"))
    }

    fn write(&self, name: &str, text: &[u8]) -> PathBuf {
        let path = self.out.join(name);
        let written = (path.parent().map_or(Ok(()), std::fs::create_dir_all))
            .and_then(|()| std::fs::write(&path, text));
        written.unwrap_or_else(|why| panic!("{}: {why}", path.display()));
        path
    }

    /// Compiles `functions` to the library `hd_NAME`, over those `below`: the
    /// file `STAGE/FILE.rs` includes those of the functions.
    fn functions(
        &self,
        name: &str,
        stage: &str,
        file: &str,
        uses: &str,
        functions: &Functions,
        below: &[&str],
    ) {
        let mut text = format!("{uses}{}", functions.head);
        for (index, functions) in functions.files.iter().enumerate() {
            let included = format!("{file}_{index}.rs");
            self.write(&format!("{stage}/{included}"), functions.as_bytes());
            let _ = writeln!(text, "include!({included:?});");
        }
        self.library(name, &format!("{stage}/{file}.rs"), &text, below);
    }

    /// Compiles `text`, in the file `source`, to the library `hd_NAME`, over
    /// those `below`.
    fn library(&self, name: &str, source: &str, text: &str, below: &[&str]) {
        let source = self.write(source, text.as_bytes());
        self.rustc(&format!("hd_{name}"), &source, below, |command| {
            // `sccache` keeps only what names its output.
            command.args(["--crate-type=rlib", "--emit=link"]);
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
            // Nothing unwinds through a stage (`run` in `rt.rs`). Windows wants
            // the tables of every function that has a frame.
            .args((!self.windows()).then_some("-Cforce-unwind-tables=no"))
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
