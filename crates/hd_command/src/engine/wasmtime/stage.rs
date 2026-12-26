//! The compiler's side of a ported stage (#3389): the native provider of
//! the stage's package host trait, and the call that runs the stage through
//! it (`hd_driver::selfhost::StageRunner`), which takes jobs ([`front`]).
//!
//! The stage declares one root `@host` trait whose methods are, by name:
//!
//! ```text
//! ask(&mut self, request: &List[u8]) -> usize
//! answer(&mut self, into: &mut List[u8]) -> void
//! bytes(&mut self, tag: u32, column: &List[u8]) -> void
//! halves(&mut self, tag: u32, column: &List[u16]) -> void
//! words(&mut self, tag: u32, column: &List[u32]) -> void
//! ```
//!
//! A contract lists only the methods a stage calls, so the provider maps
//! each of its methods to one of these by name, once, when the stage
//! loads ([`Ops::of`]). Each list is lent to the provider for the call
//! (`module.host.package.native-references`): `answer` writes it
//! into the guest's list with one copy, and each column call copies its
//! column once, from the guest heap into the Rust stage's own vector
//! (`hd_syntax::columns::Columns::put`).
//!
//! Prior art: the component model's canonical ABI passes a `list<u8>` as
//! its address and length, and the callee's side copies it once; a lent
//! slice here is that span, checked against the guest heap and borrowed
//! for the call only, so the copy is the provider's own.

use hd_host_abi::c::{Num, Param};
use hd_host_abi::schema::{Contract, Interface, Value};
use hd_run_wasmtime::SendBindings;
use hd_run_wasmtime::native::Dispatch;

/// What one of the stage trait's methods does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Bytes,
    Halves,
    Words,
    Ask,
    Answer,
}

impl Op {
    /// The method `name` of the stage trait, and its parameters.
    fn named(name: &str) -> Option<(Op, Vec<Value>)> {
        let lent = |num, mutable| Value::Lent(Param::List { num, mutable });
        let tag = || Value::Int {
            bits: 32,
            signed: false,
        };
        Some(match name {
            "bytes" => (Op::Bytes, vec![tag(), lent(Num::U8, false)]),
            "halves" => (Op::Halves, vec![tag(), lent(Num::U16, false)]),
            "words" => (Op::Words, vec![tag(), lent(Num::U32, false)]),
            "ask" => (Op::Ask, vec![lent(Num::U8, false)]),
            "answer" => (Op::Answer, vec![lent(Num::U8, true)]),
            _ => return None,
        })
    }
}

/// The stage's root trait, as its contract has it, and what each of its
/// methods does, by method index. Made once per stage, when it loads;
/// cost: O(the contract).
pub(crate) struct Ops {
    /// The contract, identity and import module an instance's
    /// registration names, each kept for the process, as the loaded stage is: one
    /// allocation each per stage.
    contract: &'static [u8],
    identity: &'static str,
    module: &'static str,
    /// Each method's op, by index.
    methods: Vec<Op>,
}

impl Ops {
    /// The ops of `contract`'s one root trait, or why the stage cannot be
    /// served: no root trait or more than one, a handle trait, or a
    /// method this provider does not know.
    fn of(name: &str, contract: Option<&Contract>) -> Result<Ops, String> {
        let interfaces = contract.map_or(&[][..], |c| &c.interfaces[..]);
        let [root]: &[Interface] = interfaces else {
            return Err(format!(
                "the `{name}` stage declares {} package host traits; it takes one, the compiler's",
                interfaces.len()
            ));
        };
        if root.handle {
            return Err(format!(
                "the `{name}` stage's host trait is a handle trait; the compiler's is a root trait"
            ));
        }
        let mut methods = Vec::with_capacity(root.methods.len());
        for m in &root.methods {
            let Some((op, params)) = Op::named(&m.member) else {
                return Err(format!(
                    "the `{name}` stage's host trait has method `{}`, which the compiler does not provide",
                    m.member
                ));
            };
            let result = match op {
                Op::Ask => matches!(m.result, Value::Int { signed: false, .. }),
                _ => m.result == Value::Void,
            };
            if !result || m.suspends || !m.params.iter().map(|p| &p.value).eq(&params) {
                return Err(format!(
                    "the `{name}` stage's host method `{}` differs from the compiler's",
                    m.member
                ));
            }
            methods.push(op);
        }
        let encoded = contract.map_or_else(Vec::new, Contract::encode);
        Ok(Ops {
            contract: Box::leak(encoded.into_boxed_slice()),
            identity: Box::leak(root.identity.to_string().into_boxed_str()),
            module: Box::leak(root.module.clone().into_boxed_str()),
            methods,
        })
    }

    /// The op of method `method`.
    fn op(&self, method: usize) -> Option<Op> {
        self.methods.get(method).copied()
    }

    /// An instance's registration: `provider` serves the stage's trait
    /// through `dispatch`.
    fn bindings<P: Send + 'static>(&self, provider: P, dispatch: Dispatch) -> SendBindings {
        SendBindings::new(
            self.contract,
            (self.identity, self.module),
            provider,
            dispatch,
        )
    }
}

pub(crate) mod front;
