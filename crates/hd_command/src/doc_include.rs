//! The files that documentation includes, and what each source's
//! documentation holds, kept for a command.
//! Like rustc's `include_str!`, load UTF-8 at the directive's source span;
//! unlike it, paths are root-relative and cannot escape the root: a
//! package's directory, or std's, whose included files are manifest
//! entries (`cli.doc.include.std`). The `lex` stage finds the include lines
//! and the doc tests (`hd_stages::examples`); this cache reads each file
//! once.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hd_base::HashMap;
use hd_project::SourceSet as _;
use hd_stages::examples::{Documentation, IncludeError, Source, Wants};

use crate::report::Diag;

/// A source's documentation, or its include line that cannot be read.
pub(crate) type Read = Result<Arc<Documentation>, Arc<Diag>>;

#[derive(Clone)]
struct Included {
    text: Arc<str>,
    file: Arc<str>,
}

#[derive(Default)]
pub(crate) struct Cache {
    root: Option<Result<PathBuf, String>>,
    /// The installed std when this cache reads std's includes: each is a
    /// manifest entry, read and verified by it, never from the disk tree.
    std: Option<hd_deps::stdlib::StdSources>,
    files: HashMap<PathBuf, Result<Included, String>>,
    paths: HashMap<PathBuf, Result<PathBuf, String>>,
    /// By source file, with what was wanted of it.
    documented: HashMap<String, (Wants, Read)>,
    #[cfg(test)]
    reads: usize,
}

impl Cache {
    /// The cache of std's includes, below `root`, read through `sources`.
    pub(crate) fn std(root: &Path, sources: hd_deps::stdlib::StdSources) -> Self {
        Self {
            root: Some(Ok(root.to_owned())),
            std: Some(sources),
            ..Self::default()
        }
    }

    /// The file that an include line names, by its path below the root,
    /// after [`Self::documentation`] read it.
    pub(crate) fn included(&self, path: &str) -> Option<Arc<str>> {
        let root = self.root.as_ref()?.as_ref().ok()?;
        let real = self.paths.get(&root.join(path))?.as_ref().ok()?;
        Some(Arc::clone(&self.files.get(real)?.as_ref().ok()?.text))
    }

    /// [`Self::included`] that reads the file on its first use, for std,
    /// whose pages are rendered from texts no command expanded. A file that
    /// does not read stays a written include line; std's reader keeps its
    /// error for the command's report.
    pub(crate) fn read_included(&mut self, path: &str) -> Option<Arc<str>> {
        let root = self.root.clone()?.ok()?;
        Some(self.read(&root, path).ok()?.text)
    }

    /// [`Self::documentation`] below the cache's own root: std's sources.
    /// `None` when the cache has no root.
    pub(crate) fn documentation_at_root(
        &mut self,
        wants: Wants,
        files: &[(String, Arc<str>)],
    ) -> Option<Vec<Read>> {
        let root = self.root.clone()?.ok()?;
        Some(self.documentation(&root, wants, files))
    }

    pub(crate) fn original(&self, file: &str) -> Option<Arc<str>> {
        self.files
            .get(Path::new(file))?
            .as_ref()
            .ok()
            .map(|f| Arc::clone(&f.text))
    }

    pub(crate) fn display(&self, file: &str) -> Option<String> {
        let root = self.root.as_ref()?.as_ref().ok()?;
        Some(
            Path::new(file)
                .strip_prefix(root)
                .ok()?
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/"),
        )
    }
    pub(crate) fn forget(&mut self, file: &str) {
        self.documented.remove(file);
    }

    /// The documentation of each of `files`, a path and its text.
    ///
    /// cost: one job of the stage for those not read before.
    pub(crate) fn documentation(
        &mut self,
        root: &Path,
        wants: Wants,
        files: &[(String, Arc<str>)],
    ) -> Vec<Read> {
        let missing: Vec<&(String, Arc<str>)> = (files.iter())
            .filter(|(file, _)| {
                self.documented
                    .get(file)
                    .is_none_or(|(had, _)| *had < wants)
            })
            .collect();
        let modules: Vec<String> = (missing.iter())
            .map(|(file, _)| hd_project::module_below(file))
            .collect();
        let sources: Vec<Source<'_>> = (missing.iter().zip(&modules))
            .map(|((file, text), module)| Source { file, module, text })
            .collect();
        let name = if self.std.is_some() { "std" } else { "package" };
        let found = crate::selfhost::texts().documentation(name, wants, &sources, &mut |path| {
            self.read(root, path).map(|f| (f.file, f.text))
        });
        match found {
            Ok(found) => {
                for ((file, _), found) in missing.into_iter().zip(found) {
                    let read = found
                        .map(Arc::new)
                        .map_err(|error| Arc::new(diag(file, &error)));
                    self.documented.insert(file.clone(), (wants, read));
                }
            }
            Err(why) => {
                let error = Arc::new(Diag::error(None, &why));
                for (file, _) in missing {
                    let failed = Err(Arc::clone(&error));
                    self.documented.insert(file.clone(), (wants, failed));
                }
            }
        }
        (files.iter())
            .map(|(file, _)| self.documented[file].1.clone())
            .collect()
    }

    /// Where the file `path` is, a path below `root` without `..` parts.
    // cost: canonicalization is cached by spelling.
    fn resolve(&mut self, root: &Path, path: &str) -> Result<PathBuf, String> {
        let root = self
            .root
            .get_or_insert_with(|| hd_run::canonicalize(root).map_err(|e| e.to_string()))
            .as_ref()
            .map_err(Clone::clone)?;
        let joined = root.join(path);
        if self.std.is_some() {
            // The manifest holds only files inside the std root, which the
            // std build checked through symbolic links. `documentation`
            // finds a file by its spelling, as written.
            self.paths.insert(joined.clone(), Ok(joined.clone()));
            return Ok(joined);
        }
        self.paths
            .entry(joined.clone())
            .or_insert_with(|| {
                let real = hd_run::canonicalize(&joined).map_err(|e| e.to_string())?;
                if real.starts_with(root) {
                    Ok(real)
                } else {
                    Err(
                        "the include path leaves the package root through a symbolic link"
                            .to_owned(),
                    )
                }
            })
            .clone()
    }

    fn read(&mut self, root: &Path, path: &str) -> Result<Included, String> {
        let real = self.resolve(root, path)?;
        if let Some(found) = self.files.get(&real) {
            return found.clone();
        }
        #[cfg(test)]
        {
            self.reads += 1;
        }
        let found = match &self.std {
            Some(std) => {
                let relative = real
                    .strip_prefix(root)
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .replace(std::path::MAIN_SEPARATOR, "/");
                std.text(&relative)
                    .ok_or_else(|| {
                        "no file of the installed std manifest, or one that does not match it"
                            .to_owned()
                    })
                    .map(|text| Included {
                        text,
                        file: Arc::from(real.to_string_lossy().as_ref()),
                    })
            }
            None => crate::disk::read_regular(&real)
                .ok_or_else(|| "cannot read a regular file".to_owned())
                .and_then(|bytes| String::from_utf8(bytes).map_err(|e| e.to_string()))
                .map(|text| Included {
                    text: Arc::from(text),
                    file: Arc::from(real.to_string_lossy().as_ref()),
                }),
        };
        self.files.insert(real, found.clone());
        found
    }

    fn validate(
        &mut self,
        root: &Path,
        path: &str,
        old: Option<(hd_base::Hash128, hd_base::Hash128)>,
        now: std::time::SystemTime,
    ) -> Option<(PathBuf, Option<hd_base::Hash128>, hd_base::Hash128)> {
        let real = self.resolve(root, path).ok()?;
        let meta = std::fs::metadata(&real).ok()?;
        let stamp = crate::disk::stamp(&meta, now);
        let content = match crate::affected::held_hash(old, stamp) {
            Some(hash) => hash,
            None => hd_project::content_stamp(self.read(root, path).ok()?.text.as_bytes()),
        };
        Some((real, stamp, content))
    }
}

/// The report of an include line of `file` that cannot be read.
fn diag(file: &str, error: &IncludeError) -> Diag {
    let mut d = Diag::error(
        Some(hd_diag::Code::DocInclude),
        &format!("cannot include `{}`: {}", error.path, error.message),
    )
    .at(file, Some(error.line));
    d.column = Some(error.column);
    d.end_line = Some(error.line);
    d.end_column = Some(error.end_column);
    d
}

/// The include-dependent part of existing command report/build keys.
/// A source-keyed descriptor avoids reading or lexing unchanged HD sources.
/// Settled Markdown reuses the existing stamp -> content-hash policy.
pub(crate) fn fingerprint(
    program: &crate::disk::Program,
    store: &dyn hd_cache::CacheStore,
    key: &hd_driver::ResultKey,
    only: Option<&str>,
) -> Option<hd_base::Hash128> {
    if program.single_file {
        return Some(hd_base::Hash128::default());
    }
    let now = std::time::SystemTime::now();
    let mut client = hd_base::StableHasher::new("doc-include-dependencies-v1");
    client.str(only.unwrap_or(""));
    let client = client.finish();
    let decode = |bytes: &[u8]| {
        let mut r = hd_base::wire::Reader::new(bytes);
        let rows: Vec<(String, Option<hd_base::Hash128>, hd_base::Hash128)> = (0..r.count())
            .map(|_| {
                let path = r.str().to_owned();
                let stamp = (r.u8() != 0).then(|| r.hash());
                (path, stamp, r.hash())
            })
            .collect();
        (r.ok() && r.at_end()).then_some(rows)
    };
    let stored = key.read(store, client);
    let mut rows = stored.as_deref().and_then(decode);
    let mut changed = rows.is_none();
    if rows.is_none() {
        let mut files = Vec::new();
        for flag in hd_driver::source_flags(&program.package, &program.sources, store) {
            if !flag.doc_includes
                || !flag.path.starts_with("src/")
                || only.is_some_and(|p| p != flag.path)
            {
                continue;
            }
            let text = program.sources.text(&flag.path)?;
            files.push((flag.path, text));
        }
        let mut found = hd_base::HashSet::default();
        let mut discovered = Vec::new();
        // What a run that misses reads next.
        for read in program.sources.documentation(Wants::DocTests, &files) {
            for path in &read.ok()?.includes {
                if found.insert(path.clone()) {
                    discovered.push((path.clone(), None, hd_base::Hash128::default()));
                }
            }
        }
        rows = Some(discovered);
    }
    let mut rows = rows?;
    let mut hash = hd_base::StableHasher::new("doc-includes-v1");
    // cost: one cached descriptor lookup; one containment/metadata validation
    // per distinct requested path. Only changed/racy files are read and hashed.
    for (path, previous, content) in &mut rows {
        let (real, stamp, current) = program.sources.with_doc_cache(|cache, root| {
            cache.validate(root, path, previous.map(|s| (s, *content)), now)
        })??;
        changed |= *previous != stamp || *content != current;
        *previous = stamp;
        *content = current;
        hash.str(path);
        hash.str(&real.to_string_lossy());
        hash.hash(current);
    }
    if changed {
        let mut w = hd_base::wire::Writer::default();
        w.len_of(&rows);
        for (path, stamp, content) in &rows {
            w.str(path);
            w.u8(u8::from(stamp.is_some()));
            if let Some(stamp) = stamp {
                w.hash(*stamp);
            }
            w.hash(*content);
        }
        key.write(store, client, &w.bytes);
    }
    Some(hash.finish())
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use hd_stages::examples::{Documentation, Wants};

    use super::Cache;

    /// What `cache` gives for `source`, or the message of its bad line.
    fn read(
        cache: &mut Cache,
        root: &Path,
        file: &str,
        source: &str,
    ) -> Result<Arc<Documentation>, String> {
        let files = [(file.to_owned(), Arc::from(source))];
        let mut read = cache.documentation(root, Wants::DocTests, &files);
        read.remove(0).map_err(|e| e.message.clone())
    }

    /// An installed std, a tree with its manifest and no checkout, serves
    /// an include from its manifest: read once and verified, expanded for
    /// pages and doc tests alike, and never outside the std root.
    #[test]
    fn a_std_include_resolves_in_an_installed_std() -> Result<(), Box<dyn std::error::Error>> {
        use hd_project::SourceSet as _;
        use hd_project::std_bundle::decode_manifest;

        hd_testkit::install_parser();
        let root = hd_testkit::Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "doc-includes-std",
        );
        let source = include_str!("doc_include_std_time.hd");
        let guide = include_str!("doc_include_std_time.md");
        let files = [("guides/time.md", guide), ("time.hd", source)];
        let manifest = hd_testkit::std_archive(&files, Some("0.0.0"));
        let hash = decode_manifest(&manifest)?.hash;
        std::fs::create_dir_all(root.join("guides"))?;
        std::fs::write(root.join("guides/time.md"), guide)?;
        std::fs::write(root.join("time.hd"), source)?;
        std::fs::write(root.join("outside.md"), "Not shipped.")?;
        std::fs::write(root.join(hd_deps::stdlib::MANIFEST), &manifest)?;
        let open = || {
            hd_deps::stdlib::StdSources::open(
                &root,
                &root.join(hd_deps::stdlib::MANIFEST),
                hash,
                "0.0.0",
                "reinstall",
            )
        };
        let sources = open()?;
        assert_eq!(
            sources
                .list()
                .iter()
                .map(|e| e.path.as_str())
                .collect::<Vec<_>>(),
            ["time.hd"],
            "an included document is no module"
        );
        let mut cache = Cache::std(&root, sources.clone());
        assert_eq!(
            cache.read_included("guides/time.md").as_deref(),
            Some(guide)
        );
        assert_eq!(cache.reads, 1, "one read per included file");
        let found = read(&mut cache, &root, "time.hd", source)?;
        assert_eq!(
            (found.tests.iter())
                .map(|t| t.name.as_str())
                .collect::<Vec<_>>(),
            ["doc time[0]"]
        );
        assert_eq!(cache.reads, 1);
        // Files outside the manifest, or outside the root, are no includes.
        assert_eq!(cache.read_included("outside.md"), None);
        assert!(
            sources.errors().is_empty(),
            "an unlisted file reads nothing"
        );
        // A changed document does not match its manifest: an installation error.
        std::fs::write(root.join("guides/time.md"), "Edited guide.")?;
        let changed = open()?;
        let mut cache = Cache::std(&root, changed.clone());
        assert!(
            read(&mut cache, &root, "time.hd", source).is_err_and(|e| e.contains("guides/time.md"))
        );
        assert!(changed.has_read_errors());
        Ok(())
    }

    #[test]
    fn shared_includes_read_once_and_expansion_is_not_recursive()
    -> Result<(), Box<dyn std::error::Error>> {
        hd_testkit::install_parser();
        let root = hd_testkit::Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "doc-includes-work",
        );
        let deep = (0..20).map(|_| "deep").collect::<Vec<_>>().join("/");
        std::fs::create_dir_all(root.join(&deep))?;
        std::fs::write(
            root.join(&deep).join("guide.md"),
            "A guide.\n@include(\"missing.md\")\n```hd\nanswer()\n```\n",
        )?;
        for width in [250, 1000] {
            let mut cache = Cache::default();
            let files: Vec<(String, Arc<str>)> = (0..width)
                .map(|i| {
                    let path = format!("{}{deep}/guide.md", if i % 2 == 0 { "" } else { "./" });
                    let text = include_str!("doc_include_directive.hd").replace("guide.md", &path);
                    (format!("src/item{i}.hd"), Arc::from(text))
                })
                .collect();
            for read in cache.documentation(&root, Wants::DocTests, &files) {
                let read = read.map_err(|e| e.message.clone())?;
                assert_eq!(read.includes, [format!("{deep}/guide.md")]);
                let [test] = &read.tests[..] else {
                    return Err("one doc test per file".into());
                };
                assert_eq!(
                    test.lines.iter().map(|l| l.line).collect::<Vec<_>>(),
                    [4, 4]
                );
                assert!(!test.lines[1].comment);
                assert_eq!(
                    cache.display(&test.lines[1].file),
                    Some(format!("{deep}/guide.md"))
                );
            }
            assert_eq!(cache.reads, 1, "one physical read at width {width}");
        }
        Ok(())
    }

    #[test]
    fn include_markers_in_string_contents_are_not_documentation()
    -> Result<(), Box<dyn std::error::Error>> {
        hd_testkit::install_parser();
        let root = hd_testkit::Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "doc-includes-string",
        );
        let mut cache = Cache::default();
        let source = include_str!("doc_include_marker_string.hd");
        let found = read(&mut cache, &root, "src/lib.hd", source)?;
        assert!(found.includes.is_empty());
        assert_eq!(cache.reads, 0);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn settled_include_validation_reads_no_unchanged_content()
    -> Result<(), Box<dyn std::error::Error>> {
        hd_testkit::install_parser();
        let root = hd_testkit::Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "doc-includes-settled",
        );
        std::fs::write(root.join("guide.md"), "A guide.")?;
        let now =
            std::time::SystemTime::now() + crate::disk::SETTLE + std::time::Duration::from_secs(1);
        let mut cold = Cache::default();
        let (_, stamp, content) = cold
            .validate(&root, "guide.md", None, now)
            .ok_or("cold validation")?;
        assert_eq!(cold.reads, 1);
        let old = Some((stamp.ok_or("a settled stamp")?, content));
        let mut warm = Cache::default();
        let (_, was, hash) = warm
            .validate(&root, "guide.md", old, now)
            .ok_or("warm validation")?;
        assert_eq!((was, hash), (stamp, content));
        assert_eq!(warm.reads, 0);
        assert!(
            warm.documented.is_empty(),
            "no source is read on a warm dependency hit"
        );
        std::fs::remove_file(root.join("guide.md"))?;
        assert!(
            Cache::default()
                .validate(&root, "guide.md", old, now)
                .is_none()
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_symbolic_link_cannot_read_outside_the_package() -> Result<(), Box<dyn std::error::Error>> {
        hd_testkit::install_parser();
        let root = hd_testkit::Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "doc-includes-symlink",
        );
        let outside = hd_testkit::Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "doc-includes-outside",
        );
        std::fs::write(outside.join("guide.md"), "Outside.")?;
        std::os::unix::fs::symlink(outside.join("guide.md"), root.join("guide.md"))?;
        let mut cache = Cache::default();
        let source = include_str!("doc_include_directive.hd");
        let result = read(&mut cache, &root, "src/lib.hd", source);
        assert!(result.is_err_and(|e| e.contains("through a symbolic link")));
        assert_eq!(cache.reads, 0);
        Ok(())
    }
}
