//! Step functions (`annot.step.*`): the body of a function or method with
//! an `@step` line is checked as the call `step_do!(NAME): BODY` of
//! `std.durable.step_do`, so the body is a trailing block for its `Wire`
//! crossing parameter (`fn.trailing.closure`, `fn.crossing.lift`). The
//! parameters are that closure's captures and the result its value, so
//! the crossing rules check both with their own diagnostics, and every
//! call of the function, through a function value or `&dyn` too, runs the
//! step: the definition changed, not its calls. Swift's property wrappers
//! and Kotlin's `suspend` lowering rewrite a definition the same way;
//! `hd_resolve` has no body IR, so it marks the function
//! (`CallAttrs::step`) and the rewrite happens where bodies are built.

use hd_base::{DefId, StageResult};
use hd_diag::Code;
use hd_resolve::{ItemData, Src};
use hd_syntax::{NodeRef, SyntaxKind, TokenKind};
use hd_tir::ir::Ref;
use hd_types::solver::TraitRef;
use hd_types::{AdtId, Ty, TyData, TyList};

use crate::body::{Ck, ExpectPosition, PendingGoal, Waiting};
use crate::call::Args;

impl Ck<'_, '_> {
    /// The body `body` of the step function `def`, declared by `node`,
    /// checked as `step_do!(NAME): BODY` against the result `want`
    /// (`annot.step.body`). The call is reported at the `@step` line, and
    /// its name argument is the constant [`Self::step_name`], given as an
    /// already evaluated argument at that line. Cost: one call check.
    pub(crate) fn step_body(
        &mut self,
        def: DefId,
        node: NodeRef<'_>,
        body: NodeRef<'_>,
        want: Option<Ty>,
    ) -> StageResult<(Option<Ref>, Ty)> {
        let known = self.cx.names.known;
        let line = node
            .children()
            .filter(|c| c.kind() == SyntaxKind::Decorator)
            .find(|d| crate::facts::decorator_def(self.cx, *d) == Some(known.step));
        // ruled out: hd_resolve marks a step function only for an `@step`
        // line it resolved to `std.durable.step`, whose module declares
        // `step_do`, so both are in the program.
        let (Some(line), Some(step_do)) = (line, self.cx.lookup.item(known.step_do)) else {
            return self.block_value(body, want);
        };
        self.step_params_wire(node);
        let name = self.step_name(def);
        let name = self.b.const_str(&name);
        let mut args = Args::empty();
        args.positional.push(line);
        args.trailing = Some(body);
        let saved = self.pipe_arg.replace((line.index(), (name, Ty::STRING)));
        let outer = self.step_block.replace(body.index());
        // `T` is the function's result, so the body's `return` and `?`
        // and its contextual literals see it, as they would unwritten.
        let explicit: Vec<Ty> = want.into_iter().collect();
        let called = self.call_item(step_do, &explicit, &args, line, true, want);
        self.step_block = outer;
        self.pipe_arg = saved;
        let (r, t) = called?;
        Ok(match want {
            Some(w) => (
                Some(self.coerce(r, t, w, line, "result", ExpectPosition::General)),
                w,
            ),
            None => (Some(r), t),
        })
    }

    /// Whether a call of `def` starts a step: `step_do!` or a step
    /// function (`std-durable.step.call`).
    pub(crate) fn starts_step(&self, def: DefId) -> bool {
        def == self.cx.names.known.step_do
            || self
                .cx
                .lookup
                .item(def)
                .and_then(hd_resolve::Item::call)
                .is_some_and(|c| c.step)
    }

    /// `annot.step.wire`: each parameter of the step function `node`, its
    /// receiver included, is `Wire`, used or not, since the step's frame
    /// may carry it. Each is a bound goal on the parameter's type, reported
    /// at the parameter. Cost: one goal per parameter.
    fn step_params_wire(&mut self, node: NodeRef<'_>) {
        let wire = self.cx.names.known.wire;
        let params = Src::child(node, SyntaxKind::ParameterList);
        for p in params.into_iter().flat_map(NodeRef::children) {
            if p.kind() != SyntaxKind::Parameter {
                continue;
            }
            let toks = &self.cx.src.parse.tokens;
            let name = if p.direct_token(toks, TokenKind::KwSelfValue).is_some() {
                "self"
            } else {
                match p.name(toks) {
                    Some(t) => self.cx.src.text(t),
                    None => continue,
                }
            };
            let name = self.cx.names.syms.intern(name);
            let Some(&l) = self.scopes.base().get(&name) else {
                continue;
            };
            let tref = TraitRef {
                trait_: wire,
                self_ty: self.b.local_ty(l),
                args: TyList::EMPTY,
            };
            self.note_impl_use(wire, None);
            self.spec.pending_mut().push(PendingGoal {
                operand: hd_tir::ir::Ref(hd_tir::ir::NONE),
                result: hd_tir::ir::Ref(hd_tir::ir::NONE),
                region_source: None,
                report: None,
                tref,
                at: p.index(),
                kind: Waiting::Bound {
                    code: Code::UnsatisfiedTraitBound,
                    method: hd_base::DefId::NONE,
                    context_bound: hd_types::Ty::VOID,
                },
            });
        }
    }

    /// A step function's name (`annot.step.name`): its module's path as
    /// its declarations print, then for a method its type's or trait's
    /// name, then its own name, joined by `.`, as in
    /// `shop.orders.Cart.charge`.
    fn step_name(&self, def: DefId) -> String {
        let names = &self.cx.names;
        let mut out = self.cx.printed_module.to_owned();
        let owner = match self.cx.lookup.item(def).map(|i| &i.data) {
            Some(ItemData::Method { owner, .. }) => {
                match self.cx.lookup.item(*owner).map(|i| &i.data) {
                    Some(ItemData::Impl { self_ty, .. }) => match self.pool().get(*self_ty) {
                        TyData::Adt(AdtId::Declared(d), _) => Some(d),
                        _ => None,
                    },
                    Some(ItemData::Trait(_)) => Some(*owner),
                    _ => None,
                }
            }
            _ => None,
        };
        for part in owner.into_iter().chain([def]) {
            if !out.is_empty() {
                out.push('.');
            }
            out.push_str(names.display_name(part));
        }
        out
    }
}
