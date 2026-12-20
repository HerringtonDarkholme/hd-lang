//! Implementation heads per type (`cli.doc.impls.blocks`), from the package's
//! unit interfaces: every trait implementation of the package, in
//! whichever module, with derived ones marked. The blobs decode into
//! fresh run tables, so this needs nothing of the run but the bytes.

use hd_base::{HashMap, HashSet};
use std::sync::Arc;

use hd_base::DefId;
use hd_intern::{PathTable, ShardedInterner};
use hd_resolve::{ImplKind, ItemData, KnownItems, Names, decode_items, show_ty_full};
use hd_types::AdtId;
use hd_types::{InternPool, TyData};

/// The trait implementation heads of each type, by (module path, type
/// name).
pub(crate) type ImplLines = HashMap<(String, String), Vec<ImplHead>>;

/// One trait implementation of a type: `impl Write for Md5`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct ImplHead {
    pub module: String,
    /// The module that declares the trait, and the trait's name there.
    pub trait_module: String,
    pub trait_name: String,
    /// The trait as a documentation link resolves it: `pkg.shapes.Shape`,
    /// `std.io.Write`.
    pub trait_path: String,
    /// The trait's arguments as written, `[string]`, or empty.
    pub args: String,
    /// The implementing type as written, `Md5`.
    pub self_ty: String,
    /// Whether `@derive` wrote it.
    pub derived: bool,
}

impl ImplHead {
    /// `impl Write for Md5`.
    pub fn head(&self) -> String {
        format!("impl {}{} for {}", self.trait_name, self.args, self.self_ty)
    }

    /// The head as a Markdown list line, derived ones marked.
    pub fn line(&self) -> String {
        if self.derived {
            format!("`{}` (derived)", self.head())
        } else {
            format!("`{}`", self.head())
        }
    }
}

/// The implementation lines of the units of the package whose module
/// root is `root`.
pub(crate) fn impl_lines(root: &str, ifaces: &[(String, Arc<[u8]>)]) -> ImplLines {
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
    let below = format!("{root}.");
    // cost: one hash insertion per head, then append each derived line once.
    let mut out = ImplLines::default();
    let mut derived = ImplLines::default();
    let mut seen = HashSet::default();
    for (unit, blob) in ifaces {
        if unit != root && !unit.starts_with(&below) {
            continue;
        }
        let Some((items, _)) = decode_items(&names, blob) else {
            continue;
        };
        for it in items {
            let ItemData::Impl {
                trait_,
                trait_args,
                self_ty,
                kind,
                ..
            } = it.data
            else {
                continue;
            };
            if trait_ == DefId::NONE
                || matches!(
                    kind,
                    ImplKind::Template | ImplKind::TupleTemplate | ImplKind::UnionTemplate
                )
            {
                continue;
            }
            let TyData::Adt(AdtId::Declared(def), _) = pool.get(self_ty) else {
                continue;
            };
            let args: Vec<String> = pool
                .list_items(trait_args)
                .iter()
                .map(|a| show_ty_full(&names, *a))
                .collect();
            let args = if args.is_empty() {
                String::new()
            } else {
                format!("[{}]", args.join(", "))
            };
            let trait_module = names.module_of(trait_);
            let local = if trait_module == root {
                Some("")
            } else {
                trait_module.strip_prefix(&below)
            };
            let trait_name = names.display_name(trait_).to_owned();
            let trait_path = match local {
                Some("") => format!("pkg.{trait_name}"),
                Some(rest) => format!("pkg.{rest}.{trait_name}"),
                None => format!("{trait_module}.{trait_name}"),
            };
            let head = ImplHead {
                module: names.module_of(it.def),
                trait_module,
                trait_path,
                trait_name,
                args,
                self_ty: show_ty_full(&names, self_ty),
                derived: matches!(kind, ImplKind::Derived | ImplKind::Derivation),
            };
            let bucket = if head.derived { &mut derived } else { &mut out };
            if seen.insert((def, head.clone())) {
                bucket
                    .entry((names.module_of(def), names.display_name(def).to_owned()))
                    .or_default()
                    .push(head);
            }
        }
    }
    for (key, lines) in derived {
        out.entry(key).or_default().extend(lines);
    }
    out
}

type Symbol = (String, String);
#[derive(Default)]
pub(super) struct Index {
    /// The trait, the target and their written arguments identify a specialization.
    source: HashMap<(String, String, String), super::items::Written>,
    pub implementors: HashMap<Symbol, Vec<(Symbol, ImplHead)>>,
}

fn compact(s: &str) -> String {
    s.split_whitespace().collect()
}

impl Index {
    pub fn add(&mut self, tr: &str, ty: &str, w: super::items::Written) {
        let tr = tr.rsplit_once('.').map_or(tr, |(_, name)| name);
        self.source
            .insert((w.module.clone(), compact(tr), compact(ty)), w);
    }

    pub fn written(&self, h: &ImplHead) -> Option<&super::items::Written> {
        self.source.get(&(
            h.module.clone(),
            compact(&format!("{}{}", h.trait_name, h.args)),
            compact(&h.self_ty),
        ))
    }

    /// cost: sort the distinct implementing types once for deterministic
    /// output, then one index insertion per implementation.
    pub fn reverse(&mut self, lines: &ImplLines, ex: &super::Exports<'_>) {
        use hd_base::SliceSort as _;
        let mut entries: Vec<_> = lines.iter().collect();
        entries.sort_stable_by_key(|(key, _)| *key);
        for (key, heads) in entries {
            if !ex.published(&key.0) && ex.home(&key.0, &key.1).is_none() {
                continue;
            }
            for h in heads {
                self.implementors
                    .entry((h.trait_module.clone(), h.trait_name.clone()))
                    .or_default()
                    .push((key.clone(), h.clone()));
            }
        }
    }
}
