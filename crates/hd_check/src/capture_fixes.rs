//! Cached declaration and import choices for the capture diagnostic.
//!
//! Like `rustc_resolve`'s `Module::ensure_traits`, gather module names once,
//! on demand. Here the query also indexes the source declarations whose
//! parameter types a suggestion can edit. No work on a clean program.

use hd_base::{HashMap, HashSet, NodeIdx, Symbol};
use hd_resolve::{BindingKind, ModuleScope, Names, Src};
use hd_syntax::SyntaxKind;

#[derive(Clone)]
pub(crate) struct CallableName {
    pub word: Symbol,
    pub raw: bool,
    pub import: Option<String>,
    pub sugar: bool,
}

struct Callee {
    params: Box<[NodeIdx]>,
    chosen: [CallableName; 2],
}

pub(crate) struct CaptureFixes {
    functions: HashMap<Symbol, Callee>,
    words: HashSet<String>,
}

impl CaptureFixes {
    /// Cost: O(source bytes + bindings + parameters + generics), once per module.
    pub(crate) fn new(src: Src<'_>, scope: &ModuleScope, names: Names<'_>) -> Self {
        let mut functions = HashMap::default();
        let traits = [names.known.fn_trait, names.known.fn_mut_trait];
        let mut aliases = [Vec::new(), Vec::new()];
        for (&name, binding) in scope.name.iter().zip(&scope.binding) {
            crate::work::scan_work(1);
            if binding.kind == BindingKind::Item {
                for (i, tr) in traits.iter().enumerate() {
                    if binding.value == tr.raw() {
                        aliases[i].push(name);
                    }
                }
            }
        }
        let mut next = [0, 0];
        let index = &src.parse.items;
        crate::work::scan_work(index.at.len());
        let declarations = index
            .at
            .iter()
            .zip(&index.kind)
            .zip(&index.name)
            .filter(|((node, kind), _)| {
                **kind == hd_syntax::ItemKind::Function && !src.parse.is_broken(**node)
            })
            .filter_map(|((&node, _), &name)| {
                src.parse
                    .symbols
                    .resolve(name)
                    .map(|name| (src.parse.tree.node(node), names.syms.intern(name)))
            });
        for (decl, name) in declarations {
            crate::work::scan_work(1);
            let mut params = Vec::new();
            let mut generics = HashSet::default();
            for part in decl.children() {
                crate::work::scan_work(1);
                if part.kind() == SyntaxKind::ParameterList {
                    for param in part.children() {
                        crate::work::scan_work(1);
                        if param.kind() == SyntaxKind::Parameter {
                            params.push(param.index());
                        }
                    }
                } else if part.kind() == SyntaxKind::GenericParameterList {
                    for parameter in part.children() {
                        crate::work::scan_work(1);
                        if let Some(name) = parameter.name(&src.parse.tokens) {
                            generics.insert(src.symbol(name, names.syms));
                        }
                    }
                }
            }
            functions.insert(
                name,
                Callee {
                    params: params.into_boxed_slice(),
                    chosen: [
                        Self::choose(scope, names, &generics, &aliases[0], &mut next[0], false),
                        Self::choose(scope, names, &generics, &aliases[1], &mut next[1], true),
                    ],
                },
            );
        }
        let words = src
            .parse
            .tokens
            .kind
            .iter()
            .enumerate()
            .filter_map(|(i, &kind)| {
                crate::work::scan_work(1);
                matches!(
                    kind,
                    hd_syntax::TokenKind::Ident | hd_syntax::TokenKind::RawIdent
                )
                .then(|| {
                    src.text(hd_base::TokenIdx::from_raw(hd_tir::ir::u32_of(i)))
                        .to_owned()
                })
            })
            .collect();
        Self { functions, words }
    }

    /// Names are private to this source site and binding. Failed candidates
    /// name source words with this exact prefix; other sites never retry them.
    pub(crate) fn copy_name(&self, site: NodeIdx, local: hd_base::LocalId) -> String {
        let mut name = format!("captured{}_{}", site.raw(), local.raw());
        while self.words.contains(&name) {
            crate::work::scan_work(name.len());
            name.push('_');
        }
        name
    }

    /// One indexed query plus the returned name's bytes. Choices were made
    /// in declaration order, so parallel body checks cannot affect aliases.
    pub(crate) fn parameter(
        &self,
        name: Symbol,
        index: usize,
        writes: bool,
    ) -> Option<(NodeIdx, CallableName)> {
        let callee = self.functions.get(&name)?;
        Some((
            *callee.params.get(index)?,
            callee.chosen[usize::from(writes)].clone(),
        ))
    }

    /// The two choices per declaration visit only aliases hidden by that
    /// declaration's generics. Fresh cursors never retry a module collision:
    /// total O(bindings + generic parameters + declarations + emitted bytes).
    fn choose(
        scope: &ModuleScope,
        names: Names<'_>,
        generics: &HashSet<Symbol>,
        aliases: &[Symbol],
        next: &mut usize,
        writes: bool,
    ) -> CallableName {
        let (tr, word) = if writes {
            (names.known.fn_mut_trait, "FnMut")
        } else {
            (names.known.fn_trait, "Fn")
        };
        let canonical = names.syms.intern(word);
        let binding = scope.lookup(canonical);
        let bound = binding.is_some_and(|b| b.kind == BindingKind::Item && b.value == tr.raw());
        if !generics.contains(&canonical) && (binding.is_none() || bound) {
            return CallableName {
                word: canonical,
                raw: false,
                import: (!bound).then(|| format!("use std.ops.{word}")),
                sugar: true,
            };
        }
        for alias in aliases {
            crate::work::scan_work(1);
            if !generics.contains(alias) {
                let word = names.text(*alias);
                return CallableName {
                    word: *alias,
                    raw: hd_syntax::keyword(word).is_some() || word == "_",
                    import: None,
                    sugar: false,
                };
            }
        }
        // Cost: each candidate is consumed once across this module;
        // a failed probe names a module binding or this callee's generic.
        loop {
            crate::work::scan_work(1);
            let suffix = *next;
            *next += 1;
            let alias = format!("Capture{word}{suffix}");
            let symbol = names.syms.intern(&alias);
            if scope.lookup(symbol).is_none() && !generics.contains(&symbol) {
                break CallableName {
                    import: Some(format!("use std.ops.{word} as {alias}")),
                    word: symbol,
                    raw: false,
                    sugar: false,
                };
            }
        }
    }
}
