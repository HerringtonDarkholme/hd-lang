//! Package-owned host traits and their manifest declarations.
use hd_base::{FileId, Span};
use hd_diag::{Code, DiagBuf};
use hd_project::{ModuleTable, SourceSet};
use hd_resolve::Src;
use hd_syntax::{NodeRef, Parse, SyntaxKind, TokenKind};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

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
}

/// Check source/manifest agreement on every build, including cache hits.
/// Only a file containing a possible marker or a listed trait is parsed;
/// unused executable bodies are never checked as a side effect.
pub fn check_host_declarations(
    table: &ModuleTable,
    texts: &impl std::ops::Index<usize, Output = Arc<str>>,
    host_marker: &dyn Fn(usize) -> bool,
    parsed: &[OnceLock<Parse>],
    packages: &[HostPackage],
    declaration_sources: &[&dyn SourceSet],
    diags: &mut DiagBuf,
) {
    let packages = hd_base::btree_map(packages.iter().map(|p| (p.package, p)));
    // cost: index the manifest once, then probe by module and trait.
    let mut listed = BTreeSet::new();
    let mut modules = BTreeSet::new();
    for package in packages.values() {
        if let Some(declarations) = &package.declarations {
            for path in declarations.trait_paths() {
                listed.insert((package.package, path));
                modules.insert((
                    package.package,
                    path.rsplit_once('.').map_or("", |(m, _)| m),
                ));
            }
        }
    }
    let mut found = BTreeSet::new();
    let mut declared = BTreeMap::new();
    for (m, module) in table.modules.iter().enumerate() {
        // The compiler-owned standard library has no package manifest input.
        if table.identities[usize::from(module.package)] == "std" {
            continue;
        }
        let package = packages.get(&module.package).copied();
        let root = &table.roots[usize::from(module.package)];
        let relative = module
            .path
            .strip_prefix(root)
            .unwrap_or("")
            .trim_start_matches('.');
        let lists_module = modules.contains(&(module.package, relative));
        if !(lists_module || host_marker(m)) {
            continue;
        }
        let fresh;
        let parse = if let Some(p) = parsed[m].get() {
            p
        } else {
            fresh = hd_syntax::parse(texts[m].as_bytes());
            &fresh
        };
        let src = Src {
            parse,
            text: &texts[m],
            file: module.file,
        };
        for node in src
            .root()
            .children()
            .filter(|n| n.kind() == SyntaxKind::TraitDecl)
        {
            let Some(name) = src.name_after(node, TokenKind::KwTrait) else {
                continue;
            };
            let name_span = src.token_span(name);
            let name = src.text(name);
            let path = qualified(relative, name);
            declared.insert((module.package, path.clone()), name_span);
            let Some((span, bare)) = marker(&src, node) else {
                continue;
            };
            found.insert((module.package, path.clone()));
            let manifest = package.map_or("hd.toml", |p| p.manifest.as_str());
            let line = package
                .and_then(|p| p.declarations.as_ref())
                .map_or(1, |d| d.line);
            let why = if !src.is_pub(node) {
                Some("`@host` precedes only a package-owned `pub trait`")
            } else if !bare {
                Some("write bare `@host`, without arguments or type arguments")
            } else {
                None
            };
            // A generic host trait is an error at its parameters
            // (`module.host.package.not-generic`), so no listing helps.
            let generic = Src::child(node, SyntaxKind::GenericParameterList).is_some();
            if why.is_none() && !generic && !listed.contains(&(module.package, path.as_str())) {
                diags.error(Code::InvalidManifest, span, &format!(
                    "host trait `{path}` is marked `@host` here but is missing from `[host]` at {manifest}:{line}; list `{path}` in its owning package's manifest"
                ));
            }
            if let Some(why) = why
                && !diags
                    .primary
                    .iter()
                    .zip(&diags.code)
                    .any(|(s, c)| *s == span && *c == Code::DecoratorTargetKind)
            {
                diags.error(Code::DecoratorTargetKind, span, why);
            }
        }
    }
    for package in packages.values() {
        let Some(declarations) = &package.declarations else {
            continue;
        };
        // cost: a single source listing per package with missing declarations,
        // and one parse per matching file even if it declares several traits.
        if let Some(sources) = declaration_sources.get(usize::from(package.package)) {
            let missing: BTreeSet<_> = declarations
                .trait_paths()
                .filter(|p| !found.contains(&(package.package, (*p).to_owned())))
                .map(|p| p.rsplit_once('.').map_or("", |(m, _)| m))
                .collect();
            if !missing.is_empty() {
                for file in sources.list() {
                    let module = hd_project::module_below(&file.path);
                    if !missing.contains(module.as_str()) {
                        continue;
                    }
                    let Some(bytes) = sources.read(&file.path) else {
                        continue;
                    };
                    let text = String::from_utf8_lossy(&bytes);
                    let src = Src {
                        parse: &hd_syntax::parse(text.as_bytes()),
                        text: &text,
                        file: FileId::NONE,
                    };
                    for node in src
                        .root()
                        .children()
                        .filter(|n| n.kind() == SyntaxKind::TraitDecl && src.is_pub(*n))
                    {
                        if let Some(name) = src.name_after(node, TokenKind::KwTrait)
                            && marker(&src, node).is_some_and(|(_, bare)| bare)
                        {
                            found.insert((package.package, qualified(&module, src.text(name))));
                        }
                    }
                }
            }
        }
        for entry in declarations.providers.iter().flatten() {
            let path = &entry.trait_path;
            if found.contains(&(package.package, path.clone())) {
                continue;
            }
            let module_path = path.rsplit_once('.').map_or("", |(p, _)| p);
            let target = if module_path.is_empty() {
                table.roots[usize::from(package.package)].clone()
            } else {
                format!(
                    "{}.{module_path}",
                    table.roots[usize::from(package.package)]
                )
            };
            let module = table
                .module(&target)
                .map(|m| &table.modules[m.idx()])
                .filter(|m| m.package == package.package);
            let span = declared
                .get(&(package.package, path.clone()))
                .copied()
                .unwrap_or(Span {
                    file: module.map_or(FileId::NONE, |m| m.file),
                    lo: 0,
                    hi: 0,
                });
            let source = module.map_or(target, |m| table.files[m.file.idx()].clone());
            diags.error(Code::InvalidManifest, span, &format!(
                "host trait `{path}` is listed at {}:{} but has no package-owned `@host pub trait` declaration in {source}; mark the owning trait or remove the manifest entry",
                package.manifest, entry.line,
            ));
        }
    }
}

fn qualified(module: &str, name: &str) -> String {
    if module.is_empty() {
        name.to_owned()
    } else {
        format!("{module}.{name}")
    }
}

fn marker(src: &Src<'_>, node: NodeRef<'_>) -> Option<(Span, bool)> {
    node.children()
        .filter(|n| n.kind() == SyntaxKind::Decorator)
        .find_map(|d| {
            let mut callee = d.children().next()?;
            let bare = callee.kind() == SyntaxKind::NameExpr;
            for kind in [SyntaxKind::CallExpr, SyntaxKind::TypeArgsExpr] {
                if callee.kind() == kind {
                    callee = callee.children().next()?;
                }
            }
            (callee.kind() == SyntaxKind::NameExpr && src.text(src.first_ident(callee)?) == "host")
                .then(|| (src.span(d), bare))
        })
}
