//! Implementation heads per type (`cli.doc.impls.order`), from the package's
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

/// The implementation lines of each type, by (module path, type name).
pub(crate) type ImplLines = HashMap<(String, String), Vec<String>>;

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
            let head = format!(
                "impl {}{args} for {}",
                names.display_name(trait_),
                show_ty_full(&names, self_ty)
            );
            let (bucket, line) = if matches!(kind, ImplKind::Derived | ImplKind::Derivation) {
                (&mut derived, format!("`{head}` (derived)"))
            } else {
                (&mut out, format!("`{head}`"))
            };
            if seen.insert((def, line.clone())) {
                bucket
                    .entry((names.module_of(def), names.display_name(def).to_owned()))
                    .or_default()
                    .push(line);
            }
        }
    }
    for (key, lines) in derived {
        out.entry(key).or_default().extend(lines);
    }
    out
}
