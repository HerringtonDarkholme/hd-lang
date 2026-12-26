//! What a name at a source offset refers to, for an editor's hover and
//! go-to-definition, and where else it is named, for find-references
//! (`hd_lsp`, issue #3265). The run answers it while it
//! still holds its interners ([`Packages::query`]): the queried module's
//! checked bodies name the local, item, method or field each expression
//! reads and the variant each builds or tests, and its scope names what a
//! type or `use` path does. A hover
//! checks nothing again; the queried module reads its whole `check` entry
//! instead of the compact row a warm check takes. A references query
//! reuses the resolutions of each root module under its check key.
//!
//! [`Packages::query`]: crate::Packages::query

use std::sync::OnceLock;

use hd_base::SliceSort as _;
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, NodeIdx};
use hd_check::comparison::SourceFacts;
use hd_iface::facts::WrittenUse;
use hd_iface::lower::ModOut;
use hd_iface::{Names, show_ty_full};
use hd_intern::PathKind;
use hd_syntax::TokenKind;
use hd_tir::ir::{Callee, PlaceRoot, Proj};
use hd_types::Ty;
use hd_types::wire::{TableWriter, Tables};

use crate::{Run, body_index};

/// A position to resolve: byte `offset` of the package-relative `file`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    pub file: String,
    pub offset: u32,
    pub ask: Ask,
}

/// What a [`Query`] asks about its offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// What the name there refers to ([`crate::Output::reference`]).
    Refers,
    /// The names that may be written there ([`crate::Output::completion`]).
    /// The queried module is checked again, with the receiver of a `.`
    /// before the offset probed.
    Complete,
    /// What the name there refers to, and every place the root package
    /// names it ([`crate::Output::name_uses`]). Each root module records
    /// its resolved names once per check key (`Run::records_uses`).
    Uses,
    /// What every identifier of every module whose file starts with the
    /// query's `file` refers to, with each local's borrow source where the
    /// checker establishes one ([`crate::Output::annotations`]): the facts
    /// `hd doc` prebuilds for its examples. The offset is unused.
    Annotate,
}

/// One annotated module ([`Ask::Annotate`]): its file and what its
/// identifiers refer to, in offset order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Annotated {
    /// Inferred host requirements of this test module. A missing or
    /// incomplete test has no row. A pure test has a known empty row.
    pub test_requirements: Option<Vec<String>>,
    pub file: String,
    pub tokens: Vec<TokenFact>,
}

/// What one identifier of an [`Annotated`] module refers to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenFact {
    /// Its byte span in the module's text.
    pub span: (u32, u32),
    pub kind: Kind,
    /// The type of a local, field or value, as diagnostics print types.
    pub ty: Option<String>,
    /// A declared item's module path and its name below the module, a
    /// member under its owner: `Path.first_ref`, `Ord.cmp`.
    pub item: Option<(String, String)>,
    /// A local's declaring span in this module; equal spans name the same
    /// binding, so a shadowing binding is a different one.
    pub binding: Option<(u32, u32)>,
    /// For a local's declaration, the span of the expression it borrows
    /// from, when the checker establishes exactly one source: its
    /// initializer is `&place`, or a call whose result's loan origin is
    /// one argument's alone. Nothing is guessed from names.
    pub borrows: Option<(u32, u32)>,
}

/// A name a completion offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub deprecated: bool,
    pub name: String,
    pub kind: Kind,
    /// A field's type; `None` for the rest.
    pub detail: Option<String>,
    /// Where an item, method or field is declared, which its
    /// documentation reads; `None` for a local, a module, and a name with
    /// no source.
    pub declared: Option<Declared>,
}

/// Where a completion candidate is declared: an output file
/// ([`crate::Output::files`]) and the declaration's anchor
/// ([`hd_iface::anchor::Anchor`]: declaration, member, token and count),
/// or for a field, the anchor of the type that declares it. Read from
/// the interface or the queried module's lowering, so naming it parses
/// nothing; [`declaration_offset`] finds it in the file's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Declared {
    pub file: usize,
    pub anchor: [u32; 4],
    pub field: bool,
}

/// The byte offset in `text`, the text of a [`Declared`]'s file, of the
/// declaration its `anchor` names, or for a `field`, of the field so
/// named within it; what `hd_lsp::documentation::entry_at` takes. `None` when the text
/// holds no such declaration. Cost: one parse of the text.
#[must_use]
pub fn declaration_offset(text: &str, anchor: [u32; 4], field: Option<&str>) -> Option<u32> {
    let parse = hd_syntax::parse(text.as_bytes());
    let src = hd_iface::Src {
        parse: &parse,
        text,
        file: hd_base::FileId::from_raw(0),
    };
    let [decl, member, tok, count] = anchor;
    let span = hd_iface::anchor::resolve(
        &src,
        &hd_iface::anchor::Anchor {
            decl,
            member,
            tok,
            count,
        },
    )?;
    let Some(name) = field else {
        return Some(span.lo);
    };
    // The field's name within its type's declaration: the identifier so
    // written that a `:` follows.
    let tokens = &parse.tokens;
    let first = tokens.start.partition_point(|&s| s < span.lo);
    let whole = src
        .root()
        .children()
        .map(|n| src.span(n))
        .find(|s| s.lo <= span.lo && span.lo < s.hi)?;
    (first..tokens.start.len())
        .take_while(|&t| tokens.start[t] < whole.hi)
        .find(|&t| {
            tokens.kind[t] == TokenKind::Ident
                && text.get(tokens.start[t] as usize..tokens.end[t] as usize) == Some(name)
                && tokens.kind.get(t + 1) == Some(&TokenKind::Colon)
        })
        .map(|t| tokens.start[t])
}

/// Where the queried offset is, for a completion.
enum Context {
    /// After `.`: the members of the receiver, a module's items for a
    /// module name, else what the checker probed.
    Member { receiver: NodeIdx },
    /// In a `use` path: the modules after the written prefix.
    UsePath { prefix: String },
    /// Anywhere else: the names in scope.
    Scope,
}

/// What a name refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A parameter or a local binding.
    Local,
    /// A declared item: a function, type, trait, constant or variant.
    Item,
    /// A method of a type or trait.
    Method,
    /// A struct field.
    Field,
    /// A module.
    Module,
}

/// The name at a queried offset and what it refers to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    /// The name as written.
    pub name: String,
    /// Its byte span in the queried file.
    pub span: (u32, u32),
    pub kind: Kind,
    /// The type of a local, field or value, as diagnostics print types.
    pub ty: Option<String>,
    /// A declared item's module path and its name below the module:
    /// `Option.Some` for a variant.
    pub item: Option<(String, String)>,
    /// Where it is declared: an output file index and the declaration's
    /// byte span; `None` for a built-in with no source.
    pub declaration: Option<(usize, u32, u32)>,
}

/// A written name and its resolved declaration in this run.
#[derive(PartialEq, Eq)]
pub(crate) struct ResolvedUse {
    lo: u32,
    hi: u32,
    def: DefId,
    kind: Kind,
}

/// The type of a [`Hit`]: in the run's pool, or as the check of a body
/// with an error gave its text.
#[derive(Clone)]
enum Typed {
    Ty(Ty),
    Text(String),
}

/// What the check of a module with an error told of the names it writes:
/// a body with an error has no TIR to read them from.
#[derive(Default)]
pub(crate) struct Told {
    uses: Vec<ResolvedUse>,
    locals: Vec<ToldLocal>,
}

/// The name of a local at `at`, which `declared` declares.
struct ToldLocal {
    at: (u32, u32),
    declared: (u32, u32),
    ty: String,
}

/// What one place in the queried module names, before it is shown.
#[derive(Clone)]
struct Hit {
    kind: Kind,
    ty: Option<Typed>,
    def: Option<DefId>,
    /// A local's declaration, by output file and span; an item's comes
    /// from its interface's anchors.
    declaration: Option<(usize, u32, u32)>,
}

impl Told {
    /// What is at `at` in the module `m`.
    fn at(&self, m: usize, at: (u32, u32)) -> Option<Hit> {
        if let Ok(k) = self.locals.binary_search_by_key(&at, |l| l.at) {
            let ToldLocal { declared, ty, .. } = &self.locals[k];
            return Some(Hit {
                kind: Kind::Local,
                ty: Some(Typed::Text(ty.clone())),
                def: None,
                declaration: Some((m, declared.0, declared.1)),
            });
        }
        let k = (self.uses)
            .binary_search_by_key(&at, |u| (u.lo, u.hi))
            .ok()?;
        let &ResolvedUse { def, kind, .. } = &self.uses[k];
        Some(Hit {
            kind,
            ty: None,
            def: Some(def),
            declaration: None,
        })
    }
}

impl Typed {
    fn show(self, names: &Names<'_>) -> String {
        match self {
            Typed::Ty(t) => show_ty_full(names, t),
            Typed::Text(text) => text,
        }
    }
}

impl Run<'_> {
    /// Whether module `m` is checked again for a completion query, with
    /// its facts kept: the queried module, when the query is one.
    pub(crate) fn probing(&self, m: usize) -> bool {
        self.query.as_ref().is_some_and(|q| q.ask == Ask::Complete) && self.queried(m)
    }

    /// Whether module `m`, when its entry has errors, is checked again for
    /// a hover or references query and keeps its bodies for the run: an
    /// entry with errors leaves its bodies out, and the query reads them.
    /// Those are the queried module's, where a local's binding and reads
    /// are. Cost: one check of the module with errors, as an edit makes.
    pub(crate) fn rechecks_queried(&self, m: usize) -> bool {
        match self.query.as_ref().map(|q| q.ask) {
            Some(Ask::Refers | Ask::Annotate | Ask::Uses) => self.queried(m),
            _ => false,
        }
    }

    /// Whether an [`Ask::Annotate`] query reads module `m`, which is then
    /// checked again also where the cache has it: a stored body does not name
    /// every local that its source reads, and its answer would depend on what
    /// ran before. Cost: one check of each annotated module a query.
    pub(crate) fn annotates(&self, m: usize) -> bool {
        self.query.as_ref().is_some_and(|q| q.ask == Ask::Annotate) && self.queried(m)
    }

    /// The receiver node the checker probes in module `m`, for a
    /// completion after `.`.
    pub(crate) fn probe_node(&self, m: usize) -> Option<NodeIdx> {
        if !self.probing(m) {
            return None;
        }
        match self.context(m)? {
            Context::Member { receiver } => Some(receiver),
            _ => None,
        }
    }

    /// The completion context at the query's offset in module `m`: what
    /// precedes the identifier being written there, if any.
    fn context(&self, m: usize) -> Option<Context> {
        let q = self.query.as_ref()?;
        let src = self.src(m);
        let tokens = &src.parse.tokens;
        // The first token at or after the offset, unless the offset ends
        // an identifier being written, which counts as before it.
        let mut at = tokens.start.partition_point(|&s| s < q.offset);
        if let Some(t) = at.checked_sub(1)
            && tokens.kind[t] == TokenKind::Ident
            && tokens.end[t] >= q.offset
        {
            at = t;
        }
        let line_start = src.text[..q.offset as usize]
            .rfind('\n')
            .map_or(0, |i| i + 1);
        let line = src.text[line_start..q.offset as usize].trim_start();
        let line = line.strip_prefix("pub ").unwrap_or(line);
        if let Some(path) = line.strip_prefix("use ")
            && path
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
        {
            return Some(Context::UsePath {
                prefix: path.rsplit_once('.').map_or_default(|(p, _)| p.to_owned()),
            });
        }
        let dot = at
            .checked_sub(1)
            .filter(|&d| tokens.kind[d] == TokenKind::Dot);
        let Some(dot) = dot else {
            return Some(Context::Scope);
        };
        // The field expression whose `.` that is: its receiver is its
        // first child.
        let field = src.root().descendants().find(|n| {
            n.kind() == hd_syntax::SyntaxKind::FieldExpr
                && n.direct_tokens().any(|t| t.idx() == dot)
        })?;
        let receiver = field.children().next()?;
        Some(Context::Member {
            receiver: receiver.index(),
        })
    }

    /// Answers a completion query: the names that may be written at the
    /// offset. Cost: the queried module's check with its facts kept, as
    /// the driver runs it on a miss, then one pass over the candidates.
    pub(crate) fn completion(&self) -> Option<Vec<Candidate>> {
        let q = self.query.as_ref().filter(|q| q.ask == Ask::Complete)?;
        let m = (0..self.table.modules.len()).find(|&m| self.queried(m))?;
        let names = self.names();
        // The queried module's lowering, at most once: its scope, and the
        // anchors of its private items.
        let local = std::cell::OnceCell::new();
        let lowered = || {
            local
                .get_or_init(|| self.lower_module(m, &mut hd_diag::DiagBuf::default()))
                .as_ref()
        };
        let mut out: Vec<Candidate> = match self.context(m)? {
            Context::UsePath { prefix } => self.module_paths(&prefix),
            Context::Member { receiver } => {
                let src = self.src(m);
                let node = src.parse.tree.node(receiver);
                let module = (node.kind() == hd_syntax::SyntaxKind::NameExpr)
                    .then(|| {
                        let text = src
                            .text
                            .get(src.span(node).lo as usize..src.span(node).hi as usize)?;
                        let scope = lowered()?.scope.named(&names);
                        scope.into_iter().find_map(|(n, b)| match b {
                            hd_iface::Named::Module(path) if n == text => Some(path),
                            _ => None,
                        })
                    })
                    .flatten();
                match module {
                    Some(path) => self.module_items(&path),
                    None => self
                        .probed
                        .get()
                        .into_iter()
                        .flatten()
                        .map(|mb| Candidate {
                            name: mb.name.clone(),
                            kind: if mb.method { Kind::Method } else { Kind::Field },
                            detail: (!mb.detail.is_empty()).then(|| mb.detail.clone()),
                            deprecated: mb.deprecated,
                            declared: self.declared(mb.def, m, &lowered),
                        })
                        .collect(),
                }
            }
            Context::Scope => self.scope_names(m, q.offset, &lowered),
        };
        // Each name once, a local before the item it shadows; a field
        // and a method may share a name (names.member.shared-name).
        out.sort_stable_by(|a, b| {
            a.name
                .cmp(&b.name)
                .then((b.kind == Kind::Local).cmp(&(a.kind == Kind::Local)))
        });
        out.dedup_by(|later, kept| {
            later.name == kept.name
                && !matches!(
                    (later.kind, kept.kind),
                    (Kind::Field, Kind::Method) | (Kind::Method, Kind::Field)
                )
        });
        Some(out)
    }

    /// The modules a `use` path names after `prefix`: each module's next
    /// segment, the root package's written as `pkg`, std's from its
    /// sources.
    fn module_paths(&self, prefix: &str) -> Vec<Candidate> {
        let root = self
            .table
            .modules
            .iter()
            .find(|x| x.package == 0)
            .map(|x| x.path.split('.').next().unwrap_or_default().to_owned());
        let mut paths: Vec<String> = self
            .table
            .modules
            .iter()
            .filter_map(|x| match (&root, x.package) {
                (Some(root), 0) => Some(format!("pkg{}", x.path.strip_prefix(root.as_str())?)),
                _ => Some(x.path.clone()),
            })
            .collect();
        paths.extend(
            hd_project::SourceSet::list(self.host.std)
                .into_iter()
                .filter_map(|e| {
                    let stem = e.path.strip_suffix(".hd")?;
                    Some(format!("std.{}", stem.replace('/', ".")))
                }),
        );
        let lead = if prefix.is_empty() {
            String::new()
        } else {
            format!("{prefix}.")
        };
        let modules = self.deprecated_modules();
        let names = self.names();
        paths
            .iter()
            .filter_map(|p| {
                let rest = p.strip_prefix(lead.as_str())?;
                let next = rest.split('.').next()?;
                (!next.is_empty()).then(|| Candidate {
                    name: next.to_owned(),
                    kind: Kind::Module,
                    detail: None,
                    deprecated: {
                        let path = format!("{lead}{next}");
                        let path = match (path.strip_prefix("pkg."), &root) {
                            (Some(rest), Some(package)) => format!("{package}.{rest}"),
                            _ => path,
                        };
                        modules.contains(&DefId::from_raw(names.module(&path).raw()))
                    },
                    declared: None,
                })
            })
            .collect()
    }

    /// The public items of the module at `path`, as `module.` offers them.
    fn module_items(&self, path: &str) -> Vec<Candidate> {
        let Some(m) = self.table.modules.iter().position(|x| x.path == path) else {
            return Vec::new();
        };
        let names = self.names();
        self.lower_module(m, &mut hd_diag::DiagBuf::default())
            .map_or_default(|lowered| {
                lowered
                    .items
                    .iter()
                    .filter(|it| it.public)
                    .map(|it| Candidate {
                        name: names.text(it.name).to_owned(),
                        kind: Kind::Item,
                        detail: None,
                        deprecated: it.is_deprecated(),
                        declared: self.declared(it.def, m, &|| None),
                    })
                    .collect()
            })
    }

    /// Index the unit-level marks once per completion. A module's
    /// deprecation never propagates to a name imported from it.
    fn deprecated_modules(&self) -> hd_base::HashSet<DefId> {
        self.iface
            .iter()
            .filter_map(|slot| slot.get()?.as_ref())
            .flat_map(|iface| iface.items.module_marks())
            .filter_map(|(id, mark)| (mark.kind == hd_iface::MarkKind::Deprecated).then_some(*id))
            .collect()
    }

    /// The names in scope at `offset` of module `m`: the module's items,
    /// its `use` names and the prelude, and the locals whose binding
    /// comes before the offset in a block that holds it.
    fn scope_names<'l>(
        &self,
        m: usize,
        offset: u32,
        lowered: &dyn Fn() -> Option<&'l hd_iface::lower::ModOut>,
    ) -> Vec<Candidate> {
        let names = self.names();
        let modules = self.deprecated_modules();
        let mut out: Vec<Candidate> = lowered().map_or_default(|lowered| {
            // Private items have no interface. Index them once rather
            // than scanning the module for each name offered.
            let own: hd_base::HashSet<_> = lowered
                .items
                .iter()
                .filter(|it| it.is_deprecated())
                .map(|it| it.def)
                .collect();
            lowered
                .scope
                .named(&names)
                .into_iter()
                .map(|(name, bound)| {
                    let (kind, declared, deprecated) = match &bound {
                        hd_iface::Named::Item { module, name } => {
                            let def = names.item(module, name);
                            let deprecated = if module == &self.table.modules[m].path {
                                own.contains(&def)
                            } else {
                                self.item_module(def)
                                    .and_then(|mid| {
                                        self.iface_of(self.table.modules[mid.idx()].unit)
                                    })
                                    .is_some_and(|iface| {
                                        iface.item(def).is_some_and(hd_iface::Item::is_deprecated)
                                    })
                            };
                            (
                                Kind::Item,
                                self.declared(def, m, &|| Some(lowered)),
                                deprecated,
                            )
                        }
                        hd_iface::Named::Module(path) => (
                            Kind::Module,
                            None,
                            modules.contains(&DefId::from_raw(names.module(path).raw())),
                        ),
                    };
                    Candidate {
                        name,
                        kind,
                        detail: None,
                        deprecated,
                        declared,
                    }
                })
                .collect()
        });
        if let Some(number) = self.repl_number(m) {
            out.extend(self.session_candidates(number));
        }
        let src = self.src(m);
        let tree = &src.parse.tree;
        let tokens = &src.parse.tokens;
        for b in self.bindings.get().into_iter().flatten() {
            let node = tree.node(b.name);
            let span = src.span(node);
            if span.lo >= offset {
                continue;
            }
            // Visible from the binding to the end of its enclosing block,
            // or of the function or closure its parameter list opens.
            let mut up = tree.parent(b.node);
            let visible = loop {
                let Some(p) = up else { break false };
                let kind = tree.kind(p);
                if matches!(
                    kind,
                    hd_syntax::SyntaxKind::Block
                        | hd_syntax::SyntaxKind::FnDecl
                        | hd_syntax::SyntaxKind::ClosureExpr
                        | hd_syntax::SyntaxKind::MatchArm
                        | hd_syntax::SyntaxKind::ForExpr
                ) {
                    let s = src.span(tree.node(p));
                    break s.lo <= offset && offset <= s.hi;
                }
                up = tree.parent(p);
            };
            // The binding's name: the first identifier of its syntax.
            let (first, last) = (node.first_token().idx(), node.last_token().idx());
            let Some(name) = (first..=last)
                .find(|&t| tokens.kind[t] == TokenKind::Ident)
                .and_then(|t| {
                    src.text
                        .get(tokens.start[t] as usize..tokens.end[t] as usize)
                })
            else {
                continue;
            };
            if visible && !name.is_empty() {
                out.push(Candidate {
                    name: name.to_owned(),
                    kind: Kind::Local,
                    detail: None,
                    deprecated: false,
                    declared: None,
                });
            }
        }
        out
    }

    /// The names REPL input `number` may name beyond its own scope: those
    /// each earlier input that did not fail binds in the session, and
    /// `src/lib.hd`'s scope (`cli.repl.package.lib`). Its build sees only
    /// those its text names yet ([`crate::Session::reach`]); a completion
    /// offers them all.
    fn session_candidates(&self, number: u32) -> Vec<Candidate> {
        let failed = &self.repl_inputs.failed;
        let mut out: Vec<Candidate> = self
            .session
            .into_iter()
            .flat_map(|s| s.inputs.range(..number))
            .filter(|(n, _)| !failed.contains(*n))
            .flat_map(|(_, entries)| &entries.scope)
            .map(|name| Candidate {
                name: name.clone(),
                kind: Kind::Item,
                detail: None,
                deprecated: false,
                declared: None,
            })
            .collect();
        if let Some(lib) = self.lib_scope() {
            let names = self.names();
            out.extend(
                lib.scope
                    .named(&names)
                    .into_iter()
                    .map(|(name, bound)| Candidate {
                        name,
                        kind: match bound {
                            hd_iface::Named::Item { .. } => Kind::Item,
                            hd_iface::Named::Module(_) => Kind::Module,
                        },
                        detail: None,
                        deprecated: false,
                        declared: None,
                    }),
            );
        }
        out
    }

    /// Whether module `m` is the queried one, so its `check` entry is read
    /// whole.
    pub(crate) fn queried(&self, m: usize) -> bool {
        self.query.as_ref().is_some_and(|q| {
            let file = self.table.modules[m].file;
            let file = self.table.files.get(file.idx());
            if q.ask == Ask::Annotate {
                file.is_some_and(|f| f.starts_with(&q.file))
            } else {
                file == Some(&q.file)
            }
        })
    }

    /// Answers the run's query. Cost: one decode of the queried module's
    /// bodies from its `check` entry and a pass over their instructions,
    /// or one resolution of its scope when no body reads the name; nothing
    /// for a run with no query.
    pub(crate) fn reference(&self) -> Option<Reference> {
        let (_, name, (lo, hi), hit) = self.target()?;
        let names = self.names();
        let item = hit.def.map(|d| (names.module_of(d), self.member_path(d)));
        let declaration = hit.declaration.or_else(|| self.declared_at(hit.def?));
        Some(Reference {
            name,
            span: (lo, hi),
            kind: hit.kind,
            ty: hit.ty.map(|t| t.show(&names)),
            item,
            declaration,
        })
    }

    /// Answers an [`Ask::Annotate`] query: each queried module's
    /// identifiers with what they refer to. Cost: per module, one decode
    /// of its bodies per distinct identifier name and a pass over their
    /// instructions, one scope resolution per capitalized name no body
    /// reads, and one pass over the bodies for borrow sources.
    pub(crate) fn annotations(&self) -> Option<Vec<Annotated>> {
        self.query.as_ref().filter(|q| q.ask == Ask::Annotate)?;
        let names = self.names();
        let mut out = Vec::new();
        for m in (0..self.table.modules.len()).filter(|&m| self.queried(m)) {
            let src = self.src(m);
            let tokens = &src.parse.tokens;
            let mut by_name: std::collections::BTreeMap<&str, Vec<(u32, u32)>> =
                std::collections::BTreeMap::new();
            for t in 0..tokens.kind.len() {
                if tokens.kind[t] == TokenKind::Ident
                    && let Some(text) = src
                        .text
                        .get(tokens.start[t] as usize..tokens.end[t] as usize)
                {
                    by_name
                        .entry(text)
                        .or_default()
                        .push((tokens.start[t], tokens.end[t]));
                }
            }
            let borrows = self.borrow_sources(m);
            let mut facts = Vec::new();
            for (name, spans) in &by_name {
                let hits = self.hits_in_bodies(m, spans, name);
                let scoped = || {
                    name.starts_with(|c: char| c.is_ascii_uppercase())
                        .then(|| self.reference_in_scope(m, name))
                        .flatten()
                };
                for (&span, hit) in spans.iter().zip(hits) {
                    let Some(hit) = hit.or_else(scoped) else {
                        continue;
                    };
                    // A local's binding is its name's token in the
                    // declaring syntax: `names` in `mut names`.
                    let binding = (hit.kind == Kind::Local)
                        .then_some(hit.declaration)
                        .flatten()
                        .and_then(|(_, lo, hi)| {
                            let at = spans.partition_point(|s| s.0 < lo);
                            spans.get(at).copied().filter(|s| s.1 <= hi)
                        });
                    facts.push(TokenFact {
                        span,
                        kind: hit.kind,
                        ty: hit.ty.map(|t| t.show(&names)),
                        item: hit.def.map(|d| (names.module_of(d), self.member_path(d))),
                        binding,
                        borrows: (binding == Some(span))
                            .then(|| borrows.get(&span).copied())
                            .flatten(),
                    });
                }
            }
            facts.sort_stable_by_key(|f| f.span);
            out.push(Annotated {
                test_requirements: self.test_requirements(m),
                file: self.table.files[self.table.modules[m].file.idx()].clone(),
                tokens: facts,
            });
        }
        Some(out)
    }

    /// Collect the checked rows of every registration in one annotated
    /// module, including test-only traits absent from manifest selectors.
    /// cost: one item decode, one pass over registrations and items, O(K log K) for K keys.
    fn test_requirements(&self, m: usize) -> Option<Vec<String>> {
        let checked = self.check[m].get()?.as_ref()?;
        let regs = self.regs[m].get()?;
        if checked.has_errors || regs.is_empty() {
            return None;
        }
        let names = self.names();
        let mut bodies = hd_base::HashSet::default();
        for reg in regs {
            bodies.insert(names.item(&self.table.modules[m].path, reg.body.as_deref()?));
        }
        let sections = crate::split_sections(checked.entry.as_deref()?)?;
        let items = hd_iface::decode_items(&names, sections.get(2)?)?;
        let mut caps = Vec::new();
        for item in &items.0 {
            if !bodies.remove(&item.def) {
                continue;
            }
            let hd_iface::ItemData::Fn(sig, _) = &item.data else {
                return None;
            };
            for key in self.pool.row_data(sig.row).keys {
                let hd_types::TyData::TraitValue { def, .. } = self.pool.get(key) else {
                    return None;
                };
                let path = names.path(def).replace('/', ".");
                let capability = hd_host_abi::TABLE
                    .iter()
                    .find(|host| hd_host_abi::public_provider_path(host) == path)
                    .map_or(path.as_str(), |host| host.key);
                caps.push(capability.to_owned());
            }
        }
        caps.sort_stable();
        caps.dedup();
        bodies.is_empty().then_some(caps)
    }

    /// Each local of module `m` whose borrow source the checker
    /// establishes, by its name's token: the span of the one expression
    /// its initializer borrows from. An initializer `&place` borrows from
    /// the place; a call's result from the argument whose loan origin is
    /// the result's, when exactly one argument has it. A result with no
    /// loan row, or one several arguments share, has no single source and
    /// is left out. Cost: one decode of the module's bodies and a pass
    /// over their instructions and call-loan rows.
    fn borrow_sources(&self, m: usize) -> hd_base::HashMap<(u32, u32), (u32, u32)> {
        let mut out = hd_base::HashMap::default();
        let Some(entry) = self.check[m]
            .get()
            .and_then(|c| c.as_ref())
            .and_then(|c| c.entry.clone())
        else {
            return out;
        };
        let src = self.src(m);
        let span_of = |node: NodeIdx| {
            (node != NodeIdx::NONE && node.idx() < src.parse.tree.len()).then(|| {
                let s = src.span(src.parse.tree.node(node));
                (s.lo, s.hi)
            })
        };
        // A local by its name's token: `names` in `mut names`.
        let name_of = |node: NodeIdx| {
            let (lo, hi) = span_of(node)?;
            let toks = &src.parse.tokens;
            let at = toks.start.partition_point(|&s| s < lo);
            (at..toks.kind.len())
                .take_while(|&t| toks.end[t] <= hi)
                .find(|&t| toks.kind[t] == TokenKind::Ident)
                .map(|t| (toks.start[t], toks.end[t]))
        };
        let Some(index) = body_index(&entry) else {
            return out;
        };
        for (_, at) in index {
            let Some(body) =
                hd_tir::wire::read_body(&entry[at], &self.pool, &self.paths, &self.syms)
            else {
                continue;
            };
            if body.kind == hd_tir::ir::BodyKind::DeriveInstance {
                continue;
            }
            for i in 0..body.len() {
                if body.tags[i] != hd_tir::Tag::Store {
                    continue;
                }
                let Some(place) = body.decode_place(body.data[i][0]) else {
                    continue;
                };
                let PlaceRoot::Local(l) = place.root else {
                    continue;
                };
                if !place.proj.is_empty() {
                    continue;
                }
                let Some(decl) = body.local_syn.get(l.idx()).and_then(|&n| name_of(n)) else {
                    continue;
                };
                let Some(value) = hd_tir::ir::Ref(body.data[i][1]).as_inst() else {
                    continue;
                };
                let v = value.0 as usize;
                let source = if body.tags.get(v) == Some(&hd_tir::Tag::Ref) {
                    body.syn.get(v).and_then(|&n| span_of(n)).map(|(lo, hi)| {
                        // `&xs` borrows from `xs`: the place after the `&`.
                        let text = &src.text[lo as usize..hi as usize];
                        let skip = text.len() - text.trim_start_matches(['&', ' ']).len();
                        let skip = if text.trim_start_matches(['&', ' ']).starts_with("mut ") {
                            skip + 4
                        } else {
                            skip
                        };
                        (lo + u32::try_from(skip).unwrap_or(0), hi)
                    })
                } else if body.tags.get(v).is_some_and(|t| t.takes_call_loans()) {
                    Self::call_loan_source(&body, v).and_then(&span_of)
                } else {
                    None
                };
                if let Some(source) = source {
                    out.insert(decl, source);
                }
            }
        }
        out
    }

    /// The syntax node of the one argument of call `c` whose loan origin
    /// its result's reference fragments all have, when exactly one
    /// argument has it.
    fn call_loan_source(body: &hd_tir::Body, c: usize) -> Option<NodeIdx> {
        let rows: Vec<_> = body
            .loan_slots
            .iter()
            .filter(|r| r.call as usize == c)
            .collect();
        let mut result = rows
            .iter()
            .filter(|r| r.arg == hd_tir::ir::LoanSlot::RESULT);
        let origin = result.next()?.origin;
        if result.any(|r| r.origin != origin) {
            return None;
        }
        let mut args = rows
            .iter()
            .filter(|r| r.arg != hd_tir::ir::LoanSlot::RESULT && r.origin == origin)
            .map(|r| r.arg);
        let arg = args.next()?;
        if args.any(|a| a != arg) {
            return None;
        }
        let value = hd_tir::ir::Ref(*body.call_args(c).get(arg as usize)?).as_inst()?;
        let node = *body.syn.get(value.0 as usize)?;
        // An auto-referenced receiver's `Ref` names the receiver itself.
        Some(node)
    }

    /// The queried module, the identifier at the query's offset (the one
    /// it is in, or just after) with its span, and what it refers to.
    fn target(&self) -> Option<(usize, String, (u32, u32), Hit)> {
        let q = self
            .query
            .as_ref()
            .filter(|q| !matches!(q.ask, Ask::Complete | Ask::Annotate))?;
        let m = (0..self.table.modules.len()).find(|&m| self.queried(m))?;
        let (name, (lo, hi)) = self.name_at(m, q.offset)?;
        let hit = if q.ask == Ask::Uses {
            // What the module's check or lowering resolved there,
            // else a declaration's own name, else a local, which no record
            // names, else what the scope binds, as a module's name.
            self.written_at(m, (lo, hi))
                .or_else(|| self.declared_here(m, (lo, hi), &name))
                .or_else(|| {
                    self.hits_in_bodies(m, &[(lo, hi)], &name)
                        .pop()
                        .flatten()
                        .filter(|h| h.kind == Kind::Local)
                })
        } else {
            self.hits_in_bodies(m, &[(lo, hi)], &name).pop().flatten()
        }
        .or_else(|| self.reference_in_scope(m, &name))?;
        Some((m, name, (lo, hi), hit))
    }

    /// The target module `m`'s records name at `(lo, hi)`
    /// ([`Self::keep_written`]); a module answers `None`, as it has no
    /// declaration to find uses of.
    fn written_at(&self, m: usize, (lo, hi): (u32, u32)) -> Option<Hit> {
        let &ResolvedUse { def, kind, .. } = self.written[m]
            .get()?
            .iter()
            .find(|u| (u.lo, u.hi) == (lo, hi))?;
        Some(Hit {
            kind,
            ty: None,
            def: Some(def),
            declaration: None,
        })
    }

    /// The declaration a record names, and its kind: its `def`, or the
    /// field, variant or variant's field below it. A field's path is made
    /// when first named, as [`Self::hits_in_bodies`] names it; a
    /// variant's lowering made. `None` for a module. Cost: up to two path
    /// lookups.
    fn written_def(&self, u: &WrittenUse) -> Option<(DefId, Kind)> {
        let paths = &self.paths;
        let id = |d: DefId| hd_base::PathId::from_raw(d.raw());
        let def = |p: hd_base::PathId| DefId::from_raw(p.raw());
        let text = |s: hd_base::Symbol| self.syms.resolve(s);
        match u.member.as_slice() {
            [] => match paths.kind(id(u.def)) {
                PathKind::Module | PathKind::Package => None,
                PathKind::Member => Some((u.def, Kind::Method)),
                _ => Some((u.def, Kind::Item)),
            },
            [n] => {
                let n = text(*n);
                if let Some(v) = paths.find(id(u.def), PathKind::Variant, n) {
                    return Some((def(v), Kind::Item));
                }
                let f = paths.intern(id(u.def), PathKind::Member, n);
                Some((def(f), Kind::Field))
            }
            [v, f] => {
                let v = paths.find(id(u.def), PathKind::Variant, text(*v))?;
                let f = paths.intern(v, PathKind::Member, text(*f));
                Some((def(f), Kind::Field))
            }
            _ => None,
        }
    }

    /// The item, member or field whose declared name is at `(lo, hi)` of
    /// module `m`. Cost: one lowering of the module (its scope's), then
    /// one [`Self::declared_at`] per item anchored in the top-level
    /// declaration that holds the span, and per field of it so named.
    fn declared_here(&self, m: usize, (lo, hi): (u32, u32), name: &str) -> Option<Hit> {
        let lowered = self.lower_module(m, &mut hd_diag::DiagBuf::default())?;
        let src = self.src(m);
        let top = src
            .parse
            .tree
            .root()
            .children()
            .map(|n| src.span(n))
            .find(|s| s.lo <= lo && hi <= s.hi)?;
        let file = self.table.modules[m].file.idx();
        let names = self.names();
        let is_named =
            |d: DefId| d != DefId::NONE && names.display_name(d).rsplit('.').next() == Some(name);
        // A field's declared name is followed by its `:`.
        let tokens = &src.parse.tokens;
        let t = tokens.start.partition_point(|&s| s < lo);
        let labelled = tokens.kind.get(t + 1) == Some(&TokenKind::Colon);
        let mut tried = hd_base::HashSet::default();
        for &(def, slot, anchor) in &lowered.anchors {
            if slot != 0 || !tried.insert(def) {
                continue;
            }
            let Some(at) = hd_iface::anchor::resolve(&src, &anchor) else {
                continue;
            };
            if at.lo < top.lo || at.lo >= top.hi {
                continue;
            }
            let field = names.member(def, PathKind::Member, name);
            let owner = hd_base::PathId::from_raw(def.raw());
            let as_def = |p: hd_base::PathId| DefId::from_raw(p.raw());
            // A variant, and a variant's labelled field: `r` of `Rgb(r: i32)`.
            let variant = self.paths.find(owner, PathKind::Variant, name).map(as_def);
            let payload = labelled
                .then(|| self.variant_around(m, lo))
                .flatten()
                .and_then(|v| self.paths.find(owner, PathKind::Variant, &v))
                .map(|v| as_def(self.paths.intern(v, PathKind::Member, name)));
            let candidates = [
                (Some(def), false),
                (Some(field), true),
                (variant, false),
                (payload, true),
            ];
            for (d, is_field) in candidates
                .into_iter()
                .filter_map(|(d, f)| Some((d?, f)))
                .filter(|&(_, f)| !f || labelled)
            {
                if is_named(d) && self.declared_at(d) == Some((file, lo, hi)) {
                    return Some(Hit {
                        kind: if is_field {
                            Kind::Field
                        } else if self.is_member(d) {
                            Kind::Method
                        } else {
                            Kind::Item
                        },
                        ty: None,
                        def: Some(d),
                        declaration: Some((file, lo, hi)),
                    });
                }
            }
        }
        None
    }

    /// The name of the enum variant whose declaration in module `m` holds
    /// byte `at`. Cost: one walk of the top-level declaration there.
    fn variant_around(&self, m: usize, at: u32) -> Option<String> {
        let src = self.src(m);
        let top = src.root().children().find(|n| {
            let s = src.span(*n);
            s.lo <= at && at < s.hi
        })?;
        let v = top.descendants().find(|n| {
            let s = src.span(*n);
            n.kind() == hd_syntax::SyntaxKind::EnumVariant && s.lo <= at && at < s.hi
        })?;
        Some(src.text(v.name(&src.parse.tokens)?).to_owned())
    }

    /// The identifier of module `m` that `offset` is in, or just after, and
    /// its span.
    fn name_at(&self, m: usize, offset: u32) -> Option<(String, (u32, u32))> {
        let src = self.src(m);
        let tokens = &src.parse.tokens;
        let t = tokens
            .start
            .partition_point(|&s| s <= offset)
            .checked_sub(1)?;
        let t = [t, t.wrapping_sub(1)]
            .into_iter()
            .find(|&t| tokens.kind.get(t) == Some(&TokenKind::Ident) && offset <= tokens.end[t])?;
        let (lo, hi) = (tokens.start[t], tokens.end[t]);
        Some((src.text.get(lo as usize..hi as usize)?.to_owned(), (lo, hi)))
    }

    /// Collect all resolved names only on a root module's first references
    /// request for this check key. This includes imports and erroneous bodies.
    pub(crate) fn records_uses(&self, m: usize) -> bool {
        !self.written.is_empty()
            && self.table.modules[m].package == 0
            && self.written[m].get().is_none()
    }

    /// Keeps the names that the check of module `m` recorded for a query,
    /// in source order.
    /// Cost: one pass over checker and lowering facts, up to two member
    /// lookups per record, and a sort of a query's own.
    pub(crate) fn keep_written(&self, m: usize, facts: &SourceFacts, lowered: &ModOut) {
        let resolved = |u: &WrittenUse| {
            let (def, kind) = self.written_def(u)?;
            Some(ResolvedUse {
                lo: u.span.lo,
                hi: u.span.hi,
                def,
                kind,
            })
        };
        if self.records_uses(m) {
            let mut index: Vec<_> = (facts.uses.iter())
                .chain(&lowered.uses)
                .chain(&lowered.imports)
                .filter_map(resolved)
                .collect();
            // Resolution and emission often report a callee twice in succession.
            index.dedup();
            let _ = self.written[m].set(index);
        }
        let Some(told) = self.told.get(m).filter(|_| self.rechecks_queried(m)) else {
            return;
        };
        let src = self.src(m);
        let tokens = &src.parse.tokens;
        let named = |n: NodeIdx| {
            let node = src.parse.tree.node(n);
            (node.first_token().idx()..=node.last_token().idx())
                .find(|&t| tokens.kind[t] == TokenKind::Ident)
                .map(|t| (tokens.start[t], tokens.end[t]))
        };
        let declared = |n: NodeIdx| {
            let span = src.span(src.parse.tree.node(n));
            (span.lo, span.hi)
        };
        let mut locals: Vec<_> = (facts.mentions.iter())
            .filter_map(|x| {
                Some(ToldLocal {
                    at: named(x.node)?,
                    declared: declared(x.declared),
                    ty: x.ty.clone(),
                })
            })
            .collect();
        let mut uses: Vec<_> = facts.uses.iter().filter_map(resolved).collect();
        locals.sort_stable_by_key(|l| l.at);
        uses.sort_stable_by_key(|u| (u.lo, u.hi));
        let _ = told.set(Told { uses, locals });
    }

    /// Use the same stable path table and code-line anchors as Check.
    /// Cost: one row per resolved name and one per distinct path segment.
    pub(crate) fn write_uses(&self, m: usize, index: &[ResolvedUse]) -> Vec<u8> {
        let lines = self.lines(m);
        let mut paths = TableWriter::new(&self.pool, &self.paths, &self.syms);
        let mut rows = Writer::default();
        rows.len_of(index);
        for u in index {
            rows.u32(paths.def(u.def));
            rows.u8(match u.kind {
                Kind::Item => 0,
                Kind::Method => 1,
                Kind::Field => 2,
                Kind::Local => 3,
                Kind::Module => 4,
            });
            lines.write(&mut rows, u.lo);
            lines.write(&mut rows, u.hi);
        }
        let mut w = Writer::default();
        paths.write(&mut w);
        w.bytes.extend(rows.bytes);
        w.bytes
    }

    pub(crate) fn read_uses(&self, m: usize, bytes: &[u8]) -> Option<Vec<ResolvedUse>> {
        let lines = self.lines(m);
        let mut r = Reader::new(bytes);
        let paths = Tables::read(&mut r, &self.pool, &self.paths, &self.syms)?;
        let count = r.count();
        let mut index = Vec::with_capacity(count);
        for _ in 0..count {
            let def = paths.def(r.u32())?;
            let kind = match r.u8() {
                0 => Kind::Item,
                1 => Kind::Method,
                2 => Kind::Field,
                3 => Kind::Local,
                4 => Kind::Module,
                _ => return None,
            };
            index.push(ResolvedUse {
                def,
                kind,
                lo: lines.read(&mut r),
                hi: lines.read(&mut r),
            });
        }
        (r.ok() && r.at_end()).then_some(index)
    }

    /// Every use of the declaration, in file and offset order. One pass
    /// over the resolved rows and a sort of the matches. Only a local
    /// reads its own module's identifiers and checked bodies.
    pub(crate) fn uses(&self) -> Option<Vec<(usize, u32, u32)>> {
        self.query.as_ref().filter(|q| q.ask == Ask::Uses)?;
        let (m, name, _, target) = self.target()?;
        let mut out = Vec::new();
        if target.kind == Kind::Local {
            let src = self.src(m);
            let tokens = &src.parse.tokens;
            let spans: Vec<(u32, u32)> = (0..tokens.kind.len())
                .filter(|&t| {
                    tokens.kind[t] == TokenKind::Ident
                        && src
                            .text
                            .get(tokens.start[t] as usize..tokens.end[t] as usize)
                            == Some(name.as_str())
                })
                .map(|t| (tokens.start[t], tokens.end[t]))
                .collect();
            let file = self.table.modules[m].file.idx();
            for (span, hit) in spans.iter().zip(self.hits_in_bodies(m, &spans, &name)) {
                if hit.is_some_and(|h| h.kind == Kind::Local && h.declaration == target.declaration)
                {
                    out.push((file, span.0, span.1));
                }
            }
        } else if target.def.is_some() {
            for (mi, written) in self.written.iter().enumerate() {
                let file = self.table.modules[mi].file.idx();
                for u in written.get().into_iter().flatten() {
                    if Some(u.def) == target.def {
                        out.push((file, u.lo, u.hi));
                    }
                }
            }
        }
        let declaration = target.declaration.or_else(|| self.declared_at(target.def?));
        if let Some(d) = declaration
            && d.2 > d.1
        {
            out.push(d);
        }
        out.sort_stable();
        out.dedup();
        Some(out)
    }

    /// Each of the name's `spans` in module `m` (sorted, disjoint): what
    /// a checked body reads there ([`Self::hits_in_checked`]), else what
    /// the check of one with an error told ([`Told`]). Cost: the first,
    /// and two searches per span.
    fn hits_in_bodies(&self, m: usize, spans: &[(u32, u32)], name: &str) -> Vec<Option<Hit>> {
        let mut hits = self.hits_in_checked(m, spans, name);
        let Some(told) = self.told.get(m).and_then(OnceLock::get) else {
            return hits;
        };
        for (hit, at) in hits.iter_mut().zip(spans) {
            if hit.is_none() {
                *hit = told.at(m, *at);
            }
        }
        hits
    }

    /// Each of the name's `spans` in module `m` (sorted, disjoint) as the
    /// module's checked bodies read it: the innermost instruction over it
    /// that names a local, item, method or field, the variant a value is
    /// built as or a pattern tests, or the binding that declares a local
    /// there; `None` where no body reads it.
    fn hits_in_checked(&self, m: usize, spans: &[(u32, u32)], name: &str) -> Vec<Option<Hit>> {
        let mut best: Vec<Option<(u32, Hit)>> = vec![None; spans.len()];
        let Some(entry) = self.check[m]
            .get()
            .and_then(|c| c.as_ref())
            .and_then(|c| c.entry.clone())
        else {
            return vec![None; spans.len()];
        };
        let src = self.src(m);
        let names = self.names();
        let span_of = |node: NodeIdx| {
            (node != NodeIdx::NONE && node.idx() < src.parse.tree.len()).then(|| {
                let s = src.span(src.parse.tree.node(node));
                (s.lo, s.hi)
            })
        };
        // The spans a node `(a, b)` covers, by index.
        let covered = |(a, b): (u32, u32)| {
            let first = spans.partition_point(|&(lo, _)| lo < a);
            (first..spans.len())
                .take_while(move |&i| spans[i].0 < b)
                .filter(move |&i| spans[i].1 <= b)
        };
        // The innermost: the narrowest node over each span.
        let mut offer = |i: usize, width: u32, hit: &Hit| {
            if best[i].as_ref().is_none_or(|(w, _)| width < *w) {
                best[i] = Some((width, hit.clone()));
            }
        };
        let last = |d: DefId| names.display_name(d).rsplit('.').next() == Some(name);
        let Some(index) = body_index(&entry) else {
            return vec![None; spans.len()];
        };
        for (_, at) in index {
            let Some(body) =
                hd_tir::wire::read_body(&entry[at], &self.pool, &self.paths, &self.syms)
            else {
                continue;
            };
            // A derived instance's nodes are its template's (#311).
            if body.kind == hd_tir::ir::BodyKind::DeriveInstance {
                continue;
            }
            // Local `l`'s declaring node, when it is named `name`.
            let local = |l: usize| {
                let same = self.syms.resolve(*body.local_name.get(l)?) == name;
                same.then(|| span_of(*body.local_syn.get(l)?)).flatten()
            };
            let local_hit = |l: usize, decl: (u32, u32)| Hit {
                kind: Kind::Local,
                ty: body.local_ty.get(l).copied().map(Typed::Ty),
                def: None,
                declaration: Some((m, decl.0, decl.1)),
            };
            for l in 0..body.local_syn.len() {
                if let Some(decl) = local(l) {
                    let hit = local_hit(l, decl);
                    for k in covered(decl) {
                        offer(k, decl.1 - decl.0, &hit);
                    }
                }
            }
            // The variants the body's patterns test: `.Red` and
            // `Color.Green(n)` of a match's arms.
            for (at, width, hit) in self.tested_variants(&body, &src, name) {
                if let Ok(k) = spans.binary_search(&at) {
                    offer(k, width, &hit);
                }
            }
            for i in 0..body.len() {
                let Some(node) = body.syn.get(i).and_then(|&n| span_of(n)) else {
                    continue;
                };
                let mut over = covered(node).peekable();
                if over.peek().is_none() {
                    continue;
                }
                let over: Vec<usize> = over.collect();
                let width = node.1 - node.0;
                let item = |def: DefId, ty: Option<Ty>| Hit {
                    kind: if self.is_member(def) {
                        Kind::Method
                    } else {
                        Kind::Item
                    },
                    ty: ty.map(Typed::Ty),
                    def: Some(def),
                    declaration: None,
                };
                if body.tags[i].is_call() {
                    let def = match body.callee(i) {
                        Some(Callee::Item { def, .. }) => def,
                        Some(Callee::TraitMethod { method, .. }) => method,
                        None => continue,
                    };
                    if last(def) {
                        let hit = item(def, None);
                        for &k in &over {
                            offer(k, width, &hit);
                        }
                    }
                    continue;
                }
                let ty = body.ty.get(i).copied();
                // The variant a value is built as: `Red` of `.Red`,
                // `Green` of `Color.Green(2)`.
                if body.tags[i] == hd_tir::Tag::NewVariant {
                    let at = variant_token(&src, src.parse.tree.node(body.syn[i]));
                    if let Some(at) =
                        at.filter(|&at| src.text.get(at.0 as usize..at.1 as usize) == Some(name))
                        && let Some(hit) = ty.and_then(|t| self.variant_hit(t, name))
                        && let Ok(k) = spans.binary_search(&at)
                    {
                        offer(k, width, &hit);
                    }
                    continue;
                }
                // A field's label in a struct literal: `x` of `P { x: 1 }`.
                if matches!(
                    body.tags[i],
                    hd_tir::Tag::NewStruct | hd_tir::Tag::CopyStruct
                ) {
                    let field = ty
                        .and_then(|t| self.pool.types().adt(t))
                        .map(|(d, _)| names.member(d, PathKind::Member, name))
                        .filter(|&d| d != DefId::NONE);
                    if let Some(def) = field {
                        let hit = Hit {
                            kind: Kind::Field,
                            ty: None,
                            def: Some(def),
                            declaration: None,
                        };
                        let tokens = &src.parse.tokens;
                        for &k in &over {
                            let t = tokens.start.partition_point(|&s| s < spans[k].0);
                            if tokens.kind.get(t + 1) == Some(&TokenKind::Colon) {
                                offer(k, width, &hit);
                            }
                        }
                    }
                }
                if let Some(d) = body.global_read(i) {
                    if last(d) {
                        let hit = item(d, ty);
                        for &k in &over {
                            offer(k, width, &hit);
                        }
                    }
                    continue;
                }
                if body.tags[i] == hd_tir::Tag::ItemRef {
                    if let Some(&d) = body.record(body.data[i][1]).first()
                        && last(DefId::from_raw(d))
                    {
                        let hit = item(DefId::from_raw(d), ty);
                        for &k in &over {
                            offer(k, width, &hit);
                        }
                    }
                    continue;
                }
                if !matches!(
                    body.tags[i],
                    hd_tir::Tag::Read | hd_tir::Tag::Store | hd_tir::Tag::Ref
                ) {
                    continue;
                }
                let Some(place) = body.decode_place(body.data[i][0]) else {
                    continue;
                };
                // The name is the place's root local, which starts the
                // expression, or its last field, which ends it.
                if let PlaceRoot::Local(l) = place.root
                    && let Some(&k) = over.iter().find(|&&k| spans[k].0 == node.0)
                    && let Some(decl) = local(l.idx())
                {
                    offer(k, width, &local_hit(l.idx(), decl));
                    continue;
                }
                if let Some(Proj::Field(_)) = place.proj.last()
                    && let Some(&k) = over.iter().find(|&&k| spans[k].1 == node.1)
                {
                    // A `Ref` yields a reference to the field.
                    let ty = match (body.tags[i], ty.map(|t| self.pool.types().get(t))) {
                        (hd_tir::Tag::Ref, Some(hd_types::TyData::Ref { inner, .. })) => {
                            Some(inner)
                        }
                        _ => ty,
                    };
                    let def = self.place_owner(&body, &place).and_then(|o| {
                        let d = names.member(o, PathKind::Member, name);
                        (d != DefId::NONE).then_some(d)
                    });
                    offer(
                        k,
                        width,
                        &Hit {
                            kind: Kind::Field,
                            ty: ty.map(Typed::Ty),
                            def,
                            declaration: None,
                        },
                    );
                }
            }
        }
        best.into_iter().map(|b| b.map(|(_, hit)| hit)).collect()
    }

    /// Variant `name` of enum type `t`, or of the enum `t` refers to.
    fn variant_hit(&self, t: Ty, name: &str) -> Option<Hit> {
        let types = self.pool.types();
        let t = match types.get(t) {
            hd_types::TyData::Ref { inner, .. } => inner,
            _ => t,
        };
        let (e, _) = types.adt(t)?;
        let v = self
            .paths
            .find(hd_base::PathId::from_raw(e.raw()), PathKind::Variant, name)?;
        Some(Hit {
            kind: Kind::Item,
            ty: None,
            def: Some(DefId::from_raw(v.raw())),
            declaration: None,
        })
    }

    /// The variant patterns of `body` that name `name`: each one's name
    /// token, width and variant. A match's own patterns test its value's
    /// type. A sub-pattern tests the type of the payload, element or field
    /// it matches, which the decision records on the read of its column,
    /// once for the first row that reads it; later rows' sub-patterns at
    /// the same position of the same type take that row's type. The body
    /// records no type per pattern; this recovers each one's without
    /// checking again. Cost: one pass over the body's instructions, then
    /// one over each match's pattern nodes.
    fn tested_variants(
        &self,
        body: &hd_tir::Body,
        src: &hd_iface::Src<'_>,
        name: &str,
    ) -> Vec<((u32, u32), u32, Hit)> {
        use hd_syntax::SyntaxKind as S;
        #[derive(Clone, Copy, PartialEq, Eq, Hash)]
        enum At<'s> {
            Position(usize),
            Label(&'s str),
        }
        let tree = &src.parse.tree;
        let node = |n: NodeIdx| (n != NodeIdx::NONE && n.idx() < tree.len()).then(|| tree.node(n));
        let types = self.pool.types();
        let deref = |t: Ty| match types.get(t) {
            hd_types::TyData::Ref { inner, .. } => inner,
            _ => t,
        };
        let matches: Vec<usize> = (0..body.len())
            .filter(|&i| body.tags[i] == hd_tir::Tag::Match)
            .collect();
        if matches.is_empty() {
            return Vec::new();
        }
        // The type of the value each read sub-pattern matches.
        let mut read: hd_base::HashMap<NodeIdx, Ty> = hd_base::HashMap::default();
        for i in 0..body.len() {
            if matches!(body.tags[i], hd_tir::Tag::Read | hd_tir::Tag::Ref)
                && let (Some(&n), Some(&t)) = (body.syn.get(i), body.ty.get(i))
                && node(n).is_some_and(|p| is_pattern(p.kind()))
            {
                read.entry(n).or_insert(deref(t));
            }
        }
        let ident = |t: hd_base::TokenIdx| {
            matches!(src.tkind(t), Some(TokenKind::Ident | TokenKind::RawIdent))
        };
        let mut out = Vec::new();
        for i in matches {
            let (Some(n), Some(t)) = (node(body.syn[i]), body.value_ty(body.data[i][0])) else {
                continue;
            };
            let tops: Vec<_> = if n.kind() == S::MatchExpr {
                n.children()
                    .filter(|a| a.kind() == S::MatchArm)
                    .filter_map(|a| a.children().next())
                    .collect()
            } else {
                n.children().filter(|c| is_pattern(c.kind())).collect()
            };
            let mut level: Vec<_> = tops.into_iter().map(|p| (p, Some(deref(t)))).collect();
            while !level.is_empty() {
                // Each sub-pattern, by its parent's type, variant and position.
                let mut next = Vec::new();
                for (p, t) in level {
                    let (variant, list) = match p.kind() {
                        S::VariantPattern => {
                            let tok = p.direct_tokens().filter(|&k| ident(k)).last();
                            let text = tok.map(|k| src.text(k));
                            let hit = t.zip(text).and_then(|(t, v)| self.variant_hit(t, v));
                            if let (Some(k), Some(hit)) = (tok, &hit)
                                && text == Some(name)
                            {
                                let span = src.span(p);
                                let at = src.token_span(k);
                                out.push(((at.lo, at.hi), span.hi - span.lo, hit.clone()));
                            }
                            let variant = hit.and_then(|h| h.def);
                            (variant, p.child(S::PatternArgumentList))
                        }
                        S::TuplePattern | S::DataPattern => (None, Some(p)),
                        _ => continue,
                    };
                    let Some(list) = list else { continue };
                    for (k, c) in list.children().enumerate() {
                        let (at, sub) = match c.kind() {
                            S::NamedPattern | S::DataPatternField => {
                                let label = c.direct_tokens().find(|&k| ident(k));
                                let sub = c.children().find(|s| is_pattern(s.kind()));
                                (At::Label(label.map_or("", |k| src.text(k))), sub)
                            }
                            _ => (At::Position(k), Some(c)),
                        };
                        if let Some(sub) = sub {
                            next.push((sub, t.map(|t| (t, variant, at))));
                        }
                    }
                }
                let mut known = hd_base::HashMap::default();
                for (sub, key) in &next {
                    if let (Some(key), Some(&t)) = (key, read.get(&sub.index())) {
                        known.entry(*key).or_insert(t);
                    }
                }
                level = next
                    .into_iter()
                    .map(|(sub, key)| {
                        let t = read.get(&sub.index()).or_else(|| known.get(&key?));
                        (sub, t.copied())
                    })
                    .collect();
            }
        }
        out
    }

    /// The type that declares the field a one-step place projects: its
    /// root's type, through a reference. `None` for a place with more
    /// steps, whose middle types the body does not record.
    fn place_owner(&self, body: &hd_tir::Body, place: &hd_tir::ir::Place) -> Option<DefId> {
        let types = self.pool.types();
        let deref = match place.proj.as_slice() {
            [Proj::Field(_)] => false,
            [Proj::Deref, Proj::Field(_)] => true,
            _ => return None,
        };
        let ty = match place.root {
            PlaceRoot::Local(l) => *body.local_ty.get(l.idx())?,
            PlaceRoot::Value(v) => body.value_ty(v.0)?,
            _ => return None,
        };
        let ty = if deref { types.ref_inner(ty) } else { ty };
        types.adt(ty).map(|(d, _)| d)
    }

    /// Where completion candidate `d` is declared ([`Declared`]): its
    /// anchor in its unit's interface, else for a private item of the
    /// queried module `m`, in that module's `lowered` anchors; a field,
    /// which has no anchor, names its type's. Cost: a hash lookup or two,
    /// or a scan of the queried module's anchors.
    fn declared<'l>(
        &self,
        d: DefId,
        m: usize,
        lowered: &dyn Fn() -> Option<&'l hd_iface::lower::ModOut>,
    ) -> Option<Declared> {
        let anchor = |d: DefId| -> Option<(usize, hd_iface::anchor::Anchor)> {
            let mid = self.item_module(d)?.idx();
            let unit = self.table.modules[mid].unit;
            if let Some(iface) = self.iface_of(unit)
                && let Some((k, a)) = iface.spans.get(&(d, 0))
            {
                let target = self.table.units[unit.idx()].modules.get(*k as usize)?;
                return Some((target.idx(), *a));
            }
            if mid != m {
                return None;
            }
            let (_, _, a) = lowered()?
                .anchors
                .iter()
                .find(|&&(def, slot, _)| def == d && slot == 0)?;
            Some((mid, *a))
        };
        let (at, field) = if let Some(found) = anchor(d) {
            (found, false)
        } else {
            let owner = self.paths.parent(hd_base::PathId::from_raw(d.raw()));
            if owner.get().is_none() || self.paths.kind(owner) != PathKind::Item {
                return None;
            }
            (anchor(DefId::from_raw(owner.raw()))?, true)
        };
        let (target, a) = at;
        Some(Declared {
            file: self.table.modules[target].file.idx(),
            anchor: [a.decl, a.member, a.tok, a.count],
            field,
        })
    }

    /// Where `d` is declared: its name in its declaration's header, as
    /// `(file, lo, hi)`. A public item's place is in its unit's interface;
    /// a private one's in its module's lowering, which no interface keeps.
    /// Cost: one hash lookup, or one lowering of the declaring module for a
    /// private item, then a pass over the header's tokens.
    fn declared_at(&self, d: DefId) -> Option<(usize, u32, u32)> {
        // A field or a variant has no place of its own: it is in its
        // type's source, a variant's field below its variant.
        let mut below = Vec::new();
        let (m, lo, hi) = if let Some(found) = self.declaration_span(d) {
            found
        } else {
            let mut at = hd_base::PathId::from_raw(d.raw());
            let owner = loop {
                let parent = self.paths.parent(at);
                parent.get()?;
                below.push(self.paths.segment(at).to_owned());
                match self.paths.kind(parent) {
                    PathKind::Item => break parent,
                    PathKind::Variant => at = parent,
                    _ => return None,
                }
            };
            below.reverse();
            let (m, lo, _) = self.declaration_span(DefId::from_raw(owner.raw()))?;
            let src = self.src(m);
            let whole = src
                .parse
                .tree
                .root()
                .children()
                .map(|n| src.span(n))
                .find(|s| s.lo <= lo && lo < s.hi)?;
            (m, lo, whole.hi)
        };
        let file = self.table.modules[m].file.idx();
        // The declared name within the header, else the whole header.
        let src = self.src(m);
        let tokens = &src.parse.tokens;
        if below.is_empty() {
            below.push(self.names().display_name(d).to_owned());
        }
        // Each name below the type in turn: a variant, then its field.
        let mut first = tokens.start.partition_point(|&s| s < lo);
        let mut named = None;
        for name in &below {
            named = (first..tokens.start.len())
                .take_while(|&t| tokens.start[t] < hi)
                .find(|&t| {
                    tokens.kind[t] == TokenKind::Ident
                        && src
                            .text
                            .get(tokens.start[t] as usize..tokens.end[t] as usize)
                            == Some(name.as_str())
                });
            let Some(t) = named else { break };
            first = t + 1;
        }
        Some(match named {
            Some(t) => (file, tokens.start[t], tokens.end[t]),
            None => (file, lo, hi),
        })
    }

    /// The module and span of `d`'s declaration header, from its unit's
    /// interface or, for a private item, its module's lowering.
    fn declaration_span(&self, d: DefId) -> Option<(usize, u32, u32)> {
        let found = self.item_span(d, 0);
        if found.hi > found.lo {
            let m = self
                .table
                .modules
                .iter()
                .position(|x| x.file == found.file)?;
            return Some((m, found.lo, found.hi));
        }
        let m = self.item_module(d)?.idx();
        let lowered = self.lower_module(m, &mut hd_diag::DiagBuf::default())?;
        let (_, _, anchor) = lowered
            .anchors
            .iter()
            .find(|&&(def, slot, _)| def == d && slot == 0)?;
        let span = hd_iface::anchor::resolve(&self.src(m), anchor)?;
        Some((m, span.lo, span.hi))
    }

    /// Whether `d` is a member of a type, trait or impl, not a top-level
    /// item.
    /// An item's name below its module as documentation pages name it:
    /// `Path` for an item, `Path.points` for a field or variant, and a
    /// method under its owner, the trait of a trait method or of a trait
    /// implementation, else the implemented type (`Path.first_ref`).
    fn member_path(&self, d: DefId) -> String {
        let at = hd_base::PathId::from_raw(d.raw());
        let name = self.paths.segment(at);
        let parent = self.paths.parent(at);
        match self.paths.kind(parent) {
            PathKind::Item => format!("{}.{name}", self.paths.segment(parent)),
            PathKind::Impl => {
                // The compiler spells an implementation `impl[T] Trait for
                // Type` or `impl[T] Type`; the owner is the head's first
                // type, without its arguments.
                let head = self.paths.segment(parent);
                let mut rest = head.trim_start_matches("impl");
                if rest.starts_with('[') {
                    let mut depth = 0usize;
                    // Only brackets nest; every other character keeps the depth.
                    let close = rest.char_indices().find_map(|(i, c)| {
                        if c == '[' {
                            depth += 1;
                        } else if c == ']' {
                            depth = depth.saturating_sub(1);
                        }
                        (depth == 0).then_some(i)
                    });
                    rest = close.map_or("", |i| &rest[i + 1..]);
                }
                let owner = rest
                    .trim_start()
                    .trim_start_matches('&')
                    .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .find(|w| !w.is_empty() && w != &"mut")
                    .unwrap_or_default();
                format!("{owner}.{name}")
            }
            _ => name.to_owned(),
        }
    }

    fn is_member(&self, d: DefId) -> bool {
        self.paths.kind(hd_base::PathId::from_raw(d.raw())) == PathKind::Member
    }

    /// The name as module `m`'s scope binds it: a type, a `use`d item or
    /// module, or one of the module's own items.
    fn reference_in_scope(&self, m: usize, name: &str) -> Option<Hit> {
        let names = self.names();
        let scope = self
            .lower_module(m, &mut hd_diag::DiagBuf::default())?
            .scope
            .named(&names);
        let (_, bound) = scope.into_iter().find(|(n, _)| n == name)?;
        match bound {
            hd_iface::Named::Item { module, name } => {
                let d = names.item(&module, &name);
                (d != DefId::NONE).then_some(Hit {
                    kind: Kind::Item,
                    ty: None,
                    def: Some(d),
                    declaration: None,
                })
            }
            hd_iface::Named::Module(path) => {
                let file = self
                    .table
                    .modules
                    .iter()
                    .find(|x| x.path == path)?
                    .file
                    .idx();
                Some(Hit {
                    kind: Kind::Module,
                    ty: None,
                    def: None,
                    declaration: Some((file, 0, 0)),
                })
            }
        }
    }
}

/// Whether syntax of kind `k` is a pattern.
fn is_pattern(k: hd_syntax::SyntaxKind) -> bool {
    use hd_syntax::SyntaxKind as S;
    matches!(
        k,
        S::WildcardPattern
            | S::BindingPattern
            | S::LiteralPattern
            | S::VariantPattern
            | S::DataPattern
            | S::TuplePattern
            | S::SpreadPattern
            | S::RangePattern
    )
}

/// The token naming the variant an expression builds: `Red` of `.Red`
/// and of `Color.Red`, `Green` of `Color.Green(2)`.
fn variant_token(src: &hd_iface::Src<'_>, n: hd_syntax::NodeRef<'_>) -> Option<(u32, u32)> {
    use hd_syntax::SyntaxKind as S;
    let n = match n.kind() {
        S::CallExpr => n.children().next()?,
        _ => n,
    };
    if !matches!(
        n.kind(),
        S::VariantExpr | S::FieldExpr | S::PathExpr | S::NameExpr
    ) {
        return None;
    }
    let t = n.last_token();
    matches!(src.tkind(t), Some(TokenKind::Ident | TokenKind::RawIdent)).then(|| {
        let at = src.token_span(t);
        (at.lo, at.hi)
    })
}
