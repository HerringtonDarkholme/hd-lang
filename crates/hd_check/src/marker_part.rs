//! The field that keeps a struct or an enum from a thread marker
//! (`module.marker.unsatisfied.part`): an `unsatisfied-trait-bound` on
//! `Send` or `Sync` names the first field whose type lacks it, as rustc's
//! "within `Visits`, the trait `Sync` is not implemented for ..." note does.
//! Cost: one solver goal per field of the one type, on the error path only.

use hd_base::DefId;
use hd_resolve::{ItemData, Lookup, Names};
use hd_types::{ParamRef, Ty, Types};

/// The fields of `ty`, a struct's or each variant's, by name and with its
/// arguments substituted, when `trait_` is `Send` or `Sync`; else none.
pub(crate) fn fields(
    names: &Names<'_>,
    lookup: &Lookup<'_>,
    pool: Types<'_>,
    trait_: DefId,
    ty: Ty,
) -> Vec<(String, Ty)> {
    let known = &names.known;
    if trait_ == DefId::NONE || (trait_ != known.send && trait_ != known.sync) {
        return Vec::new();
    }
    // A std type's fields are private: its own rule names the marker.
    let Some((def, args)) = pool.adt(ty).filter(|&(def, _)| {
        let module = names.module_of(def);
        module != "std" && !module.starts_with("std.")
    }) else {
        return Vec::new();
    };
    let args = pool.list_items(args).to_vec();
    let one = |f: &hd_resolve::Field| {
        let t = pool.subst(f.ty, &|p: ParamRef| {
            (p.owner == def).then(|| args.get(usize::from(p.index)).copied())?
        });
        (names.text(f.name).to_owned(), t)
    };
    match lookup.item(def).map(|it| &it.data) {
        Some(ItemData::Struct(fs, _)) => fs.iter().map(one).collect(),
        Some(ItemData::Enum { variants, .. }) => variants
            .iter()
            .flat_map(|v| v.fields.iter().map(one))
            .collect(),
        _ => Vec::new(),
    }
}

/// What threads share holds no counted buffer (`module.marker.sync.leaf`).
const SYNC_HINT: &str = "; what threads share holds no counted buffer, so hold a list as `UniqList` and a map as `UniqMap`";

/// The note on the field `name` of type `field` that lacks `trait_`.
pub(crate) fn note(
    names: &Names<'_>,
    pool: Types<'_>,
    trait_: DefId,
    (name, field): (&str, Ty),
    shown: &str,
) -> String {
    let marker = names.display_name(trait_);
    format!(
        ": its field `{name}` is {shown}, which is not {marker}{}",
        leaf(names, pool, trait_, field)
    )
}

/// The hint for a `List` or `Map` that lacks `Sync` itself.
pub(crate) fn leaf(names: &Names<'_>, pool: Types<'_>, trait_: DefId, ty: Ty) -> &'static str {
    let known = &names.known;
    match pool.adt(ty) {
        Some((def, _)) if trait_ == known.sync && (def == known.list || def == known.map) => {
            SYNC_HINT
        }
        _ => "",
    }
}
