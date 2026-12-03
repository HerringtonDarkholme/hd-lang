//! The re-export index (`cli.doc.reexport`, `module.pub-use.identity`):
//! each module's `pub use` names, read once per command through
//! `hd_resolve::use_decls`, and the declaration a public name reaches.
//! Item lookup, links and module pages all follow it, so a module's names
//! are its own declarations and its re-exports, never its child modules'
//! items. Precedent: rustdoc inlines a `pub use` of a private item and
//! lists the others under "Re-exports"; hd inlines none, and lists every
//! re-export with a link and no copied signature or doc.

use std::cell::RefCell;
use std::rc::Rc;

use hd_base::{FileId, HashMap, HashSet};
use hd_resolve::{Src, use_decls};

use crate::{Package, items, module_path};

/// One module's declared names, its re-exports in source order (public
/// name, module, name as written), and each public name's index.
type Facts = (HashSet<String>, Vec<Export>, HashMap<String, usize>);
type Export = (String, String, String);

/// The modules of one command by full path (`shop.text`, `std.url`), and
/// the facts read from each so far.
pub(crate) struct Exports<'a> {
    texts: HashMap<String, &'a str>,
    root: &'a str,
    deps: &'a [(String, String)],
    read: RefCell<HashMap<String, Rc<Facts>>>,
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
        let package = p.modules.iter().map(|m| (module_path(p, m.path), m.text));
        let std = p.std.iter().map(|m| (std_path(m.path), m.text));
        Self {
            texts: package.chain(std).collect(),
            root: p.root,
            deps: p.deps,
            read: RefCell::default(),
        }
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
        let declared = items::declared(text, &parse).into_iter().map(|d| d.name);
        let facts = Rc::new((declared.collect(), exports, by_name));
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
        loop {
            let facts = self.facts(&at.0)?;
            if facts.0.contains(&at.1) {
                return Some(at);
            }
            if self.texts.contains_key(&format!("{}.{}", at.0, at.1)) {
                return None;
            }
            let e = &facts.1[*facts.2.get(&at.1)?];
            let next = (e.1.clone(), e.2.clone());
            if !seen.insert(at) {
                return None;
            }
            at = next;
        }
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
