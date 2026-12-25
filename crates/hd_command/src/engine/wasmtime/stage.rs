//! The compiler's side of a ported syntax stage (#3389): the native
//! provider of the stage's package host trait, and the call that runs
//! the stage through it (`hd_driver::selfhost::StageRunner`).
//!
//! The stage declares one root `@host` trait whose methods are, by name:
//!
//! ```text
//! source_len(&mut self) -> usize
//! source(&mut self, into: &mut List[u8]) -> void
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
//! (`hd_syntax::columns::Columns::put`). A stage that gives no column
//! declines the file.
//!
//! Prior art: the component model's canonical ABI passes a `list<u8>` as
//! its address and length, and the callee's side copies it once; a lent
//! slice here is that span, checked against the guest heap and borrowed
//! for the call only, so the copy is the provider's own.

use std::sync::{Arc, Mutex, PoisonError};

use hd_host_abi::c::{Num, Param};
use hd_host_abi::schema::{Contract, Interface, Value};
use hd_run_wasmtime::native::{
    Answer, Bindings, Borrowed, Dispatch, Dispatched, Failure, Handles, HostError, HostResult, wire,
};
use hd_syntax::columns::{Column, ColumnError, Columns, Syntax, Tag};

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
    /// Each method's op, by index; `None` for a method `also` named,
    /// which the caller serves.
    methods: Vec<Option<Op>>,
}

impl Ops {
    /// The ops of `contract`'s one root trait, or why the stage cannot be
    /// served: no root trait or more than one, a handle trait, or a
    /// method this provider does not know and `also` does not name.
    fn of(name: &str, contract: Option<&Contract>, also: &[&str]) -> Result<Ops, String> {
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
            if also.contains(&m.member.as_str()) {
                methods.push(None);
                continue;
            }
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
            methods.push(Some(op));
        }
        let encoded = contract.map_or_else(Vec::new, Contract::encode);
        Ok(Ops {
            contract: Box::leak(encoded.into_boxed_slice()),
            identity: Box::leak(root.identity.to_string().into_boxed_str()),
            module: Box::leak(root.module.clone().into_boxed_str()),
            methods,
        })
    }

    /// The op of method `method`, unless the caller serves it.
    fn op(&self, method: usize) -> Option<Op> {
        self.methods.get(method).copied().flatten()
    }

    /// One call's registrations: `provider` serves the stage's trait
    /// through `dispatch`.
    fn bindings(&self, provider: Box<dyn std::any::Any>, dispatch: Dispatch) -> Bindings {
        let mut bindings = Bindings::new(self.contract);
        bindings.register_dispatch(self.identity, self.module, provider, dispatch);
        bindings
    }
}

/// What a call gave back: its columns, and the copies it made.
struct Taken {
    columns: Result<Columns, ColumnError>,
    /// The copies the call made, the source's included, and their bytes.
    copies: u64,
    bytes: u64,
}

impl Taken {
    fn copied(&mut self, bytes: usize) {
        self.copies += 1;
        self.bytes += bytes as u64;
        copied(bytes);
    }
}

/// Counts one copy of `bytes` between a stage and the compiler.
fn copied(bytes: usize) {
    hd_base::work::add(hd_base::work::Counter::StageCopies, 1);
    hd_base::work::add(hd_base::work::Counter::StageCopiedBytes, bytes as u64);
}

/// One call of the syntax stage: the source it reads, and what it gives
/// back, which the caller takes when the call ends.
struct SyntaxCall {
    ops: Arc<Ops>,
    source: Arc<str>,
    taken: Arc<Mutex<Taken>>,
}

impl SyntaxCall {
    /// Serves method `method` of the stage trait. cost: O(1), but for one
    /// copy of the source or of the column the call lends.
    fn serve(&mut self, method: usize, args: &[u8], borrowed: &mut Borrowed<'_>) -> Dispatched {
        let Some(op) = self.ops.op(method) else {
            return Err(wire::unknown_method(method).into());
        };
        let threw = Failure::Threw;
        let d = &mut wire::Decoder::new(args);
        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        let column = match op {
            Op::SourceLen => return Ok(source_len(self.source.len())),
            Op::Source => {
                taken.copied(give_source(self.source.as_bytes(), borrowed)?);
                None
            }
            Op::Bytes => Some(Column::Bytes(borrowed.slice::<u8>(0).map_err(threw)?)),
            Op::Halves => Some(Column::Halves(borrowed.slice::<u16>(0).map_err(threw)?)),
            Op::Words => Some(Column::Words(borrowed.slice::<u32>(0).map_err(threw)?)),
            Op::Ask | Op::Answer => return Err(wire::unknown_method(method).into()),
        };
        if let Some(column) = column {
            let tag = column_tag(d).map_err(threw)?;
            let put = match &mut taken.columns {
                Ok(columns) => columns.put(tag, column),
                Err(_) => Ok(()),
            };
            match put {
                Ok(()) => taken.copied(column.bytes()),
                Err(e) => taken.columns = Err(e),
            }
        }
        d.finish().map_err(threw)?;
        Ok(Answer::Ready(Vec::new()))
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

/// A column call's tag argument.
fn column_tag(d: &mut wire::Decoder<'_>) -> HostResult<Tag> {
    let n: u32 = d.unsigned()?;
    Tag::of(n)
        .ok_or_else(|| HostError(format!("the stage gave column tag {n}, which is no column")))
}

/// The dispatch of the stage trait: [`SyntaxCall::serve`].
fn dispatch(
    provider: &mut dyn std::any::Any,
    method: usize,
    args: &[u8],
    borrowed: &mut Borrowed<'_>,
    _: &mut Handles,
) -> Dispatched {
    wire::provider::<SyntaxCall>(provider)?.serve(method, args, borrowed)
}

/// What one call cost, and the copies it made, which `HD_WORK` counts
/// too (`stage_copies`, `stage_copied_bytes`).
#[derive(Clone, Copy, Debug, Default)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the copy-count test and the measurement read it")
)]
pub(crate) struct CallCost {
    pub(crate) times: hd_run_wasmtime::StageTimes,
    pub(crate) copies: u64,
    pub(crate) bytes: u64,
}

/// A loaded syntax stage and the ops of its trait.
pub(crate) struct SyntaxStage {
    stage: hd_run_wasmtime::Stage,
    ops: Arc<Ops>,
}

impl SyntaxStage {
    pub(crate) fn new(stage: hd_run_wasmtime::Stage) -> Result<SyntaxStage, String> {
        Self::serving(stage, &[])
    }

    /// A stage whose methods named in `also` the caller serves.
    fn serving(stage: hd_run_wasmtime::Stage, also: &[&str]) -> Result<SyntaxStage, String> {
        let ops = Arc::new(Ops::of("syntax", stage.contract(), also)?);
        Ok(SyntaxStage { stage, ops })
    }

    /// One call on `source`: the stage's syntax, or `None` when it gave no
    /// column. cost: the stage's run, one copy of the source in and one of
    /// each column out.
    pub(crate) fn syntax(&self, source: &Arc<str>) -> Result<Option<Syntax>, String> {
        self.call(source, |call| (Box::new(call), dispatch))
            .map(|(syntax, _)| syntax)
    }

    /// One call on `source`, whose provider `wrap` makes from the
    /// compiler's, and what it cost.
    fn call(
        &self,
        source: &Arc<str>,
        wrap: impl FnOnce(SyntaxCall) -> (Box<dyn std::any::Any>, Dispatch) + Send + 'static,
    ) -> Result<(Option<Syntax>, CallCost), String> {
        let taken = Arc::new(Mutex::new(Taken {
            columns: Ok(Columns::new(source.as_bytes())),
            copies: 0,
            bytes: 0,
        }));
        let call = SyntaxCall {
            ops: Arc::clone(&self.ops),
            source: Arc::clone(source),
            taken: Arc::clone(&taken),
        };
        let ops = Arc::clone(&self.ops);
        let times = self.stage.call(Box::new(move || {
            let (provider, dispatch) = wrap(call);
            ops.bindings(provider, dispatch)
        }))?;
        let mut taken = taken.lock().unwrap_or_else(PoisonError::into_inner);
        let cost = CallCost {
            times,
            copies: taken.copies,
            bytes: taken.bytes,
        };
        let columns = std::mem::replace(&mut taken.columns, Err(ColumnError(String::new())));
        let syntax = columns.and_then(Columns::finish).map_err(|e| e.0)?;
        Ok((syntax, cost))
    }
}

pub(crate) mod front;

/// One call of the emit stage: the link's request, which it reads as its
/// source, and its answer, column [`ANSWER`].
struct EmitCall {
    ops: Arc<Ops>,
    request: Arc<[u8]>,
    answer: Arc<Mutex<Option<Vec<u8>>>>,
}

/// The one column the emit stage gives: its units
/// (`hd_wasm::ported::read_units`).
const ANSWER: u32 = 1;

impl EmitCall {
    /// Serves method `method` of the stage trait. cost: O(1), but for one
    /// copy of the request or of the answer.
    fn serve(&mut self, method: usize, args: &[u8], borrowed: &mut Borrowed<'_>) -> Dispatched {
        let threw = Failure::Threw;
        let copied = |bytes: usize| {
            hd_base::work::add(hd_base::work::Counter::StageCopies, 1);
            hd_base::work::add(hd_base::work::Counter::StageCopiedBytes, bytes as u64);
        };
        let d = &mut wire::Decoder::new(args);
        match self.ops.methods.get(method).copied().flatten() {
            Some(Op::SourceLen) => return Ok(source_len(self.request.len())),
            Some(Op::Source) => copied(give_source(&self.request, borrowed)?),
            Some(Op::Bytes) => {
                let tag: u32 = d.unsigned().map_err(threw)?;
                if tag != ANSWER {
                    return Err(threw(HostError(format!(
                        "the `emit` stage gave column tag {tag}; it gives only {ANSWER}"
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

/// The dispatch of the emit stage's trait: [`EmitCall::serve`].
fn dispatch_emit(
    provider: &mut dyn std::any::Any,
    method: usize,
    args: &[u8],
    borrowed: &mut Borrowed<'_>,
    _: &mut Handles,
) -> Dispatched {
    wire::provider::<EmitCall>(provider)?.serve(method, args, borrowed)
}

/// A loaded emit stage and the ops of its trait.
pub(crate) struct EmitStage {
    stage: hd_run_wasmtime::Stage,
    ops: Arc<Ops>,
}

impl EmitStage {
    pub(crate) fn new(stage: hd_run_wasmtime::Stage) -> Result<EmitStage, String> {
        let ops = Arc::new(Ops::of("emit", stage.contract(), &[])?);
        Ok(EmitStage { stage, ops })
    }

    /// The stage's answer to one link's `request`. cost: the stage's run,
    /// and one copy each way.
    pub(crate) fn emit(&self, request: &Arc<[u8]>) -> Result<Vec<u8>, String> {
        let answer = Arc::new(Mutex::new(None));
        let call = EmitCall {
            ops: Arc::clone(&self.ops),
            request: Arc::clone(request),
            answer: Arc::clone(&answer),
        };
        let ops = Arc::clone(&self.ops);
        self.stage.call(Box::new(move || {
            ops.bindings(Box::new(call), dispatch_emit)
        }))?;
        let mut answer = answer.lock().unwrap_or_else(PoisonError::into_inner);
        answer
            .take()
            .ok_or_else(|| "the `emit` stage gave no answer".to_owned())
    }
}

#[cfg(test)]
#[path = "stage_tests.rs"]
mod tests;
