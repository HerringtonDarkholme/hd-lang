//! Optional checked facts for tools: only what needs checker state. Names,
//! spans and written forms are read from syntax by the consumer (the linter,
//! `selfhost/src/lint`), and no diagnostic or policy lives here.

use hd_base::wire::Reader;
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
    /// to a registration (`selfhost/src/check/cleanup.hd`).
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
    pub def: hd_base::DefId,
}

/// A written name of a local, where a body declares or uses it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mention {
    /// The syntax whose first identifier is the name.
    pub node: NodeIdx,
    /// Its index among the body's locals.
    pub local: LocalId,
    /// The syntax that declared it.
    pub declared: NodeIdx,
    /// Its type, as diagnostics print it.
    pub ty: String,
}

/// Ephemeral observations requested by tooling, never cached with checked bodies.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceFacts {
    /// The members of the value that a completion asks about.
    pub members: Vec<Member>,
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
    /// The names of locals, which only a query asks for.
    pub mentions: Vec<Mention>,
}

impl SourceFacts {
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
                def: tables.def(r.u32())?,
            });
        }
        for _ in 0..r.count() {
            out.mentions.push(Mention {
                node: node(&mut r),
                local: LocalId::from_raw(r.u32()),
                declared: node(&mut r),
                ty: r.str().to_owned(),
            });
        }
        // The names of locals, which no reader here takes.
        for _ in 0..r.count() {
            let _ = (r.u32(), r.u32(), r.u32(), r.str());
        }
        (r.ok() && r.at_end()).then_some(out)
    }

    pub fn extend(&mut self, other: Self) {
        self.members.extend(other.members);
        self.mentions.extend(other.mentions);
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
