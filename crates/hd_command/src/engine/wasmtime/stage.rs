//! The compiler's side of a ported stage (#3389): the native provider of
//! the stage's package host trait, and the call that runs the stage through
//! it (`hd_driver::selfhost::StageRunner`). The emit stage reads one request
//! and gives one answer; the others take jobs ([`front`]).
//!
//! The stage declares one root `@host` trait whose methods are, by name:
//!
//! ```text
//! source_len(&mut self) -> usize
//! source(&mut self, into: &mut List[u8]) -> void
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
//! (`module.host.package.native-references`): `source` writes the text
//! into the guest's list with one copy, and each column call copies its
//! column once, from the guest heap into the Rust stage's own vector
//! (`hd_syntax::columns::Columns::put`).
//!
//! Prior art: the component model's canonical ABI passes a `list<u8>` as
//! its address and length, and the callee's side copies it once; a lent
//! slice here is that span, checked against the guest heap and borrowed
//! for the call only, so the copy is the provider's own.

use std::sync::{Arc, Mutex, PoisonError};

use hd_host_abi::c::{Num, Param};
use hd_host_abi::schema::{Contract, Interface, Value};
use hd_run_wasmtime::native::{
    Answer, Bindings, Borrowed, Dispatch, Dispatched, Failure, Handles, HostError, wire,
};
use hd_stages::columns::copied;

/// What one of the stage trait's methods does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    SourceLen,
    Source,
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
            "source_len" => (Op::SourceLen, vec![]),
            "source" => (Op::Source, vec![lent(Num::U8, true)]),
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
    /// The contract, identity and import module a call's [`Bindings`]
    /// name, each kept for the process, as the loaded stage is: one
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
                Op::SourceLen | Op::Ask => matches!(m.result, Value::Int { signed: false, .. }),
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

    /// One call's registrations: `provider` serves the stage's trait
    /// through `dispatch`.
    fn bindings(&self, provider: Box<dyn std::any::Any>, dispatch: Dispatch) -> Bindings {
        let mut bindings = Bindings::new(self.contract);
        bindings.register_dispatch(self.identity, self.module, provider, dispatch);
        bindings
    }
}

/// The answer to `source_len`.
fn source_len(n: usize) -> Answer {
    let mut handles = Handles::default();
    let mut e = wire::Encoder::new(&mut handles);
    e.unsigned(n as u64);
    Answer::Ready(e.into_bytes())
}

/// Writes `source` into the list a `source` call lends, with one copy,
/// and gives its length.
fn give_source(source: &[u8], borrowed: &mut Borrowed<'_>) -> Result<usize, Failure> {
    let into = borrowed.slice_mut::<u8>(0).map_err(Failure::Threw)?;
    if into.len() != source.len() {
        return Err(Failure::Threw(HostError(format!(
            "the stage's source list holds {} bytes; the source has {}",
            into.len(),
            source.len()
        ))));
    }
    into.copy_from_slice(source);
    Ok(source.len())
}

pub(crate) mod front;

/// One call of a stage that answers a link's request, which it reads as its
/// source, in one column, [`ANSWER`].
struct AnswerCall {
    name: &'static str,
    ops: Arc<Ops>,
    request: Arc<[u8]>,
    answer: Arc<Mutex<Option<Vec<u8>>>>,
}

/// The one column such a stage gives.
const ANSWER: u32 = 1;

impl AnswerCall {
    /// Serves method `method` of the stage trait. cost: O(1), but for one
    /// copy of the request or of the answer.
    fn serve(&mut self, method: usize, args: &[u8], borrowed: &mut Borrowed<'_>) -> Dispatched {
        let threw = Failure::Threw;
        let d = &mut wire::Decoder::new(args);
        match self.ops.op(method) {
            Some(Op::SourceLen) => return Ok(source_len(self.request.len())),
            Some(Op::Source) => copied(give_source(&self.request, borrowed)?),
            Some(Op::Bytes) => {
                let tag: u32 = d.unsigned().map_err(threw)?;
                if tag != ANSWER {
                    return Err(threw(HostError(format!(
                        "the `{}` stage gave column tag {tag}; it gives only {ANSWER}",
                        self.name
                    ))));
                }
                let answer = borrowed.slice::<u8>(0).map_err(threw)?.to_vec();
                copied(answer.len());
                *self.answer.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer);
            }
            _ => return Err(wire::unknown_method(method).into()),
        }
        d.finish().map_err(threw)?;
        Ok(Answer::Ready(Vec::new()))
    }
}

/// The dispatch of such a stage's trait: [`AnswerCall::serve`].
fn dispatch_answer(
    provider: &mut dyn std::any::Any,
    method: usize,
    args: &[u8],
    borrowed: &mut Borrowed<'_>,
    _: &mut Handles,
) -> Dispatched {
    wire::provider::<AnswerCall>(provider)?.serve(method, args, borrowed)
}

/// A loaded stage that answers requests, and the ops of its trait.
pub(crate) struct AnswerStage {
    name: &'static str,
    stage: hd_run_wasmtime::Stage,
    ops: Arc<Ops>,
}

impl AnswerStage {
    pub(crate) fn new(
        name: &'static str,
        stage: hd_run_wasmtime::Stage,
    ) -> Result<AnswerStage, String> {
        let ops = Arc::new(Ops::of(name, stage.contract())?);
        Ok(AnswerStage { name, stage, ops })
    }

    /// The stage's answer to one link's `request`. cost: the stage's run,
    /// and one copy each way.
    pub(crate) fn answer(&self, request: &Arc<[u8]>) -> Result<Vec<u8>, String> {
        let answer = Arc::new(Mutex::new(None));
        let call = AnswerCall {
            name: self.name,
            ops: Arc::clone(&self.ops),
            request: Arc::clone(request),
            answer: Arc::clone(&answer),
        };
        let ops = Arc::clone(&self.ops);
        self.stage.call(Box::new(move || {
            ops.bindings(Box::new(call), dispatch_answer)
        }))?;
        let mut answer = answer.lock().unwrap_or_else(PoisonError::into_inner);
        answer
            .take()
            .ok_or_else(|| format!("the `{}` stage gave no answer", self.name))
    }
}
