//! Compiles what `translate.rs` wrote, over `rt.rs`, as library crates.
//!
//! They are crates of their own, and not modules of `hd_native`, since one
//! `rustc` holds 8 GB for the whole stage and works on one thread for a third
//! of its time. A part takes under 1 GB, and the parts compile side by side.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::translate::Sources;

pub struct Compiler {
    pub rustc: String,
    /// The directory of the sources and the libraries.
    pub out: PathBuf,
    pub flags: Vec<String>,
    /// How many of them compile at a time.
    pub jobs: usize,
}

const RT: &str =
    "use hd_front_rt::*;\nuse std::mem::transmute;\nuse std::ptr::{copy, write_bytes};\n";
const SMALL: &str = "use hd_front_small::*;\n";

impl Compiler {
    /// Compiles `sources` to the library `hd_front_root` and those below it.
    pub fn compile(&self, sources: &Sources) {
        self.write("context.rs", sources.context.as_bytes());
        self.library("rt", include_str!("rt.rs"), &[]);
        self.library("small", &format!("{RT}{}", sources.small), &["rt"]);
        let mut names = vec!["rt".to_owned(), "small".to_owned()];
        names.extend((0..sources.parts.len()).map(|part| format!("part{part}")));
        // Each thread takes the next part.
        let next = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..self.jobs.min(sources.parts.len()) {
                scope.spawn(|| {
                    loop {
                        let part = next.fetch_add(1, Ordering::Relaxed);
                        let Some(text) = sources.parts.get(part) else {
                            return;
                        };
                        let text = format!("{RT}{SMALL}{text}");
                        self.library(&names[2 + part], &text, &["rt", "small"]);
                    }
                });
            }
        });
        let mut root = format!("{RT}{SMALL}pub use hd_front_rt as rt;\n{}", sources.root);
        for name in &names[2..] {
            let _ = writeln!(root, "extern crate hd_front_{name};");
        }
        for (index, bytes) in sources.data.iter().enumerate() {
            self.write(&format!("data{index}"), bytes);
        }
        let below: Vec<&str> = names.iter().map(String::as_str).collect();
        self.library("root", &root, &below);
    }

    fn write(&self, name: &str, text: &[u8]) -> PathBuf {
        let path = self.out.join(name);
        std::fs::write(&path, text).unwrap_or_else(|why| panic!("{}: {why}", path.display()));
        path
    }

    /// Compiles `text` to the library `hd_front_NAME`, over those `below`.
    fn library(&self, name: &str, text: &str, below: &[&str]) {
        let source = self.write(&format!("{name}.rs"), text.as_bytes());
        self.rustc(&format!("hd_front_{name}"), &source, below, |command| {
            command.arg("--crate-type=rlib");
        });
    }

    /// Runs `rustc` on `source`, the crate `name` over those `below`.
    pub fn rustc(&self, name: &str, source: &Path, below: &[&str], more: impl Fn(&mut Command)) {
        let mut command = Command::new(&self.rustc);
        command
            .args(["--edition=2024", "--cap-lints=allow", "--crate-name", name])
            // Wasm's arithmetic wraps.
            .args(["-Coverflow-checks=no", "-Ccodegen-units=1"])
            .arg("--out-dir")
            .arg(&self.out)
            .arg("-L")
            .arg(&self.out)
            .arg(source)
            .env("HD_NATIVE_OUT", &self.out);
        for name in below {
            let library = self.out.join(format!("libhd_front_{name}.rlib"));
            let library = library.display();
            command.arg(format!("--extern=hd_front_{name}={library}"));
        }
        command.args(&self.flags);
        more(&mut command);
        let status = command.status();
        let status = status.unwrap_or_else(|why| panic!("{command:?}: {why}"));
        assert!(status.success(), "{command:?} failed");
    }
}
