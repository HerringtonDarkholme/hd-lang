//! Optional checked facts for tools: only what needs checker state. Names,
//! spans and written forms are read from syntax by the consumer (the linter,
//! `selfhost/src/lint`), and no diagnostic or policy lives here.

use hd_base::wire::Reader;
use hd_base::{DefId, LocalId, NodeIdx};
use hd_syntax::{NodeRef, SyntaxKind};
use hd_types::Prim;

/// One ordering comparison: its binary node and each operand's checked
/// primitive type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comparison {
    pub node: NodeIdx,
    pub left: Option<Prim>,
    pub right: Option<Prim>,
}

/// One source binding after body checking has recorded every read and capture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub body: DefId,
    pub local: LocalId,
    /// The syntax the binding was declared by.
    pub node: NodeIdx,
    /// The syntax whose first identifier is the binding's name: `node`, or
    /// a recursive closure's binding pattern.
    pub name: NodeIdx,
    pub read: bool,
    /// The binding used ordinary `:=` or `let` for a value that implements a
    /// disposal protocol, and no `using` or `using!` registration owns the
    /// value: the binding takes it from a registered local, or passes it on
    /// to a registration (`crate::moves::cleanup`).
    pub unbound_disposable: bool,
    pub mutability: Option<Mutability>,
}

/// Checked properties of a written `let mut` binding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mutability {
    pub primitive: bool,
    pub address_taken: bool,
    /// The binding's pattern, where `mut` is written.
    pub pattern: NodeIdx,
}

/// The resolved payload layout of an enum pattern: the variant's field
/// names and, per field position, the sub-pattern written for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VariantPattern {
    pub node: NodeIdx,
    pub variant: String,
    pub fields: Vec<String>,
    pub subs: Vec<Option<NodeIdx>>,
}

/// A checked change to a `mut` parameter or `mut self` copy, or to a
/// pattern binding's copy below a reference (`ref.match.copy`). The
/// consumer groups the changes by the statement of `body` they sit in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParameterWrite {
    /// The block whose statements see the copy: the function body, or a
    /// binding's arm or enclosing block.
    pub body: NodeIdx,
    /// The `Parameter` node of the changed parameter, or the binding's
    /// pattern node.
    pub parameter: NodeIdx,
    /// The syntax recorded as the change itself.
    pub write: NodeIdx,
}

/// An implicit expression statement; explicit `_ := ...` is not a discard
/// here. Its call shape is read from syntax by the consumer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscardedExpression {
    pub node: NodeIdx,
    /// A non-final, non-void statement whose checked operations have no effect.
    pub effect_free: bool,
    /// The expression's rows before the final rooting/reordering step.
    pub(crate) rows: std::ops::Range<usize>,
    /// The concrete item selected by checking, when the call has one.
    pub selected: Option<DefId>,
    /// Declaration identity, including qualified calls and type arguments.
    pub prelude_debug: bool,
    /// The discarded value implements a disposal protocol.
    pub unbound_disposable: bool,
    /// For a `std.format.debug` call by a bare name: whether the bare names
    /// `debug` and `dbg` resolve to their std.format declarations here.
    /// Otherwise both are false.
    pub standard_debug: bool,
    pub standard_dbg: bool,
}

/// A member a completion offers after `.` (`hd lsp`): a field the
/// receiver's type declares and the checking module sees, or a method a
/// receiver of that type may call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    pub method: bool,
    pub deprecated: bool,
    /// A field's type, as diagnostics print it; empty for a method.
    pub detail: String,
    /// The field, or the method a call on the receiver resolves to: an
    /// inherent method, else its trait's declaration of it.
    pub def: Option<hd_base::DefId>,
}

/// Ephemeral observations requested by tooling, never cached with checked bodies.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceFacts {
    /// A completion's receiver: the expression before the `.` whose
    /// [`Self::members`] the checker records when it types it.
    pub probe: Option<NodeIdx>,
    /// The members of the probed receiver's type.
    pub members: Vec<Member>,
    /// Keep the facts of a body with errors too, as a completion reads
    /// code being written; a lint reads only bodies without errors.
    pub with_errors: bool,
    pub comparisons: Vec<Comparison>,
    pub bindings: Vec<Binding>,
    pub patterns: Vec<VariantPattern>,
    /// The statements after a diverging one in their suite, before dead
    /// code can be lowered away.
    pub unreachable: Vec<NodeIdx>,
    pub parameter_writes: Vec<ParameterWrite>,
    pub discarded: Vec<DiscardedExpression>,
    /// The calls, by name, of a step function or `step_do!` written in a
    /// step's own body (`cli.lint.nested-step`).
    pub nested_steps: Vec<NodeIdx>,
    /// Written targets carrying a lifecycle mark, or all targets for references.
    pub uses: Vec<hd_iface::facts::WrittenUse>,
    /// Only a references index needs unmarked names too.
    pub all_uses: bool,
}

/// The lengths of each fact column at a trial's start.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FactsMark([usize; 8]);

impl SourceFacts {
    /// cost: one row prefix and constant work per observation, O(N + F),
    /// even when nested statements' row ranges overlap. Analysis only.
    pub(crate) fn settle_discarded_effects(&mut self, body: &hd_tir::Body) {
        use hd_tir::ir::Tag;
        if self.discarded.is_empty() {
            return;
        }
        let mut effects = Vec::with_capacity(body.len() + 1);
        let mut count = 0;
        effects.push(count);
        for &tag in &body.tags {
            let pure = tag.writes_nothing()
                || matches!(
                    tag,
                    Tag::Read
                        | Tag::Ref
                        | Tag::Coerce
                        | Tag::ItemRef
                        | Tag::NewStruct
                        | Tag::CopyStruct
                        | Tag::NewVariant
                        | Tag::NewTuple
                        | Tag::Block
                        | Tag::Scope
                );
            count += usize::from(!pure);
            effects.push(count);
        }
        for fact in &mut self.discarded {
            fact.effect_free &= effects
                .get(fact.rows.start)
                .zip(effects.get(fact.rows.end))
                .is_some_and(|(lo, hi)| lo == hi);
        }
    }

    /// The facts that a ported check stage gave of the module of `file`
    /// (`selfhost/src/check/facts_wire.hd`), their definitions rows of
    /// `tables`, or `None` when they do not read. Cost: the facts.
    #[must_use]
    pub fn read(
        bytes: &[u8],
        tables: &hd_types::wire::Tables,
        syms: &hd_intern::ShardedInterner,
        file: hd_base::FileId,
    ) -> Option<Self> {
        let mut r = Reader::new(bytes);
        let mut out = Self::default();
        let node = |r: &mut Reader<'_>| NodeIdx::from_raw(r.u32());
        let bit = |of: u8, k: u8| of >> k & 1 != 0;
        for _ in 0..r.count() {
            out.comparisons.push(Comparison {
                node: node(&mut r),
                left: primitive(r.u8())?,
                right: primitive(r.u8())?,
            });
        }
        for _ in 0..r.count() {
            let body = tables.def(r.u32())?;
            let local = LocalId::from_raw(r.u32());
            let (at, name, of) = (node(&mut r), node(&mut r), r.u8());
            out.bindings.push(Binding {
                body,
                local,
                node: at,
                name,
                read: bit(of, 0),
                unbound_disposable: bit(of, 1),
                mutability: bit(of, 2).then(|| Mutability {
                    primitive: bit(of, 3),
                    address_taken: bit(of, 4),
                    pattern: node(&mut r),
                }),
            });
        }
        for _ in 0..r.count() {
            let mut pattern = VariantPattern {
                node: node(&mut r),
                variant: r.str().to_owned(),
                fields: Vec::new(),
                subs: Vec::new(),
            };
            for _ in 0..r.count() {
                pattern.fields.push(r.str().to_owned());
                pattern
                    .subs
                    .push(Some(node(&mut r)).filter(|n| *n != NodeIdx::NONE));
            }
            out.patterns.push(pattern);
        }
        for _ in 0..r.count() {
            out.unreachable.push(node(&mut r));
        }
        for _ in 0..r.count() {
            out.parameter_writes.push(ParameterWrite {
                body: node(&mut r),
                parameter: node(&mut r),
                write: node(&mut r),
            });
        }
        for _ in 0..r.count() {
            let (at, selected, of) = (node(&mut r), r.u32(), r.u8());
            out.discarded.push(DiscardedExpression {
                node: at,
                effect_free: bit(of, 0),
                rows: 0..0,
                selected: match selected {
                    u32::MAX => None,
                    row => Some(tables.def(row)?),
                },
                prelude_debug: bit(of, 1),
                unbound_disposable: bit(of, 2),
                standard_debug: bit(of, 3),
                standard_dbg: bit(of, 4),
            });
        }
        for _ in 0..r.count() {
            out.nested_steps.push(node(&mut r));
        }
        for _ in 0..r.count() {
            let (owner, def) = (tables.def(r.u32())?, tables.def(r.u32())?);
            let member = (0..r.count()).map(|_| syms.intern(r.str())).collect();
            let (lo, hi) = (r.u32(), r.u32());
            out.uses.push(hd_iface::facts::WrittenUse {
                owner,
                def,
                member,
                span: hd_base::Span { file, lo, hi },
            });
        }
        for _ in 0..r.count() {
            let (name, of) = (r.str().to_owned(), r.u8());
            out.members.push(Member {
                name,
                method: bit(of, 0),
                deprecated: bit(of, 1),
                detail: r.str().to_owned(),
                def: Some(tables.def(r.u32())?),
            });
        }
        // The names of locals, which no reader here takes.
        for _ in 0..r.count() {
            let _ = (r.u32(), r.u32(), r.u32(), r.str());
        }
        (r.ok() && r.at_end()).then_some(out)
    }

    pub(crate) const fn mark(&self) -> FactsMark {
        FactsMark([
            self.comparisons.len(),
            self.bindings.len(),
            self.patterns.len(),
            self.unreachable.len(),
            self.parameter_writes.len(),
            self.discarded.len(),
            self.nested_steps.len(),
            self.uses.len(),
        ])
    }

    /// Drops the facts a failed trial recorded after `mark`.
    pub(crate) fn truncate(&mut self, FactsMark(mark): FactsMark) {
        self.comparisons.truncate(mark[0]);
        self.bindings.truncate(mark[1]);
        self.patterns.truncate(mark[2]);
        self.unreachable.truncate(mark[3]);
        self.parameter_writes.truncate(mark[4]);
        self.discarded.truncate(mark[5]);
        self.nested_steps.truncate(mark[6]);
        self.uses.truncate(mark[7]);
    }

    pub fn extend(&mut self, other: Self) {
        self.members.extend(other.members);
        self.comparisons.extend(other.comparisons);
        self.bindings.extend(other.bindings);
        self.patterns.extend(other.patterns);
        self.unreachable.extend(other.unreachable);
        self.parameter_writes.extend(other.parameter_writes);
        self.discarded.extend(other.discarded);
        self.nested_steps.extend(other.nested_steps);
        self.uses.extend(other.uses);
    }
}

/// The operand type that the byte `b` stands for: `None` for no byte of one.
#[expect(
    clippy::option_option,
    reason = "a byte may be torn, or say no primitive"
)]
fn primitive(b: u8) -> Option<Option<Prim>> {
    match b {
        0xFF => Some(None),
        b => Prim::ALL.get(usize::from(b)).copied().map(Some),
    }
}

impl crate::body::Ck<'_, '_> {
    /// Records the written name at `span` of `def`, or of its member
    /// `member`, when a tool asked for facts and that target carries a
    /// lifecycle mark (`cli.lint.deprecated`), or for every target while indexing
    /// references. A derive instance's template records its names.
    /// Cost: a flag per written name. Only a selective collector looks
    /// up the item's marks. Each member path has at most two components.
    pub(crate) fn note_use_at(&mut self, def: DefId, member: &[&str], span: hd_base::Span) {
        let Some(facts) = &self.cx.source_facts else {
            return;
        };
        if self.b.body().kind == hd_tir::ir::BodyKind::DeriveInstance {
            return;
        }
        let all = facts.borrow().all_uses;
        let syms = &self.cx.names.syms;
        let member: Vec<_> = member.iter().map(|m| syms.intern(m)).collect();
        if all || self.cx.lookup.marks_of(def).any(|m| m.member == member) {
            let owner = self.b.body().item;
            self.spec
                .tool_facts_mut()
                .uses
                .push(hd_iface::facts::WrittenUse {
                    owner,
                    def,
                    member,
                    span,
                });
        }
    }

    /// [`Self::note_use_at`] at the name `n` writes: a call's or a type
    /// argument list's callee, then its last token, as in `f`, `m.f`,
    /// `T::f::[i32]` and `Point(1, 2)`. A qualified name uses each module
    /// it goes through too ([`Self::note_modules`]).
    pub(crate) fn note_use(&mut self, def: DefId, member: &[&str], n: NodeRef<'_>) {
        if self.cx.source_facts.is_none() {
            return;
        }
        let mut name = n;
        while matches!(
            name.kind(),
            SyntaxKind::CallExpr | SyntaxKind::TrailingCallExpr | SyntaxKind::TypeArgsExpr
        ) && let Some(callee) = name.children().next()
        {
            name = callee;
        }
        let src = &self.cx.src;
        let idents: Vec<_> = src
            .tokens(name)
            .filter(|&t| src.tkind(t) == Some(hd_syntax::TokenKind::Ident))
            .collect();
        if let [before @ .., _] = idents.as_slice() {
            self.note_modules(before);
        }
        let span = self.cx.src.token_span(self.cx.src.last(name));
        self.note_use_at(def, member, span);
    }

    /// The modules that the leading names `before` of a qualified name go
    /// through, each used at its last name (`cli.lint.deprecated.module`):
    /// the first name when it names a module, not a local, then each
    /// module below it. Cost: one scope lookup, then one path per name.
    pub(crate) fn note_modules(&mut self, before: &[hd_base::TokenIdx]) {
        let src = self.cx.src;
        let Some((&first, below)) = before.split_first() else {
            return;
        };
        let text = src.text(first);
        if self.find_local(self.cx.names.syms.intern(text)).is_some() {
            return;
        }
        let Some(crate::ty::Named::Module(m)) = self.scope_name(text) else {
            return;
        };
        let Some(module) = self.cx.scope_at(self.at).modules.get(m as usize) else {
            return;
        };
        let mut module = module.clone();
        let names = self.cx.names;
        let at = DefId::from_raw(names.module(&module).raw());
        self.note_use_at(at, &[], src.token_span(first));
        for &token in below {
            module.push('.');
            module.push_str(src.text(token));
            let at = DefId::from_raw(names.module(&module).raw());
            self.note_use_at(at, &[], src.token_span(token));
        }
    }

    /// [`Self::note_member_at`] at the last token of `n` spelled as the
    /// member's last name.
    pub(crate) fn note_member_use(&mut self, t: hd_types::Ty, member: &[&str], n: NodeRef<'_>) {
        if self.cx.source_facts.is_none() {
            return;
        }
        let src = &self.cx.src;
        let last = member.last().copied().unwrap_or_default();
        if let Some(token) = src.tokens(n).filter(|&t| src.text(t) == last).last() {
            self.note_member_at(t, member, src.token_span(token));
        }
    }

    /// [`Self::note_use_at`] for the member `member` of the declared type
    /// of `t`.
    pub(crate) fn note_member_at(&mut self, t: hd_types::Ty, member: &[&str], span: hd_base::Span) {
        if self.cx.source_facts.is_none() {
            return;
        }
        if let Some((def, _)) = self.pool().adt(self.resolved(t)) {
            self.note_use_at(def, member, span);
        }
    }
}
