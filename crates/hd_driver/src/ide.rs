//! What a name at a source offset refers to, for an editor's hover and
//! go-to-definition (`hd_lsp`, issue #3265). The run answers it while it
//! still holds its interners ([`Packages::query`]): the queried module's
//! checked bodies name the local, item, method or field each expression
//! reads, and its scope names what a type or `use` path does. Nothing is
//! checked again; the queried module reads its whole `check` entry instead
//! of the compact row a warm check takes.
//!
//! [`Packages::query`]: crate::Packages::query

use hd_base::SliceSort as _;
use hd_base::{DefId, NodeIdx};
use hd_intern::PathKind;
use hd_resolve::show_ty_full;
use hd_syntax::TokenKind;
use hd_tir::ir::{Callee, PlaceRoot, Proj};
use hd_types::Ty;

use crate::{Run, body_index};

/// A position to resolve: byte `offset` of the package-relative `file`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    pub file: String,
    pub offset: u32,
    /// Ask for the names that may be written at the offset
    /// ([`crate::Output::completion`]) instead of what the name there
    /// refers to. The queried module is checked again, with the
    /// receiver of a `.` before the offset probed.
    pub completion: bool,
}

/// A name a completion offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub name: String,
    pub kind: Kind,
    /// A field's type; `None` for the rest.
    pub detail: Option<String>,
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
    /// A declared item's module path and its declared name.
    pub item: Option<(String, String)>,
    /// Where it is declared: an output file index and the declaration's
    /// byte span; `None` for a built-in with no source.
    pub declaration: Option<(usize, u32, u32)>,
}

/// What one place in the queried module names, before it is shown.
struct Hit {
    kind: Kind,
    ty: Option<Ty>,
    def: Option<DefId>,
    /// A local's declaration, by output file and span; an item's comes
    /// from its interface's anchors.
    declaration: Option<(usize, u32, u32)>,
}

impl Run<'_> {
    /// Whether module `m` is checked again for a completion query, with
    /// its facts kept: the queried module, when the query is one.
    pub(crate) fn probing(&self, m: usize) -> bool {
        self.query.as_ref().is_some_and(|q| q.completion) && self.queried(m)
    }

    /// The receiver node the checker probes in module `m`, for a
    /// completion after `.`.
    pub(crate) fn probe_node(&self, m: usize) -> Option<NodeIdx> {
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
        let q = self.query.as_ref().filter(|q| q.completion)?;
        let m = (0..self.table.modules.len()).find(|&m| self.queried(m))?;
        let names = self.names();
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
                        let scope = self
                            .lower_module(m, &mut hd_diag::DiagBuf::default())?
                            .scope
                            .named(&names);
                        scope.into_iter().find_map(|(n, b)| match b {
                            hd_resolve::Named::Module(path) if n == text => Some(path),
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
                        })
                        .collect(),
                }
            }
            Context::Scope => self.scope_names(m, q.offset),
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
        paths
            .iter()
            .filter_map(|p| {
                let rest = p.strip_prefix(lead.as_str())?;
                let next = rest.split('.').next()?;
                (!next.is_empty()).then(|| Candidate {
                    name: next.to_owned(),
                    kind: Kind::Module,
                    detail: None,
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
                    })
                    .collect()
            })
    }

    /// The names in scope at `offset` of module `m`: the module's items,
    /// its `use` names and the prelude, and the locals whose binding
    /// comes before the offset in a block that holds it.
    fn scope_names(&self, m: usize, offset: u32) -> Vec<Candidate> {
        let names = self.names();
        let mut out: Vec<Candidate> = self
            .lower_module(m, &mut hd_diag::DiagBuf::default())
            .map_or_default(|lowered| {
                lowered
                    .scope
                    .named(&names)
                    .into_iter()
                    .map(|(name, bound)| Candidate {
                        name,
                        kind: match bound {
                            hd_resolve::Named::Item { .. } => Kind::Item,
                            hd_resolve::Named::Module(_) => Kind::Module,
                        },
                        detail: None,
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
                            hd_resolve::Named::Item { .. } => Kind::Item,
                            hd_resolve::Named::Module(_) => Kind::Module,
                        },
                        detail: None,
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
            self.table.files.get(file.idx()) == Some(&q.file)
        })
    }

    /// Answers the run's query. Cost: one decode of the queried module's
    /// bodies from its `check` entry and a pass over their instructions,
    /// or one resolution of its scope when no body reads the name; nothing
    /// for a run with no query.
    pub(crate) fn reference(&self) -> Option<Reference> {
        let q = self.query.as_ref().filter(|q| !q.completion)?;
        let m = (0..self.table.modules.len()).find(|&m| self.queried(m))?;
        let src = self.src(m);
        let tokens = &src.parse.tokens;
        // The identifier the offset is in, or just after.
        let t = tokens
            .start
            .partition_point(|&s| s <= q.offset)
            .checked_sub(1)?;
        let t = [t, t.wrapping_sub(1)].into_iter().find(|&t| {
            tokens.kind.get(t) == Some(&TokenKind::Ident) && q.offset <= tokens.end[t]
        })?;
        let (lo, hi) = (tokens.start[t], tokens.end[t]);
        let name = src.text.get(lo as usize..hi as usize)?.to_owned();
        let hit = self
            .reference_in_bodies(m, (lo, hi), &name)
            .or_else(|| self.reference_in_scope(m, &name))?;
        let names = self.names();
        let item = hit
            .def
            .map(|d| (names.module_of(d), names.display_name(d).to_owned()));
        let declaration = hit.declaration.or_else(|| self.declared_at(hit.def?));
        Some(Reference {
            name,
            span: (lo, hi),
            kind: hit.kind,
            ty: hit.ty.map(|t| show_ty_full(&names, t)),
            item,
            declaration,
        })
    }

    /// The name at `(lo, hi)` as module `m`'s checked bodies read it: the
    /// innermost instruction over it that names a local, item, method or
    /// field, or the binding that declares a local there.
    fn reference_in_bodies(&self, m: usize, (lo, hi): (u32, u32), name: &str) -> Option<Hit> {
        let entry = self.check[m].get()?.as_ref()?.entry.clone()?;
        let src = self.src(m);
        let names = self.names();
        let span_of = |node: NodeIdx| {
            (node != NodeIdx::NONE && node.idx() < src.parse.tree.len()).then(|| {
                let s = src.span(src.parse.tree.node(node));
                (s.lo, s.hi)
            })
        };
        let covers = |(a, b): (u32, u32)| a <= lo && hi <= b;
        // The innermost: the narrowest node over the name.
        let mut best: Option<(u32, Hit)> = None;
        let mut offer = |width: u32, hit: Hit| {
            if best.as_ref().is_none_or(|(w, _)| width < *w) {
                best = Some((width, hit));
            }
        };
        let last = |d: DefId| names.display_name(d).rsplit('.').next() == Some(name);
        for (_, at) in body_index(&entry)? {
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
                ty: body.local_ty.get(l).copied(),
                def: None,
                declaration: Some((m, decl.0, decl.1)),
            };
            for l in 0..body.local_syn.len() {
                if let Some(decl) = local(l).filter(|&d| covers(d)) {
                    offer(decl.1 - decl.0, local_hit(l, decl));
                }
            }
            for i in 0..body.len() {
                let Some(node) = body
                    .syn
                    .get(i)
                    .and_then(|&n| span_of(n))
                    .filter(|&s| covers(s))
                else {
                    continue;
                };
                let width = node.1 - node.0;
                let item = |def: DefId, ty: Option<Ty>| Hit {
                    kind: if self.is_member(def) {
                        Kind::Method
                    } else {
                        Kind::Item
                    },
                    ty,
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
                        offer(width, item(def, None));
                    }
                    continue;
                }
                let ty = body.ty.get(i).copied();
                if let Some(d) = body.global_read(i) {
                    if last(d) {
                        offer(width, item(d, ty));
                    }
                    continue;
                }
                if body.tags[i] == hd_tir::Tag::ItemRef {
                    if let Some(&d) = body.record(body.data[i][1]).first()
                        && last(DefId::from_raw(d))
                    {
                        offer(width, item(DefId::from_raw(d), ty));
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
                    && node.0 == lo
                    && let Some(decl) = local(l.idx())
                {
                    offer(width, local_hit(l.idx(), decl));
                    continue;
                }
                if let Some(Proj::Field(_)) = place.proj.last()
                    && node.1 == hi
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
                        width,
                        Hit {
                            kind: Kind::Field,
                            ty,
                            def,
                            declaration: None,
                        },
                    );
                }
            }
        }
        best.map(|(_, hit)| hit)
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

    /// Where `d` is declared: its name in its declaration's header, as
    /// `(file, lo, hi)`. A public item's place is in its unit's interface;
    /// a private one's in its module's lowering, which no interface keeps.
    /// Cost: one hash lookup, or one lowering of the declaring module for a
    /// private item, then a pass over the header's tokens.
    fn declared_at(&self, d: DefId) -> Option<(usize, u32, u32)> {
        // A field has no place of its own: it is in its type's source.
        let (m, lo, hi) = if let Some(found) = self.declaration_span(d) {
            found
        } else {
            let owner = self.paths.parent(hd_base::PathId::from_raw(d.raw()));
            if owner.get().is_none() || self.paths.kind(owner) != PathKind::Item {
                return None;
            }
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
        let name = self.names().display_name(d).to_owned();
        let first = tokens.start.partition_point(|&s| s < lo);
        let named = (first..tokens.start.len())
            .take_while(|&t| tokens.start[t] < hi)
            .find(|&t| {
                tokens.kind[t] == TokenKind::Ident
                    && src
                        .text
                        .get(tokens.start[t] as usize..tokens.end[t] as usize)
                        == Some(name.as_str())
            });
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
        let span = hd_resolve::anchor::resolve(&self.src(m), anchor)?;
        Some((m, span.lo, span.hi))
    }

    /// Whether `d` is a member of a type, trait or impl, not a top-level
    /// item.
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
            hd_resolve::Named::Item { module, name } => {
                let d = names.item(&module, &name);
                (d != DefId::NONE).then_some(Hit {
                    kind: Kind::Item,
                    ty: None,
                    def: Some(d),
                    declaration: None,
                })
            }
            hd_resolve::Named::Module(path) => {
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
