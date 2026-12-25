//! One module as the ported resolver gives it to the Rust checks
//! (`DESIGN.md` §4.13, `goal module`): the reader of what
//! `selfhost/src/resolve/module.hd` writes, and the writer that the
//! self-host harness compares it with. It goes when the checks are
//! ported, and read the module in place.

use std::sync::Arc;

use hd_base::{FileId, NodeIdx, Span};
use hd_types::wire::Tables;

use crate::anchor::Anchor;
use crate::facts::WrittenUse;
use crate::iface::{HeadKind, Names, decode_lazy};
use crate::lower::{Kinds, ModOut};
use crate::{Binding, BindingKind, ModuleScope, Origin};
use hd_base::wire::Reader;

/// The module of file `file` in `items`, `docs` and `facts`, without its
/// diagnostics; `None` when they are malformed. `kinds` holds the items
/// its scopes bind, the ones a session reads.
/// cost: linear in the sections.
#[must_use]
pub fn decode_module(
    names: &Names<'_>,
    file: FileId,
    [items, docs, facts]: [&[u8]; 3],
) -> Option<ModOut> {
    let (mut lazy, _) = decode_lazy(names, Arc::from(items))?;
    lazy.attach_docs(docs)?;
    let items = (0..lazy.len())
        .map(|i| lazy.get(i).cloned())
        .collect::<Option<Vec<_>>>()?;
    let mut r = Reader::new(facts);
    let t = Tables::read(&mut r, names.pool, names.paths, names.syms)?;
    let r = &mut r;
    let mut kinds = Kinds::default();
    let scope = read_scope(r, &t, &mut kinds)?;
    let tests = match r.u8() {
        0 => None,
        _ => Some(read_scope(r, &t, &mut kinds)?),
    };
    let anchors = (0..r.count())
        .map(|_| {
            let (def, slot) = (t.def(r.u32())?, r.u32());
            let anchor = Anchor {
                decl: r.u32(),
                member: r.u32(),
                tok: r.u32(),
                count: r.u32(),
            };
            Some((def, slot, anchor))
        })
        .collect::<Option<Vec<_>>>()?;
    let inline_sites = (0..r.count())
        .map(|_| Some((t.def(r.u32())?, read_span(r, file))))
        .collect::<Option<_>>()?;
    let blocks = (0..r.count()).map(|_| NodeIdx::from_raw(r.u32())).collect();
    let uses = read_written(r, &t, file)?;
    let imports = read_written(r, &t, file)?;
    (r.ok() && r.at_end()).then_some(ModOut {
        items,
        scope,
        tests,
        test_diags: hd_diag::DiagBuf::default(),
        kinds,
        anchors,
        inline_sites,
        blocks,
        uses,
        imports,
    })
}

fn read_span(r: &mut Reader<'_>, file: FileId) -> Span {
    Span {
        file,
        lo: r.u32(),
        hi: r.u32(),
    }
}

fn read_written(r: &mut Reader<'_>, t: &Tables, file: FileId) -> Option<Vec<WrittenUse>> {
    (0..r.count())
        .map(|_| {
            Some(WrittenUse {
                owner: t.def_or_none(r.u32())?,
                def: t.def(r.u32())?,
                member: Vec::new(),
                span: read_span(r, file),
            })
        })
        .collect()
}

fn read_scope(r: &mut Reader<'_>, t: &Tables, kinds: &mut Kinds) -> Option<ModuleScope> {
    let mut scope = ModuleScope::default();
    for row in 0..r.count() {
        let name = t.sym(r.u32())?;
        let kind = match r.u8() {
            0 => BindingKind::Item,
            1 => BindingKind::Module,
            2 => BindingKind::Prelude,
            3 => BindingKind::Ambiguous,
            4 => BindingKind::Poison,
            _ => return None,
        };
        let origin = match r.u8() {
            0 => Origin::Own,
            1 => Origin::Use,
            2 => Origin::PubUse,
            3 => Origin::Prelude,
            _ => return None,
        };
        let (value, head) = (r.u32(), r.u8());
        let value = if matches!(kind, BindingKind::Item | BindingKind::Prelude) {
            let def = t.def(value)?;
            if let Some(&head) = HeadKind::ALL.get(usize::from(head)) {
                kinds.insert(def, head);
            }
            def.raw()
        } else {
            value
        };
        scope.name.push(name);
        scope.binding.push(Binding { kind, value });
        scope.origin.push(origin);
        scope.index.insert(name, u32::try_from(row).ok()?);
    }
    scope.modules = (0..r.count()).map(|_| r.str().to_owned()).collect();
    Some(scope)
}
