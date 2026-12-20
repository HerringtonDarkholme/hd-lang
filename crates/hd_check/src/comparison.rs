//! Optional checked facts for tools: only what needs checker state. Names,
//! spans and written forms are read from syntax by the consumer (`hd_lint`'s
//! checked view), and no diagnostic or policy lives here.

use hd_base::{DefId, LocalId, NodeIdx};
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
    /// A field's type, as diagnostics print it; empty for a method.
    pub detail: String,
    /// The field, or the method a call on the receiver resolves to: an
    /// inherent method, else its trait's declaration of it.
    pub def: Option<hd_base::DefId>,
}

/// Ephemeral observations requested by tooling, never cached with checked bodies.
#[derive(Clone, Debug, Default)]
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
}

/// The lengths of each fact column at a trial's start.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FactsMark([usize; 7]);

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

    pub(crate) const fn mark(&self) -> FactsMark {
        FactsMark([
            self.comparisons.len(),
            self.bindings.len(),
            self.patterns.len(),
            self.unreachable.len(),
            self.parameter_writes.len(),
            self.discarded.len(),
            self.nested_steps.len(),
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
    }
}
