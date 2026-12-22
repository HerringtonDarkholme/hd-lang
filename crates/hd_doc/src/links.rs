//! `` [`NAME`] `` links in documentation text (`cli.doc.link.*`). NAME is
//! resolved in the module scope the resolver built for the documented
//! item's module (`Package::scopes`): its own declarations and the names
//! its `use` declarations bind. A dotted NAME walks modules and members
//! from there. A name the scope does not bind is broken, as is a private
//! item of a run without `--private`.

use hd_base::{HashMap, HashSet};
use std::cell::RefCell;
use std::fmt::Write as _;

use hd_base::{DefId, Symbol};
use hd_intern::{PathTable, ShardedInterner};
use hd_resolve::{ItemData, KnownItems, Named, Names, decode_items};
use hd_types::AdtId;
use hd_types::{InternPool, TyData};

use crate::exports::Exports;
use crate::items::{self, Declared};
use crate::{Package, module_path, page_stem, stdref};

/// A link that names no documented item (`cli.doc.link.broken.lint`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokenLink {
    /// The module whose documentation holds the link, as `pkg` or
    /// `shop.cart`.
    pub module: String,
    /// The NAME as written.
    pub name: String,
    /// Whether NAME resolves to a private item that this run does not
    /// document, rather than to nothing.
    pub private: bool,
}

/// What a NAME resolved to.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// An item or module of this package, on its page.
    Page {
        stem: String,
        anchor: Option<String>,
        /// The kind of the item the anchor names, which gives its HTML
        /// page (`cli.doc.item-page`); `None` for a module.
        kind: Option<&'static str>,
    },
    /// A link to the standard library reference.
    Std(String),
    /// Checked, but shown as code: a dependency item, a std module.
    Plain,
    Broken {
        private: bool,
    },
}

/// Where a walk stands.
enum At {
    Module(String),
    Item {
        module: String,
        name: String,
        member: Option<String>,
    },
}

/// What a page's links are relative to.
pub(crate) struct Site<'a> {
    /// The documented module's full path.
    pub module: &'a str,
    /// The directory the text is read from, below the output directory.
    pub dir: &'a str,
    /// The page's own stem: a link to it is the bare anchor.
    pub here: Option<&'a str>,
    /// `md` or `html`: the extension of the pages linked to.
    pub ext: &'a str,
}

pub(crate) struct Links<'a> {
    pub(super) implementations: crate::impls::Index,
    p: &'a Package<'a>,
    scopes: HashMap<&'a str, HashMap<&'a str, &'a Named>>,
    /// The package's declarations by full module path.
    decls: HashMap<String, HashMap<String, Declared>>,
    /// The anchors each package page has.
    anchors: HashMap<String, HashSet<String>>,
    inline: HashSet<(String, String)>,
    /// The kind of each documented item, by its module and name.
    kinds: HashMap<(String, String), &'static str>,
    /// The dependencies' public items, by `module.name` and
    /// `module.name.member`.
    dep_items: HashSet<String>,
    /// The dependencies' re-exports, from their interfaces: (module,
    /// name) to the declaring module and name.
    dep_exports: HashMap<(String, String), (String, String)>,
    /// The re-exports of the package and of std, from their sources.
    ex: Exports<'a>,
    modules: HashSet<String>,
    broken: RefCell<Vec<BrokenLink>>,
}

impl<'a> Links<'a> {
    pub(crate) fn new(p: &'a Package<'a>) -> Self {
        let scopes = p
            .scopes
            .iter()
            .map(|(m, names)| {
                let map = names.iter().map(|(n, t)| (n.as_str(), t)).collect();
                (m.as_str(), map)
            })
            .collect();
        let mut implementations = crate::impls::Index::default();
        let mut decls = HashMap::default();
        let mut anchors = HashMap::default();
        let mut inline = HashSet::default();
        let mut kinds = HashMap::default();
        let mut modules = HashSet::default();
        for m in p.modules {
            let parse = hd_syntax::parse(m.text.as_bytes());
            let path = module_path(p, m.path);
            for (tr, ty, mut w) in items::written(m.text, &parse, &path) {
                if let Some(expand) = if p.root == "std" {
                    p.std_documentation
                } else {
                    p.documentation
                } {
                    w.head.doc = expand(&w.head.doc);
                }
                implementations.add(&tr, &ty, w);
            }
            let shown = items::items(m.text, &parse, p.private, p.root == "std");
            let set = shown
                .iter()
                .flat_map(|it| {
                    std::iter::once(it.section.anchor.clone())
                        .chain(it.members.iter().map(|s| s.anchor.clone()))
                })
                .collect();
            anchors.insert(path.clone(), set);
            for it in &shown {
                for (_, member) in &it.section.signature.inline {
                    inline.insert((path.clone(), format!("{}.{member}", it.section.anchor)));
                }
                kinds.insert(
                    (path.clone(), it.section.anchor.clone()),
                    crate::kind_of(&it.section.signature.text).0,
                );
            }
            decls.insert(
                path.clone(),
                items::declared(m.text, &parse)
                    .into_iter()
                    .map(|d| (d.name.clone(), d))
                    .collect(),
            );
            modules.insert(path);
        }
        let mut links = Self {
            implementations,
            p,
            scopes,
            decls,
            anchors,
            inline,
            kinds,
            dep_items: HashSet::default(),
            dep_exports: HashMap::default(),
            ex: Exports::new(p),
            modules,
            broken: RefCell::default(),
        };
        links.read_ifaces();
        links
    }

    pub(super) fn index_impls(&mut self, lines: &crate::impls::ImplLines) {
        self.implementations.reverse(lines, &self.ex);
    }
    pub(super) fn local_item(&self, module: &str, name: &str, site: &Site<'_>) -> Option<String> {
        match self.package(&Self::item(module, name)) {
            Outcome::Page { stem, anchor, kind } => {
                Some(href(&stem, anchor.as_deref(), kind, site))
            }
            _ => None,
        }
    }
    /// The exports and public items of the units outside this package and
    /// `std`, which the checks of dependency links read.
    fn read_ifaces(&mut self) {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let known = KnownItems::new(&paths);
        let names = Names {
            pool: &pool,
            paths: &paths,
            syms: &syms,
            known: &known,
        };
        let below = format!("{}.", self.p.root);
        for (unit, blob) in self.p.ifaces {
            let root = unit.split('.').next().unwrap_or("");
            if root == "std" || unit == self.p.root || unit.starts_with(&below) {
                continue;
            }
            let Some((items, exports)) = decode_items(&names, blob) else {
                continue;
            };
            let public: HashSet<DefId> = items.iter().filter(|i| i.public).map(|i| i.def).collect();
            for it in items.iter().filter(|i| i.public) {
                let module = names.module_of(it.def);
                let name = names.display_name(it.def).to_owned();
                self.modules.insert(module.clone());
                let key = format!("{module}.{name}");
                let members: Vec<Symbol> = match &it.data {
                    ItemData::Struct(fields, _) => {
                        fields.iter().filter(|f| f.public).map(|f| f.name).collect()
                    }
                    ItemData::Enum {
                        shared, variants, ..
                    } => shared
                        .iter()
                        .filter(|f| f.public)
                        .map(|f| f.name)
                        .chain(variants.iter().map(|v| v.name))
                        .collect(),
                    ItemData::Trait(t) => t
                        .methods
                        .iter()
                        .map(|m| m.0)
                        .chain(t.assoc.iter().map(|a| a.0))
                        .collect(),
                    _ => Vec::new(),
                };
                for m in members {
                    self.dep_items.insert(format!("{key}.{}", names.text(m)));
                }
                if let ItemData::Impl {
                    trait_,
                    self_ty,
                    methods,
                    ..
                } = &it.data
                    && *trait_ == DefId::NONE
                    && let TyData::Adt(AdtId::Declared(def), _) = pool.get(*self_ty)
                {
                    let owner = format!("{}.{}", names.module_of(def), names.display_name(def));
                    for (m, _) in methods.iter().filter(|(_, d)| public.contains(d)) {
                        self.dep_items.insert(format!("{owner}.{}", names.text(*m)));
                    }
                }
                self.dep_items.insert(key);
            }
            for e in exports {
                let to = (names.module_of(e.def), names.display_name(e.def).to_owned());
                self.modules.insert(e.module.clone());
                self.dep_exports
                    .insert((e.module, names.text(e.name).to_owned()), to);
            }
        }
    }

    /// The re-export index of the package and std.
    pub(crate) fn exports(&self) -> &Exports<'a> {
        &self.ex
    }

    /// The links that resolved to nothing so far, once each.
    pub(crate) fn broken(&self) -> Vec<BrokenLink> {
        self.broken.borrow().clone()
    }

    /// `text` with each `` [`NAME`] `` replaced: by a link to its target
    /// when it resolves, else by NAME in code.
    pub(crate) fn resolve(&self, text: &str, at: &Site<'_>) -> String {
        let mut out = String::new();
        if at.ext == "md" {
            return crate::markup::plain(text, |name| {
                let target = self.locate(at.module, name)?;
                if matches!(self.outcome(&target), Outcome::Broken { .. }) {
                    return None;
                }
                Some(match target {
                    At::Module(m) => self.ex.argument(&m),
                    At::Item {
                        module,
                        name,
                        member,
                    } => {
                        let (home, public) = self
                            .ex
                            .home(&module, &name)
                            .cloned()
                            .unwrap_or((module, name));
                        let mut path = format!("{}.{public}", self.ex.argument(&home));
                        if let Some(member) = member {
                            path.push('.');
                            path.push_str(&member);
                        }
                        path
                    }
                })
            });
        }
        let mut fenced = false;
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                out.push('\n');
            }
            if line.trim_start().starts_with("```") {
                fenced = !fenced;
            }
            if fenced || line.trim_start().starts_with("```") {
                out.push_str(line);
            } else {
                self.line(line, at, &mut out);
            }
        }
        if self.p.root == "std" {
            stdref::spec_paths(&out)
        } else {
            out
        }
    }

    /// One line of text: links in it are resolved, code spans copied as
    /// written.
    fn line(&self, line: &str, at: &Site<'_>, out: &mut String) {
        let mut rest = line;
        while let Some(i) = rest.find('`') {
            // A `[` right before the backtick opens a link, not a code span.
            let start = if rest[..i].ends_with('[') { i - 1 } else { i };
            out.push_str(&rest[..start]);
            rest = &rest[start..];
            if let Some((name, used)) = shortcut(rest) {
                self.link(name, at, out);
                rest = &rest[used..];
                continue;
            }
            if rest.starts_with('[') {
                out.push('[');
                rest = &rest[1..];
            }
            let ticks = rest.len() - rest.trim_start_matches('`').len();
            let fence = "`".repeat(ticks);
            let end = rest[ticks..]
                .find(&fence)
                .map_or(rest.len(), |e| ticks + e + ticks);
            out.push_str(&rest[..end]);
            rest = &rest[end..];
        }
        out.push_str(rest);
    }

    fn link(&self, name: &str, at: &Site<'_>, out: &mut String) {
        match self.walk_to(at.module, name, at.ext == "html") {
            Outcome::Page { stem, anchor, kind } => {
                let href = href(&stem, anchor.as_deref(), kind, at);
                let _ = write!(out, "[`{name}`]({href})");
            }
            Outcome::Std(url) => {
                let _ = write!(out, "[`{name}`]({url})");
            }
            Outcome::Plain => {
                let _ = write!(out, "`{name}`");
            }
            Outcome::Broken { private } => {
                let b = BrokenLink {
                    module: at.module.to_owned(),
                    name: name.to_owned(),
                    private,
                };
                let mut all = self.broken.borrow_mut();
                if !all.contains(&b) {
                    all.push(b);
                }
                let _ = write!(out, "`{name}`");
            }
        }
    }

    /// Signature paths are implicit. A type parameter or a private type
    /// with no page is plain code and produces no broken-link finding.
    pub(crate) fn signature(&self, name: &str, html: &Site<'_>) -> Option<String> {
        match self.walk(html.module, name) {
            Outcome::Page {
                stem,
                anchor: Some(a),
                kind,
            } => Some(href(&stem, Some(&a), kind, html)),
            Outcome::Std(url) => Some(url),
            _ => None,
        }
    }

    /// The symbol id of NAME resolved from the scope of `module`, when it
    /// has a page here or in the standard library's reference: the module
    /// that documents it and its public name there, `std.collections.List`
    /// or `std.collections.List.push`; a module's path for a module.
    pub(crate) fn symbol(&self, module: &str, name: &str) -> Option<String> {
        let at = self.locate(module, name)?;
        match self.outcome(&at) {
            Outcome::Page { .. } | Outcome::Std(_) => {}
            Outcome::Plain | Outcome::Broken { .. } => return None,
        }
        Some(match at {
            At::Module(m) => m,
            At::Item {
                module,
                name,
                member,
            } => {
                let (home, public) = self
                    .ex
                    .home(&module, &name)
                    .map_or((module.clone(), name.clone()), |(h, p)| {
                        (h.clone(), p.clone())
                    });
                match member {
                    Some(m) => format!("{home}.{public}.{m}"),
                    None => format!("{home}.{public}"),
                }
            }
        })
    }

    /// NAME resolved from the scope of `module`.
    fn walk(&self, module: &str, name: &str) -> Outcome {
        self.walk_to(module, name, false)
    }

    fn walk_to(&self, module: &str, name: &str, html: bool) -> Outcome {
        let Some(at) = self.locate(module, name) else {
            return Outcome::Broken { private: false };
        };
        if html
            && let At::Item {
                module,
                name,
                member: Some(member),
            } = &at
            && self
                .inline
                .contains(&(module.clone(), format!("{name}.{member}")))
            && let Outcome::Page {
                stem,
                anchor: Some(item),
                kind,
            } = self.outcome(&Self::item(module, name))
        {
            return Outcome::Page {
                stem,
                anchor: Some(format!("{item}.{member}")),
                kind,
            };
        }
        self.outcome(&at)
    }

    /// Where NAME stands from the scope of `module`, before it is checked
    /// against the pages; `None` when it names nothing.
    fn locate(&self, module: &str, name: &str) -> Option<At> {
        let segs: Vec<&str> = name.split('.').collect();
        if segs.iter().any(|s| s.is_empty()) {
            return None;
        }
        let (mut at, rest) = match segs[0] {
            "std" => (At::Module("std".to_owned()), &segs[1..]),
            "pkg" => (At::Module(self.p.root.to_owned()), &segs[1..]),
            "dep" if segs.len() > 1 && self.p.deps.iter().any(|d| d.0 == segs[1]) => {
                let root = self.p.deps.iter().find(|d| d.0 == segs[1]);
                let root = root.map_or("", |d| d.1.as_str());
                (At::Module(root.to_owned()), &segs[2..])
            }
            first => {
                let bound = self.scopes.get(module).and_then(|s| s.get(first));
                match bound {
                    Some(Named::Module(m)) => (At::Module(m.clone()), &segs[1..]),
                    Some(Named::Item { module, name }) => (self.target(module, name), &segs[1..]),
                    None => return None,
                }
            }
        };
        for seg in rest {
            at = match at {
                At::Module(m) => {
                    let child = format!("{m}.{seg}");
                    if self.module_exists(&child) {
                        At::Module(child)
                    } else if let Some((dm, dn)) =
                        self.dep_exports.get(&(m.clone(), (*seg).to_owned()))
                    {
                        Self::item(dm, dn)
                    } else {
                        self.target(&m, seg)
                    }
                }
                At::Item {
                    module,
                    name,
                    member: None,
                } => At::Item {
                    module,
                    name,
                    member: Some((*seg).to_owned()),
                },
                At::Item { .. } => return None,
            };
        }
        // A built-in type's method is documented under the std module whose
        // `impl` block declares it: `string.split` is `std.text.string.split`.
        if let At::Item {
            module,
            name,
            member: Some(member),
        } = &mut at
            && module.split('.').next() == Some("std")
            && !self.ex.documents(module, &format!("{name}.{member}"))
            && let Some(home) = self.ex.builtin_home(name, member)
        {
            *module = home;
        }
        Some(at)
    }

    /// Where `name` of `module` stands: the item its `pub use` chain
    /// reaches (`module.pub-use.identity`), or the name as written.
    /// A std name stays as written: `Exports::reference` follows it, and falls
    /// back to the reference of the module it is named through.
    fn target(&self, module: &str, name: &str) -> At {
        if self.p.root != "std" && module.split('.').next() == Some("std") {
            return Self::item(module, name);
        }
        let (module, name) = self
            .ex
            .resolve(module, name)
            .unwrap_or_else(|| (module.to_owned(), name.to_owned()));
        Self::item(&module, &name)
    }

    fn item(module: &str, name: &str) -> At {
        At::Item {
            module: module.to_owned(),
            name: name.to_owned(),
            member: None,
        }
    }

    fn module_exists(&self, m: &str) -> bool {
        self.modules.contains(m) || stdref::has_module(self.p, m)
    }

    fn outcome(&self, at: &At) -> Outcome {
        let module = match at {
            At::Module(m) | At::Item { module: m, .. } => m,
        };
        let root = module.split('.').next().unwrap_or("");
        if root == "std" && root != self.p.root {
            return match at {
                At::Module(m) if stdref::has_module(self.p, m) => Outcome::Plain,
                At::Item {
                    module,
                    name,
                    member,
                } => {
                    let item = member
                        .as_ref()
                        .map_or_else(|| name.clone(), |m| format!("{name}.{m}"));
                    self.ex
                        .reference(module, &item)
                        .map_or(Outcome::Broken { private: false }, Outcome::Std)
                }
                At::Module(_) => Outcome::Broken { private: false },
            };
        }
        if root != self.p.root {
            let known = match at {
                At::Module(m) => self.modules.contains(m),
                At::Item {
                    module,
                    name,
                    member: None,
                } => self.dep_items.contains(&format!("{module}.{name}")),
                At::Item {
                    module,
                    name,
                    member: Some(m),
                } => self.dep_items.contains(&format!("{module}.{name}.{m}")),
            };
            return if known {
                Outcome::Plain
            } else {
                Outcome::Broken { private: false }
            };
        }
        self.package(at)
    }

    /// A target in this package: documented on a page, or not.
    fn package(&self, at: &At) -> Outcome {
        let path_of = |m: &str| {
            if m == self.p.root {
                String::new()
            } else {
                m[self.p.root.len() + 1..].to_owned()
            }
        };
        match at {
            At::Module(m) => {
                if self.ex.published(m) && self.decls.contains_key(m) {
                    Outcome::Page {
                        stem: page_stem(&path_of(m)),
                        anchor: None,
                        kind: None,
                    }
                } else {
                    Outcome::Broken {
                        private: self.modules.contains(m),
                    }
                }
            }
            At::Item {
                module,
                name,
                member,
            } => {
                // Inherent methods of primitive types live on synthetic
                // pages. The public anchor set already checks visibility.
                let key = member
                    .as_ref()
                    .map_or_else(|| name.clone(), |m| format!("{name}.{m}"));
                let (page, anchor) = match self.ex.home(module, name) {
                    Some((home, public)) => (home, public),
                    None if self.ex.published(module) => (module, name),
                    None => return Outcome::Broken { private: true },
                };
                let kind = self.kinds.get(&(module.clone(), name.clone())).copied();
                if self.anchors.get(module).is_some_and(|a| a.contains(&key)) {
                    return Outcome::Page {
                        kind,
                        stem: page_stem(&path_of(page)),
                        anchor: Some(
                            member
                                .as_ref()
                                .map_or_else(|| anchor.clone(), |m| format!("{anchor}.{m}")),
                        ),
                    };
                }
                let Some(d) = self.decls.get(module).and_then(|ds| ds.get(name)) else {
                    return Outcome::Broken { private: false };
                };
                let shown = |public: bool| public || self.p.private;
                let mut public = d.public;

                if let Some(m) = member {
                    let Some((_, member_public)) = d.members.iter().find(|(n, _)| n == m) else {
                        return Outcome::Broken { private: false };
                    };
                    public = public && *member_public;
                }
                if !shown(public) {
                    return Outcome::Broken { private: true };
                }
                Outcome::Page {
                    stem: page_stem(&path_of(page)),
                    anchor: Some(anchor.clone()),
                    kind,
                }
            }
        }
    }
}

/// `` [`NAME`] `` at the start of `text`, not followed by a link target or
/// a reference: NAME and the bytes used.
fn shortcut(text: &str) -> Option<(&str, usize)> {
    let tail = text.strip_prefix("[`")?;
    let name = &tail[..tail.find("`]")?];
    let used = 2 + name.len() + 2;
    let ok = !name.is_empty()
        && !name.contains(['`', '[', ']', ' '])
        && !text[used..].starts_with(['(', '[']);
    ok.then_some((name, used))
}

/// The file prefix of an item page by the item's kind group
/// (`cli.doc.item-page`): `struct`, `enum`, `trait`, `type`, `fn`,
/// `builtin` for std's methods on a built-in type, and `constant` for a
/// `pub let`.
pub(crate) fn item_prefix(kind: &str) -> &str {
    if kind == "let" { "constant" } else { kind }
}

/// The directory of a module's item pages: the module's path with each
/// `.` a `/`, `pkg` for the root module (`cli.doc.item-page`). `stem` is
/// the module's page stem.
pub(crate) fn item_dir(stem: &str) -> &str {
    if stem == "index/index" { "index" } else { stem }
}

/// The stem of the HTML page of item `name` of kind `kind` on the module
/// page `stem`: `fs/struct.Entry`.
pub(crate) fn item_stem(stem: &str, kind: &str, name: &str) -> String {
    format!("{}/{}.{name}", item_dir(stem), item_prefix(kind))
}

/// The relative link from the text of `at` to a page and anchor
/// (`cli.doc.relative`). In HTML an anchor of an item of kind `kind` is on
/// the item's own page, where the item itself needs no fragment.
pub(crate) fn href(stem: &str, anchor: Option<&str>, kind: Option<&str>, at: &Site<'_>) -> String {
    let (stem, anchor) = match (anchor, kind) {
        (Some(a), Some(kind)) if at.ext == "html" => {
            let name = a.split_once('.').map_or(a, |(head, _)| head);
            let page = item_stem(stem, kind, name);
            // On the item's own page, its name is the title's anchor.
            let anchor = (a.contains('.') || at.here == Some(page.as_str())).then_some(a);
            (page, anchor)
        }
        _ => (stem.to_owned(), anchor),
    };
    let stem = stem.as_str();
    let frag = anchor.map_or_else(String::new, |a| format!("#{a}"));
    if at.here == Some(stem) && anchor.is_some() {
        return frag;
    }
    let from: Vec<&str> = at.dir.split('/').filter(|s| !s.is_empty()).collect();
    let to: Vec<&str> = stem.split('/').collect();
    let common = from
        .iter()
        .zip(&to[..to.len() - 1])
        .take_while(|(a, b)| a == b)
        .count();
    let mut path = "../".repeat(from.len() - common);
    path.push_str(&to[common..].join("/"));
    format!("{path}.{}{frag}", at.ext)
}
