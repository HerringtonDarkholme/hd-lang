//! One-level documentation includes, shared by rendering and doc-test collection.
//! Like rustc's `include_str!`, load UTF-8 at the directive's source span;
//! unlike it, paths are package-relative and cannot escape the package.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use hd_base::HashMap;
use hd_project::SourceSet as _;

use crate::report::Diag;

pub(crate) struct Expanded {
    pub(crate) text: String,
    /// Expanded source line -> original file and 1-based line.
    pub(crate) lines: Vec<Origin>,
    includes: Vec<String>,
}

#[derive(Clone)]
pub(crate) struct Origin {
    pub(crate) file: Arc<str>,
    pub(crate) line: u32,
    pub(crate) comment: bool,
}

#[derive(Clone)]
struct Included {
    text: Arc<str>,
    file: Arc<str>,
}

#[derive(Default)]
pub(crate) struct Cache {
    root: Option<Result<PathBuf, String>>,
    files: HashMap<PathBuf, Result<Included, String>>,
    paths: HashMap<PathBuf, Result<PathBuf, String>>,
    expanded: HashMap<String, Result<Arc<Expanded>, Arc<Diag>>>,
    #[cfg(test)]
    reads: usize,
}

impl Cache {
    /// cost: output bytes plus one indexed lookup per include line.
    pub(crate) fn documentation(&self, text: &str) -> String {
        let root = self.root.as_ref().and_then(|r| r.as_ref().ok());
        text.lines()
            .map(|line| {
                let content = hd_project::doc_include_text_path(line)
                    .and_then(|path| self.paths.get(&root?.join(path)))
                    .and_then(|path| path.as_ref().ok())
                    .and_then(|path| self.files.get(path))
                    .and_then(|f| f.as_ref().ok());
                content.map_or_else(
                    || line.to_owned(),
                    |f| f.text.lines().collect::<Vec<_>>().join("\n"),
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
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
        self.expanded.remove(file);
    }

    pub(crate) fn expand(
        &mut self,
        root: &Path,
        file: &str,
        text: &str,
    ) -> Result<Arc<Expanded>, Arc<Diag>> {
        if let Some(found) = self.expanded.get(file) {
            return found.clone();
        }
        let result = self.expand_source(root, file, text).map(Arc::new);
        self.expanded.insert(file.to_owned(), result.clone());
        result
    }

    // cost: one path-component pass; canonicalization is cached by spelling.
    fn resolve(&mut self, root: &Path, path: &str) -> Result<PathBuf, String> {
        let relative = Path::new(path);
        if relative.is_absolute() {
            return Err("the include path must be relative to the package root".to_owned());
        }
        let mut clean = PathBuf::new();
        for part in relative.components() {
            match part {
                Component::Normal(p) => clean.push(p),
                Component::CurDir => {}
                Component::ParentDir if clean.pop() => {}
                _ => return Err("the include path leaves the package root".to_owned()),
            }
        }
        let root = self
            .root
            .get_or_insert_with(|| root.canonicalize().map_err(|e| e.to_string()))
            .as_ref()
            .map_err(Clone::clone)?;
        let joined = root.join(relative);
        self.paths
            .entry(joined.clone())
            .or_insert_with(|| {
                let real = joined.canonicalize().map_err(|e| e.to_string())?;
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
        let found = crate::disk::read_regular(&real)
            .ok_or_else(|| "cannot read a regular file".to_owned())
            .and_then(|bytes| String::from_utf8(bytes).map_err(|e| e.to_string()))
            .map(|text| Included {
                text: Arc::from(text),
                file: Arc::from(real.to_string_lossy().as_ref()),
            });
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

    fn expand_source(
        &mut self,
        root: &Path,
        file: &str,
        text: &str,
    ) -> Result<Expanded, Arc<Diag>> {
        let lexed = hd_syntax::lex(text.as_bytes());
        let toks = &lexed.tokens;
        let mut replacements = HashMap::default();
        let mut includes = Vec::new();
        // cost: one lexer/comment census per source per command. Included files
        // are read once by canonical path; repeated uses only copy output bytes.
        for (i, kind) in toks.com_kind.iter().enumerate() {
            if !matches!(
                kind,
                hd_syntax::CommentKind::Doc | hd_syntax::CommentKind::ModuleDoc
            ) {
                continue;
            }
            let lo = toks.com_start[i] as usize;
            let hi = toks.com_end[i] as usize;
            let Some(path) = hd_project::doc_include_path(&text[lo..hi]) else {
                continue;
            };
            let line = toks.line_of(toks.com_start[i]);
            let start = toks.line_start[line] as usize;
            if !text[start..lo].chars().all(char::is_whitespace) {
                continue;
            }
            let content = self.read(root, path).map_err(|error| {
                let mut d = Diag::error(
                    Some(hd_diag::Code::DocInclude),
                    &format!("cannot include `{path}`: {error}"),
                )
                .at(file, Some(line + 1));
                d.column = Some(text[start..lo].chars().count() + 1);
                d.end_line = Some(line + 1);
                d.end_column = Some(text[start..hi].chars().count() + 1);
                Arc::new(d)
            })?;
            includes.push(path.to_owned());
            replacements.insert(line, (text[start..lo].to_owned(), content));
        }
        let mut expanded = Expanded {
            text: String::new(),
            lines: Vec::new(),
            includes,
        };
        let source: Arc<str> = Arc::from(file);
        for (line, original) in text.lines().enumerate() {
            let at = u32::try_from(line + 1).unwrap_or(u32::MAX);
            if let Some((indent, content)) = replacements.get(&line) {
                // Only original source comments are visited: included directives
                // stay literal, and no input-controlled expansion recursion exists.
                for (index, included) in content
                    .text
                    .lines()
                    .chain(content.text.is_empty().then_some(""))
                    .enumerate()
                {
                    expanded.text.push_str(indent);
                    expanded.text.push_str("## ");
                    expanded.text.push_str(included);
                    expanded.text.push('\n');
                    expanded.lines.push(Origin {
                        file: Arc::clone(&content.file),
                        line: u32::try_from(index + 1).unwrap_or(u32::MAX),
                        comment: false,
                    });
                }
            } else {
                expanded.text.push_str(original);
                expanded.text.push('\n');
                expanded.lines.push(Origin {
                    file: Arc::clone(&source),
                    line: at,
                    comment: true,
                });
            }
        }
        Ok(expanded)
    }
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
        let mut found = hd_base::HashSet::default();
        let mut discovered = Vec::new();
        for flag in hd_driver::source_flags(&program.package, &program.sources, store) {
            if !flag.doc_includes
                || !flag.path.starts_with("src/")
                || only.is_some_and(|p| p != flag.path)
            {
                continue;
            }
            let bytes = program.sources.read(&flag.path)?;
            let text = program
                .sources
                .doc_text(&flag.path, &String::from_utf8_lossy(&bytes))
                .ok()?;
            for path in &text.includes {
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
    use super::Cache;

    #[test]
    fn std_documentation_has_no_unshipped_include_directives()
    -> Result<(), Box<dyn std::error::Error>> {
        use hd_project::SourceSet as _;

        let sources = hd_deps::stdlib::StdSources::open(
            std::path::Path::new(hd_driver::DEV_STD_ROOT),
            std::path::Path::new(hd_driver::DEV_STD_MANIFEST),
            hd_driver::NATIVE_STD_HASH,
            env!("CARGO_PKG_VERSION"),
            "rebuild the checkout's standard library",
        )?;
        // cost: one manifest walk and each std source read once, reusing its verified skim.
        for entry in sources.list() {
            // Attest the actual checkout bytes before trusting their cached skim.
            drop(
                sources
                    .text(&entry.path)
                    .ok_or_else(|| format!("cannot read matching std source: {}", entry.path))?,
            );
            let skim = sources
                .precomputed_skim(&entry.path)
                .ok_or_else(|| format!("missing std skim: {}", entry.path))?;
            assert!(
                !skim.doc_includes,
                "{}: std documentation includes need an approved sidecar/staging change",
                entry.path
            );
        }
        Ok(())
    }

    #[test]
    fn shared_includes_read_once_and_expansion_is_not_recursive()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = hd_testkit::Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "doc-includes-work",
        );
        let deep = (0..20).map(|_| "deep").collect::<Vec<_>>().join("/");
        std::fs::create_dir_all(root.join(&deep))?;
        std::fs::write(
            root.join(&deep).join("guide.md"),
            "A guide.\n@include(\"missing.md\")\n",
        )?;
        for width in [250, 1000] {
            let mut cache = Cache::default();
            for i in 0..width {
                let path = format!("{}{deep}/guide.md", if i % 2 == 0 { "" } else { "./" });
                let source = include_str!("doc_include_directive.hd").replace("guide.md", &path);
                let text = cache
                    .expand(&root, &format!("src/item{i}.hd"), &source)
                    .map_err(|e| e.text())?;
                assert_eq!(
                    text.lines.iter().map(|o| o.line).collect::<Vec<_>>(),
                    [1, 2, 2]
                );
                let included = text.lines.first().ok_or("missing include origin")?;
                assert_eq!(
                    cache.display(&included.file),
                    Some(format!("{deep}/guide.md"))
                );
                assert!(text.text.contains("## @include(\"missing.md\")"));
            }
            assert_eq!(cache.reads, 1, "one physical read at width {width}");
        }
        Ok(())
    }

    #[test]
    fn include_markers_in_string_contents_are_not_documentation()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = hd_testkit::Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "doc-includes-string",
        );
        let mut cache = Cache::default();
        let source = include_str!("doc_include_marker_string.hd");
        let expanded = cache
            .expand(&root, "src/lib.hd", source)
            .map_err(|e| e.text())?;
        assert_eq!(expanded.text, source);
        assert_eq!(cache.reads, 0);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn settled_include_validation_reads_no_unchanged_content()
    -> Result<(), Box<dyn std::error::Error>> {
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
            warm.expanded.is_empty(),
            "no source lexing on a warm dependency hit"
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
        let result = cache.expand(
            &root,
            "src/lib.hd",
            include_str!("doc_include_directive.hd"),
        );
        assert!(result.is_err());
        assert_eq!(cache.reads, 0);
        Ok(())
    }
}
