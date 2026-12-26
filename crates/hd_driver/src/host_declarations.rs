//! The packages' host providers, and the job that compares each manifest's
//! `[host]` table with the traits marked `@host` (`selfhost/src/check/hosts.hd`).
use std::collections::{BTreeMap, BTreeSet};

use hd_base::wire::{Reader, Writer};
use hd_base::{FileId, Span, Stage};
use hd_diag::Code;

use crate::{Packages, Run, lock};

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

    /// The module of each trait that the manifest lists, below the package's
    /// root.
    fn modules(&self) -> impl Iterator<Item = &str> {
        let listed = self
            .declarations
            .iter()
            .flat_map(hd_project::HostDeclarations::trait_paths);
        listed.map(|path| path.rsplit_once('.').map_or("", |(module, _)| module))
    }
}

/// An error of the job: its file, the source bytes there and the message.
pub(crate) type Told = (FileId, (u32, u32), String);

fn file(w: &mut Writer, package: u16, module: &str, number: FileId, name: &str, text: &str) {
    w.u32(u32::from(package));
    w.str(module);
    w.u32(number.raw());
    w.str(name);
    w.str(text);
}

pub(crate) fn read_told(r: &mut Reader<'_>) -> Vec<Told> {
    let count = r.count();
    let one = |_| {
        let number = FileId::from_raw(r.u32());
        (number, (r.u32(), r.u32()), r.str().to_owned())
    };
    (0..count).map(one).collect()
}

impl Run<'_> {
    /// Checks that sources and manifests agree, on every build, cache hits
    /// included. The job gets the files that may hold a marker and those of
    /// the modules that a table lists, which the build may leave out.
    ///
    /// Cost: a look at each module; the job when a file is given or a table
    /// lists a trait.
    pub(crate) fn check_host_declarations(&self, packages: &Packages<'_>) {
        let owners: BTreeMap<u16, &HostPackage> =
            hd_base::btree_map(packages.host_packages.iter().map(|p| (p.package, p)));
        let listed: BTreeSet<(u16, &str)> = (owners.values())
            .flat_map(|p| p.modules().map(|m| (p.package, m)))
            .collect();
        let table = &self.table;
        let mut held = BTreeSet::new();
        let mut files = Writer::default();
        let mut count = 0_u32;
        for (m, module) in table.modules.iter().enumerate() {
            let package = usize::from(module.package);
            // The compiler-owned standard library has no manifest.
            if table.identities[package] == "std" {
                continue;
            }
            let below = module.path.strip_prefix(&table.roots[package]);
            let below = below.unwrap_or("").trim_start_matches('.');
            let is_listed = listed.contains(&(module.package, below));
            if is_listed {
                held.insert((module.package, below));
            }
            if is_listed || self.skim_of(m).file.host_marker {
                count += 1;
                let name = &table.files[module.file.idx()];
                let text = &self.texts[m];
                file(&mut files, module.package, below, module.file, name, text);
            }
        }
        // One listing of the sources of each package with a module missing.
        for package in owners.values() {
            let missing: BTreeSet<&str> = (package.modules())
                .filter(|m| !held.contains(&(package.package, *m)))
                .collect();
            let sources = packages
                .host_declaration_sources
                .get(usize::from(package.package))
                .filter(|_| !missing.is_empty());
            for entry in sources.into_iter().flat_map(|s| s.list()) {
                let module = hd_project::module_below(&entry.path);
                if !missing.contains(module.as_str()) {
                    continue;
                }
                if let Some(bytes) = sources.and_then(|s| s.read(&entry.path)) {
                    count += 1;
                    let text = String::from_utf8_lossy(&bytes);
                    let path = &entry.path;
                    file(
                        &mut files,
                        package.package,
                        &module,
                        FileId::NONE,
                        path,
                        &text,
                    );
                }
            }
        }
        if count == 0 && listed.is_empty() {
            return;
        }
        let mut job = Writer::default();
        job.u32(u32::try_from(owners.len()).unwrap_or(0));
        for package in owners.values() {
            job.u32(u32::from(package.package));
            job.str(&table.roots[usize::from(package.package)]);
            job.str(&package.manifest);
            let declarations = package.declarations.as_ref();
            job.u32(declarations.map_or(1, |d| d.line));
            let entries: Vec<_> = declarations
                .iter()
                .flat_map(|d| d.providers.iter().flatten())
                .collect();
            job.len_of(&entries);
            for entry in entries {
                job.str(&entry.trait_path);
                job.u32(entry.line);
            }
        }
        job.u32(count);
        job.bytes.append(&mut files.bytes);
        let held = self.files.stages.hold(None, None);
        match held.and_then(|mut held| held.hosts(&job.bytes)) {
            Ok(found) => {
                let mut diags = lock(&self.diags);
                for (file, (lo, hi), message) in found {
                    diags.error(Code::InvalidManifest, Span { file, lo, hi }, &message);
                }
            }
            Err(e) => {
                self.stage::<()>(Stage::PackageResult, Err(e));
            }
        }
    }
}
