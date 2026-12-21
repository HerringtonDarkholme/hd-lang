//! Checks over the union of a package's checked module bodies.
use hd_base::scc::{Event, Online};
use hd_base::{DefId, HashMap, HashSet, SliceSort as _, Span};
use hd_diag::{Code, DiagBuf};
use hd_resolve::Item;
use hd_tir::{Body, opaque};
use hd_types::{InternPool, TyData};

/// cost: one SCC walk over always-inline functions and their calls,
/// plus source ordering of the findings.
pub fn check_inline_always(
    items: &HashMap<DefId, (Item, Span)>,
    bodies: &HashMap<DefId, Body>,
    diags: &mut DiagBuf,
) {
    let mut findings: Vec<(DefId, String)> = Vec::new();
    let mut bad: HashSet<DefId> = HashSet::default();
    for (&def, (item, _)) in items {
        let Some(sig) = item.sig() else {
            continue;
        };
        let body = bodies.get(&def);
        let reason = if sig.suspends {
            Some("it suspends")
        } else if sig.row != hd_types::RowId::EMPTY {
            Some("it has a requirement row")
        } else if body.is_some_and(|body| body.tags.contains(&hd_tir::Tag::Defer)) {
            Some("it contains `defer`")
        } else if body.is_some_and(|body| body.tags.contains(&hd_tir::Tag::Closure)) {
            Some("it makes a closure")
        } else if body.is_some_and(|body| body.tags.contains(&hd_tir::Tag::With)) {
            Some("it contains `with`")
        } else {
            None
        };
        if let Some(reason) = reason {
            bad.insert(def);
            findings.push((
                def,
                format!("`@inline(.Always)` cannot copy this function because {reason}"),
            ));
        }
    }

    let mut walk = Online::default();
    for &root in items.keys() {
        walk.visit(root, |event| {
            match event {
                Event::Enter(def, out) => {
                    let Some(body) = bodies.get(&def) else {
                        return true;
                    };
                    for i in 0..body.len() {
                        let callee =
                            hd_tir::inline::known_call(body, i).and_then(|callee| match callee {
                                hd_tir::Callee::Item { def, .. } => Some(def),
                                hd_tir::Callee::TraitMethod {
                                    choice: (hd_tir::ChoiceKind::Impl, def),
                                    ..
                                } => Some(DefId::from_raw(def)),
                                hd_tir::Callee::TraitMethod { .. } => None,
                            });
                        if let Some(callee) = callee.filter(|callee| items.contains_key(callee)) {
                            out.push(callee);
                        }
                    }
                }
                Event::Component(members, true) => {
                    for &def in members {
                        if !bad.contains(&def) {
                            findings.push((
                                def,
                                "`@inline(.Always)` functions cannot form a call cycle".into(),
                            ));
                        }
                    }
                }
                Event::Component(_, false) | Event::Edge(_, _) | Event::Finish(_) => {}
            }
            true
        });
    }
    findings.sort_stable_by_key(|(def, _)| {
        let span = items[def].1;
        (span.file.raw(), span.lo, def.raw())
    });
    for (def, message) in findings {
        diags.error(Code::InlineAlwaysUncopyable, items[&def].1, &message);
    }
}

/// Report each recursive hidden result once, in source order.
pub fn check_opaque_cycles(
    pool: &InternPool,
    facts: &HashMap<(DefId, u32), (opaque::Fact, Span)>,
    diags: &mut DiagBuf,
) {
    let hidden = |owner, site| {
        let (f, _) = facts.get(&(owner, site))?;
        let TyData::Opaque { args, .. } = pool.get(f.opaque) else {
            return None;
        };
        Some((args, f.hidden))
    };
    let mut reported = hd_base::HashSet::default();
    let mut ordered: Vec<_> = facts.iter().collect();
    ordered.sort_stable_by_key(|(_, (_, span))| (span.file.raw(), span.lo));
    for (_, (fact, fallback)) in ordered {
        let result = opaque::reveal(pool, fact.opaque, &hidden);
        if matches!(result, Err(opaque::Error::TooComplex(_))) {
            diags.error(
                Code::ItemTooComplex,
                *fallback,
                "resolving this hidden result exceeds the implementation's complexity limit",
            );
            continue;
        }
        if let Err(opaque::Error::Recursive(cycle)) = result {
            if cycle.iter().any(|key| reported.contains(key)) {
                continue;
            }
            let span = cycle
                .iter()
                .filter_map(|key| facts.get(key).map(|(_, span)| *span))
                .min_by_key(|span| (span.file.raw(), span.lo))
                .unwrap_or(*fallback);
            reported.extend(cycle);
            diags.error(
                Code::RecursiveValueType,
                span,
                "the hidden result type recursively contains itself",
            );
        }
    }
}
