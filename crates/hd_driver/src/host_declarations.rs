//! The packages' host providers, and the jobs about them: whether each
//! manifest's `[host]` table and the traits marked `@host` agree
//! (`selfhost/src/check/hosts.hd`), and what the packages say of their host
//! traits (`selfhost/src/graph/hosts.hd`).
use hd_base::wire::{Reader, Writer};
use hd_base::{FileId, NotImplemented, Span, Stage, StageResult};
use hd_diag::Code;

use crate::{Run, lock};

/// Package metadata needed to validate paired host declarations and form
/// nominal provider identities. It neither installs nor grants a provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostPackage {
    /// The root is 0; dependency i is i + 1, as in the driver dependency list.
    pub package: u16,
    /// A fetched package's language identity (`module.dep.identity`), or
    /// a local package's directory relative to the root package's, which
    /// no build directory changes (`module.host.package.local-identity`).
    pub identity: String,
    /// Exact `HOST_PATH@VERSION` from dependency selection, not its compatibility line.
    pub versioned_source: Option<String>,
    pub declarations: Option<hd_project::HostDeclarations>,
    /// Manifest path for diagnostics alongside the source declaration.
    pub manifest: String,
}

impl HostPackage {
    /// The ABI identity of an owned trait at the selected package version.
    #[must_use]
    pub fn trait_identity(&self, trait_path: &str) -> Option<hd_host_abi::schema::Identity> {
        let (package, version) = if let Some(source) = &self.versioned_source {
            let (host, version) = source.rsplit_once('@')?;
            (host.to_owned(), version.to_owned())
        } else {
            let mut key = hd_base::StableHasher::new("local-host-package-v1");
            key.str(&self.identity);
            (format!("local:{:032x}", key.finish().0), String::new())
        };
        Some(hd_host_abi::schema::Identity {
            package,
            version,
            trait_path: trait_path.to_owned(),
        })
    }

    /// Whether the package's `[host]` table lists a trait.
    fn lists(&self) -> bool {
        let declarations = self.declarations.iter();
        (declarations.flat_map(hd_project::HostDeclarations::trait_paths))
            .next()
            .is_some()
    }
}

impl Run<'_> {
    /// Runs the job `what` about the packages' hosts, whose input is `job`.
    fn hosts_job(&self, what: &str, job: Vec<u8>) -> StageResult<Vec<u8>> {
        let mut instance = self.files.stages.hold(None, None)?;
        self.answering(&mut instance, |instance, serve| {
            instance.package(what, job, serve)
        })
    }

    /// Checks that sources and manifests agree, on every build, cache hits
    /// included.
    ///
    /// Cost: a look at each module; the job when a file may hold a marker or a
    /// table lists a trait.
    pub(crate) fn check_host_declarations(&self) {
        let marked = |m: usize| {
            let package = usize::from(self.table.modules[m].package);
            // The compiler-owned standard library has no manifest.
            self.skim_of(m).file.host_marker && self.table.identities[package] != "std"
        };
        if !self.host_packages.iter().any(HostPackage::lists)
            && !(0..self.table.modules.len()).any(marked)
        {
            return;
        }
        let found = self.hosts_job("hosts", b"hosts\n".to_vec());
        let Some(found) = self.stage(Stage::PackageResult, found) else {
            return;
        };
        let mut r = Reader::new(&found);
        let mut diags = lock(&self.diags);
        for _ in 0..r.count() {
            let module = self.table.modules.get(r.u32() as usize);
            let file = module.map_or(FileId::NONE, |module| module.file);
            let (lo, hi) = (r.u32(), r.u32());
            diags.error(Code::InvalidManifest, Span { file, lo, hi }, r.str());
        }
        drop(diags);
        if !r.ok() {
            let why = "what the packages' hosts lack does not read";
            let bug = NotImplemented::bug(Stage::PackageResult, why);
            self.stage::<()>(Stage::PackageResult, Err(bug));
        }
    }

    /// The sources of the package at the place `p`.
    fn sources_of(&self, p: &str) -> Option<&dyn crate::SourceSet> {
        self.declaration_sources
            .get(p.parse::<usize>().ok()?)
            .copied()
    }

    /// The answer to a question of the job `hosts` or `needs`: the text of a
    /// module or of the root's manifest, the paths of a package's sources, or
    /// the text of one of them.
    pub(crate) fn hosts_answer(&self, question: &str, key: &str) -> Option<Vec<u8>> {
        Some(match question {
            "text" => {
                let m = key.parse().ok().filter(|m| *m < self.table.modules.len());
                m.map_or_default(|m: usize| self.texts[m].as_bytes().to_vec())
            }
            "manifest" => {
                let text = self.host.sources.read("hd.toml");
                text.map_or_default(|bytes| bytes.to_vec())
            }
            "sources" => {
                let mut w = Writer::default();
                let listed = self
                    .sources_of(key)
                    .map_or_default(hd_project::SourceSet::list);
                w.len_of(&listed);
                for entry in &listed {
                    w.str(&entry.path);
                }
                w.bytes
            }
            "left" => {
                let (p, path) = key.split_once(' ')?;
                (self.sources_of(p)?.read(path)).map_or_default(|bytes| bytes.to_vec())
            }
            _ => return None,
        })
    }

    /// What the packages say of their host traits (`pkg.graph.owners`), with
    /// the C tables of the modules checked so far; empty when no table lists a
    /// trait. A run asks once its checks are done.
    pub(crate) fn host_owners(&self) -> &[u8] {
        self.host_owners.get_or_init(|| {
            if !self.host_packages.iter().any(HostPackage::lists) {
                return Vec::new();
            }
            let checked = self.check.iter().filter_map(|check| check.get()?.as_ref());
            let sections: Vec<_> = checked
                .map(|checked| &checked.c_tables)
                .filter(|section| !section.is_empty())
                .collect();
            let mut job = Writer::default();
            job.bytes.extend_from_slice(b"owners\n");
            job.len_of(&sections);
            for section in &sections {
                job.blob(section);
            }
            let made = self.hosts_job("owners", job.bytes);
            self.stage(Stage::PackageResult, made).unwrap_or_default()
        })
    }
}
