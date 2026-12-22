//! The re-export index (`cli.doc.reexport.link`, `module.pub-use.identity`):
//! each module's `pub use` names, read once per command through
//! `hd_resolve::use_decls`, and the declaration a public name reaches.
//! Item lookup, links and module pages all follow it, so a module's names
//! are its own declarations and its re-exports, never its child modules'
//! items. Precedent: rustdoc inlines a `pub use` of a private item and
//! links to the others. hd chooses one public home per hidden declaration
//! so additional aliases can link to it too.

use std::cell::RefCell;
use std::rc::Rc;

use hd_base::{FileId, HashMap, HashSet, SliceSort as _};
use hd_resolve::{Src, use_decls};

use crate::{Package, items, module_path, stdref};

#[derive(Default)]
struct Descriptions {
    module: String,
    /// The module's lifecycle marks.
    module_marks: Vec<items::Lifecycle>,
    summaries: HashMap<String, (&'static str, String)>,
    /// The lifecycle marks of the marked items, by name.
    marks: HashMap<String, Vec<items::Lifecycle>>,
    references: stdref::References,
}

/// One module's declared names, its re-exports in source order (public
/// name, module, name as written), and each public name's index.
type Facts = (HashSet<String>, Vec<Export>, HashMap<String, usize>);
type Target = (String, String);
type Export = (String, String, String);

/// The modules of one command by full path (`shop.text`, `std.url`), and
/// the facts read from each so far.
pub(crate) struct Exports<'a> {
    pages: HashSet<String>,
    browse: bool,
    public_names: RefCell<HashMap<Target, String>>,
    private: bool,
    interfaces: RefCell<HashMap<String, Rc<crate::directory::Interface>>>,
    homes: HashMap<Target, Target>,
    inline: RefCell<HashMap<String, HashMap<String, items::Item>>>,
    texts: HashMap<String, &'a str>,
    descriptions: RefCell<HashMap<String, Descriptions>>,
    expand: Option<&'a dyn Fn(&str) -> String>,
    std_expand: Option<&'a dyn Fn(&str) -> String>,
    root: &'a str,
    deps: &'a [(String, String)],
    keys: HashMap<&'a str, &'a str>,
    resolved: RefCell<HashMap<Target, Option<Target>>>,
    read: RefCell<HashMap<String, Rc<Facts>>>,
    /// The std modules with an `impl` block of each built-in type, as
    /// `impl string` in `std.text`, by the type's name ([`Self::builtin_home`]).
    builtins: RefCell<HashMap<String, Vec<String>>>,
}

/// The full path of a module of `Package::std`; `mod` is std's root.
pub(crate) fn std_path(path: &str) -> String {
    if path == "mod" {
        "std".to_owned()
    } else {
        format!("std.{path}")
    }
}

impl<'a> Exports<'a> {
    pub(crate) fn new(p: &'a Package<'a>) -> Self {
        Self::index(p, false)
    }

    pub(crate) fn index(p: &'a Package<'a>, browse: bool) -> Self {
        let package = p.modules.iter().map(|m| (module_path(p, m.path), m.text));
        let std = p.std.iter().map(|m| (std_path(m.path), m.text));
        let mut index = Self {
            pages: HashSet::default(),
            browse,
            public_names: RefCell::default(),
            private: p.private,
            interfaces: RefCell::default(),
            homes: HashMap::default(),
            inline: RefCell::default(),
            texts: package.chain(std).collect(),
            root: p.root,
            expand: p.documentation,
            std_expand: p.std_documentation,
            descriptions: RefCell::default(),
            deps: p.deps,
            keys: p
                .deps
                .iter()
                .map(|(k, r)| (r.as_str(), k.as_str()))
                .collect(),
            read: RefCell::default(),
            resolved: RefCell::default(),
            builtins: RefCell::default(),
        };
        index.publish(p);
        index
    }

    pub(crate) fn interface(&self, module: &str) -> Option<Rc<crate::directory::Interface>> {
        self.facts(module)?;
        self.interfaces.borrow().get(module).cloned()
    }
    #[cfg(test)]
    pub(crate) fn reads(&self) -> (usize, usize) {
        let cache = self.interfaces.borrow();
        (cache.len(), cache.values().map(|v| v.entries.len()).sum())
    }
    pub(crate) fn source(&self, module: &str) -> Option<&'a str> {
        self.texts.get(module).copied()
    }
    pub(crate) fn children(&self, module: &str) -> Vec<String> {
        let Some(facts) = self.facts(module) else {
            return Vec::new();
        };
        facts
            .1
            .iter()
            .filter(|(_, parent, _)| parent == module)
            .map(|(_, parent, name)| format!("{parent}.{name}"))
            .filter(|child| self.texts.contains_key(child))
            .collect()
    }
    pub(crate) fn argument(&self, module: &str) -> String {
        let (root, tail) = module.split_once('.').unwrap_or((module, ""));
        if root == "std" {
            return module.to_owned();
        }
        if root == self.root && !self.keys.contains_key(root) {
            return crate::shown_name(tail).to_owned();
        }
        if let Some(key) = self.keys.get(root) {
            return format!("dep.{key}{}", &module[root.len()..]);
        }
        module.to_owned()
    }

    pub(crate) fn source_name(&self, module: &str, name: &str) -> Option<String> {
        if name.starts_with("std.") || name.starts_with("dep.") {
            return Some(name.to_owned());
        }
        if let Some(tail) = name.strip_prefix("pkg.") {
            return Some(format!("{}.{tail}", self.argument(self.root)));
        }
        let head = name.split('.').next()?;
        let key = self.resolve(module, head)?;
        if let Some(path) = self.public_names.borrow().get(&key) {
            return Some(format!("{path}{}", &name[head.len()..]));
        }
        Some(format!("{}.{name}", self.argument(module)))
    }

    /// Prefer the path used to enter a re-exported type for its own links.
    pub(crate) fn remember(&self, source: &str, local: &str, public: &str) {
        self.public_names
            .borrow_mut()
            .insert((source.to_owned(), local.to_owned()), public.to_owned());
    }

    /// Only the checker decides which modules external importers can name.
    fn publish(&mut self, p: &Package<'_>) {
        if p.private {
            self.pages
                .extend(p.modules.iter().map(|m| module_path(p, m.path)));
            return;
        }
        self.pages.extend(
            p.doc_pages
                .iter()
                .filter(|m| {
                    *m != "std"
                        && m.split('.').next() == Some(p.root)
                        && self.texts.contains_key(*m)
                })
                .cloned(),
        );
        if !self.browse {
            self.choose_homes(p.root);
        }
    }

    /// Order already published pages for cli.doc.reexport.inline. Start at
    /// the root even for std, whose root provides order but has no page.
    /// Cost: one visit per public export plus the path bytes.
    fn choose_homes(&mut self, root: &str) {
        let prefix = format!("{root}.");
        let mut pending = std::collections::VecDeque::from([root.to_owned()]);
        let mut seen = HashSet::default();
        while let Some(module) = pending.pop_front() {
            if !seen.insert(module.clone()) {
                continue;
            }
            if let Some(facts) = self.facts(&module) {
                for (_, from, name) in &facts.1 {
                    if from == &module {
                        let child = format!("{from}.{name}");
                        if self.published(&child) {
                            pending.push_back(child);
                        }
                    }
                }
            }
            if !self.published(&module) {
                continue;
            }
            for (public, source, name, found) in self.items(&module) {
                if found && source.starts_with(&prefix) && !self.published(&source) {
                    self.homes
                        .entry((source, name))
                        .or_insert_with(|| (module.clone(), public));
                }
            }
        }
    }

    pub(crate) fn published(&self, module: &str) -> bool {
        self.pages.contains(module)
    }

    pub(crate) fn home(&self, module: &str, name: &str) -> Option<&Target> {
        self.homes.get(&(module.to_owned(), name.to_owned()))
    }

    /// Parse each hidden source once, copying only the items a page
    /// publishes. Signatures and documentation retain their source scope.
    pub(crate) fn inline_item(
        &self,
        module: &str,
        name: &str,
        linked: bool,
    ) -> Option<items::Item> {
        let text = *self.texts.get(module)?;
        let mut cache = self.inline.borrow_mut();
        let items = cache.entry(module.to_owned()).or_insert_with(|| {
            let parse = hd_syntax::parse(text.as_bytes());
            let collect = if linked {
                items::linked_items
            } else {
                items::items
            };
            collect(text, &parse, false, self.root == "std")
                .into_iter()
                .map(|it| (it.section.anchor.clone(), it))
                .collect()
        });
        items.get(name).cloned()
    }

    /// Cost: one parse and linear indexing per target module per command.
    /// Index each target module once, even for a facade with many aliases
    /// or a common std type used in every signature.
    fn describe<T>(&self, module: &str, get: impl FnOnce(&Descriptions) -> Option<T>) -> Option<T> {
        let mut cache = self.descriptions.borrow_mut();
        if let Some(d) = cache.get(module) {
            return get(d);
        }
        let text = *self.texts.get(module)?;
        let std = module.split('.').next() == Some("std");
        let parse = hd_syntax::parse(text.as_bytes());
        let items = items::items(text, &parse, false, std);
        let expand = if std { self.std_expand } else { self.expand };
        let summary = |doc: String| match expand {
            Some(expand) => crate::summary(&expand(&doc)),
            None => crate::summary(&doc),
        };
        let mut d = Descriptions {
            module: summary(hd_syntax::module_doc_text(text, &parse.tokens)),
            module_marks: items::lifecycle_marks(text, &parse, parse.tree.root()),
            ..Default::default()
        };
        if std {
            d.references = stdref::References::new(&items);
        }
        for it in items {
            let s = it.section;
            if !s.marks.is_empty() {
                d.marks.insert(s.anchor.clone(), s.marks);
            }
            d.summaries.insert(
                s.anchor,
                (crate::kind_of(&s.signature.text).1, summary(s.doc)),
            );
        }
        let result = get(&d);
        cache.insert(module.to_owned(), d);
        result
    }

    /// The std module that documents `member` of built-in type `ty`: the
    /// one whose `impl ty` block declares it, as `std.text` declares
    /// `string.split`. A built-in type is declared by the compiler, so its
    /// methods have no declaring module of their own to name them
    /// through. Cost: one scan of std's texts per type the command names,
    /// then a probe of the modules that have such a block.
    pub(crate) fn builtin_home(&self, ty: &str, member: &str) -> Option<String> {
        let mut cache = self.builtins.borrow_mut();
        let homes = cache.entry(ty.to_owned()).or_insert_with(|| {
            let head = format!("\nimpl {ty}");
            let mut homes: Vec<String> = (self.texts.iter())
                .filter(|(m, text)| {
                    m.split('.').next() == Some("std")
                        && text
                            .match_indices(&head)
                            .any(|(at, _)| text[at + head.len()..].starts_with([':', ' ', '\n']))
                })
                .map(|(m, _)| (*m).clone())
                .collect();
            homes.sort_stable();
            homes
        });
        let wanted = format!("{ty}.{member}");
        let homes = homes.clone();
        drop(cache);
        homes.into_iter().find(|m| self.documents(m, &wanted))
    }

    #[cfg(test)]
    pub(crate) fn builtin_scans(&self) -> usize {
        self.builtins.borrow().len()
    }

    /// Whether std module `module` documents `item` (`name` or
    /// `Type.member`) itself.
    pub(crate) fn documents(&self, module: &str, item: &str) -> bool {
        self.describe(module, |d| Some(d.references.names.contains_key(item))) == Some(true)
    }

    pub(crate) fn summary(&self, module: &str, name: &str) -> Option<(&'static str, String)> {
        self.describe(module, |d| d.summaries.get(name).cloned())
    }

    /// The lifecycle marks of item `name` of `module`.
    pub(crate) fn marks(&self, module: &str, name: &str) -> Vec<items::Lifecycle> {
        self.describe(module, |d| d.marks.get(name).cloned())
            .unwrap_or_default()
    }

    /// The published std page and anchor of `name`, as named through
    /// `module`: its declaring module's page when that module has one,
    /// else the page that inlines it (`cli.doc.reexport.inline`).
    pub(crate) fn reference(&self, module: &str, name: &str) -> Option<String> {
        let (home, local) = self
            .resolve_item(module, name)
            .unwrap_or_else(|| (module.to_owned(), name.to_owned()));
        let anchor = self.describe(&home, |d| d.references.names.get(&local).cloned())?;
        // The item's kind names its page; a member's is its owner's.
        let head = anchor.split_once('.').map_or(anchor.as_str(), |(h, _)| h);
        let kind = self
            .summary(&home, head)
            .map(|(badge, _)| badge)
            .filter(|badge| *badge != "item");
        if self.std_page(&home) {
            return Some(stdref::url(&home, Some(&anchor), kind));
        }
        let page = if self.std_page(module) {
            module.to_owned()
        } else {
            self.std_page_of(&home)?
        };
        // The inlining page anchors the item by the name it publishes.
        let public = match (name.split_once('.'), anchor.split_once('.')) {
            (Some((head, _)), Some((_, rest))) if page == module => format!("{head}.{rest}"),
            (None, None) if page == module => name.to_owned(),
            _ => anchor,
        };
        Some(stdref::url(&page, Some(&public), kind))
    }

    /// The page that shows std module `module`: its own, or else its
    /// nearest ancestor's.
    pub(crate) fn std_page_of(&self, module: &str) -> Option<String> {
        let mut at = module;
        while !self.std_page(at) {
            at = at.rsplit_once('.')?.0;
        }
        Some(at.to_owned())
    }

    /// Whether std module `module` has its own page: its parent re-exports
    /// it as a module (`pub use std.{fs}`, `pub use std.encoding.{json}`).
    fn std_page(&self, module: &str) -> bool {
        let Some((parent, child)) = module.rsplit_once('.') else {
            return false;
        };
        self.texts.contains_key(module)
            && self.facts(parent).is_some_and(|f| {
                f.1.iter()
                    .any(|(public, from, name)| public == child && from == parent && name == child)
            })
    }

    /// The facts of `module`, parsed at its first use; `None` without its
    /// source, as for a dependency's module.
    fn facts(&self, module: &str) -> Option<Rc<Facts>> {
        if let Some(f) = self.read.borrow().get(module) {
            return Some(Rc::clone(f));
        }
        let text = *self.texts.get(module)?;
        let parse = hd_syntax::parse(text.as_bytes());
        let src = Src {
            parse: &parse,
            text,
            file: FileId::from_raw(0),
        };
        let std = module.split('.').next() == Some("std");
        let pkg = if std { "std" } else { self.root }.to_owned();
        let roots = hd_project::UseRoots {
            base: module.to_owned(),
            floor: pkg.clone(),
            pkg,
            deps: self.deps.to_vec(),
            ..Default::default()
        };
        let mut exports = Vec::new();
        for u in use_decls(&src, &roots) {
            let mut path = u.path;
            let names = match u.group {
                _ if !u.public || u.root_error.is_some() => continue,
                Some(group) => group.into_iter().map(|n| (n.name, n.alias)).collect(),
                None => vec![(path.pop().unwrap_or_default(), u.alias)],
            };
            let from = path.join(".");
            for (name, alias) in names {
                exports.push((alias.unwrap_or_else(|| name.clone()), from.clone(), name));
            }
        }
        let by_name = exports
            .iter()
            .enumerate()
            .map(|(i, e)| (e.0.clone(), i))
            .collect();
        let declared = if self.browse {
            let entries = items::items(text, &parse, self.private && !std, std);
            let index: HashMap<_, _> = entries
                .iter()
                .enumerate()
                .map(|(i, it)| (it.section.anchor.clone(), i))
                .collect();
            let names = index.keys().cloned().collect();
            self.interfaces.borrow_mut().insert(
                module.to_owned(),
                Rc::new(crate::directory::Interface { entries, index }),
            );
            names
        } else {
            items::declared(text, &parse)
                .into_iter()
                .map(|d| d.name)
                .collect()
        };
        let facts = Rc::new((declared, exports, by_name));
        self.read
            .borrow_mut()
            .insert(module.to_owned(), Rc::clone(&facts));
        Some(facts)
    }

    /// The (module, name) of the item `name` of `module` reaches: one
    /// `module` declares, or else what its `pub use` names, followed
    /// module by module. A worklist with a visited set, so a chain ends at
    /// its declaration and a loop (`module.pub-use.chain.loop`) at `None`,
    /// after at most as many steps as there are re-exports. A module is no
    /// item.
    pub(crate) fn resolve(&self, module: &str, name: &str) -> Option<(String, String)> {
        let mut at = (module.to_owned(), name.to_owned());
        let mut seen = HashSet::default();
        // Cost: compress the path so all signatures and summaries together
        // walk each alias edge at most once, including missing targets.
        let mut resolved = self.resolved.borrow_mut();
        let target = loop {
            if let Some(hit) = resolved.get(&at) {
                break hit.clone();
            }
            let Some(facts) = self.facts(&at.0) else {
                break None;
            };
            if facts.0.contains(&at.1) {
                break Some(at);
            }
            if self.texts.contains_key(&format!("{}.{}", at.0, at.1)) {
                break None;
            }
            let Some(&index) = facts.2.get(&at.1) else {
                break None;
            };
            let e = &facts.1[index];
            if !seen.insert(at) {
                break None;
            }
            at = (e.1.clone(), e.2.clone());
        };
        for alias in seen {
            resolved.insert(alias, target.clone());
        }
        target
    }

    /// `resolve` for `name` or `Type.name`: the declaring module, and the
    /// item's name there.
    pub(crate) fn resolve_item(&self, module: &str, item: &str) -> Option<(String, String)> {
        let (head, tail) = item
            .split_once('.')
            .map_or((item, None), |(h, t)| (h, Some(t)));
        let (m, name) = self.resolve(module, head)?;
        Some((
            m,
            tail.map_or_else(|| name.clone(), |t| format!("{name}.{t}")),
        ))
    }

    /// A module exposed by its parent has its own page, no item anchor.
    pub(crate) fn modules(
        &self,
        module: &str,
    ) -> Vec<(String, String, String, Vec<items::Lifecycle>)> {
        let Some(facts) = self.facts(module) else {
            return Vec::new();
        };
        let mut modules = Vec::new();
        for (public, parent, name) in &facts.1 {
            if parent != module {
                continue;
            }
            let path = format!("{parent}.{name}");
            if let Some((summary, marks)) =
                self.describe(&path, |d| Some((d.module.clone(), d.module_marks.clone())))
            {
                modules.push((public.clone(), path, summary, marks));
            }
        }
        modules
    }

    /// The items `module` re-exports, in source order: each public name
    /// with the declaring (module, name), or, with `false`, as written
    /// when this command lacks the declaring source (a dependency's).
    pub(crate) fn items(&self, module: &str) -> Vec<(String, String, String, bool)> {
        let Some(facts) = self.facts(module) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (public, m, n) in &facts.1 {
            if let Some((m, n)) = self.resolve(m, n) {
                out.push((public.clone(), m, n, true));
            } else if !self.texts.contains_key(m) {
                out.push((public.clone(), m.clone(), n.clone(), false));
            }
        }
        out
    }
}
