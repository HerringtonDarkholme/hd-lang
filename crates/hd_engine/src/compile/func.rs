//! One Wasm function to QBE's input: its stack is a list of operands, each
//! block's results are variables, and QBE makes SSA of the locals.
//!
//! Prior art: Wasmtime's `wasmtime-cranelift` translates an operator at a time
//! over the same stack of values, and QBE's own front ends leave SSA to it.

use std::collections::HashMap;

use wasmparser::{BlockType, FuncValidator, FunctionBody, MemArg, Operator, WasmModuleResources};

use super::il::{Arg, Class, Il, Label, Name};
use super::meta::{Meta, Step, bad};
use crate::Result;
use crate::layout::{self, Builtin, Layout, Request};
use crate::trap::Trap;
use crate::types::{FuncType, ValType};

/// What a function's code is made from besides its body.
pub struct Env<'a> {
    pub meta: &'a Meta,
    pub layout: &'a Layout,
    /// Whether loops and functions look if they should stop.
    pub epochs: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Value {
    pub arg: Arg,
    pub ty: ValType,
}

impl Value {
    /// A constant integer's bits, with zeros above 32.
    #[allow(clippy::cast_possible_truncation, reason = "the bits of an i32")]
    pub fn constant(self) -> Option<u64> {
        match (self.arg, self.ty) {
            (Arg::Const(k), ValType::I32) => Some(u64::from(k as u32)),
            (Arg::Const(k), ValType::I64) => Some(k.cast_unsigned()),
            _ => None,
        }
    }
}

pub fn class(ty: ValType) -> Class {
    match ty {
        ValType::I32 => Class::W,
        ValType::I64 => Class::L,
        ValType::F32 => Class::S,
        ValType::F64 | ValType::V128 => Class::D,
    }
}

/// Integer comparisons, each beside its opposite.
const COMPARISONS: [[&str; 2]; 10] = [
    ["ceqw", "cnew"],
    ["csgew", "csltw"],
    ["csgtw", "cslew"],
    ["cugew", "cultw"],
    ["cugtw", "culew"],
    ["ceql", "cnel"],
    ["csgel", "csltl"],
    ["csgtl", "cslel"],
    ["cugel", "cultl"],
    ["cugtl", "culel"],
];

fn opposite(comparison: &str) -> Option<&'static str> {
    COMPARISONS.iter().find_map(|[a, b]| match comparison {
        _ if comparison == *a => Some(*b),
        _ if comparison == *b => Some(*a),
        _ => None,
    })
}

/// How a temporary was computed, for the code that tests it.
#[derive(Clone, Copy)]
enum Def {
    Comparison(&'static str, Arg, Arg),
    /// Whether it is zero.
    Not(Arg),
}

enum Kind {
    Body,
    Block,
    Loop { head: Label, params: Vec<u32> },
    /// Without its `else` yet, whose label and stack these are.
    If { no: Label, params: Vec<Value> },
}

struct Frame {
    kind: Kind,
    end: Label,
    /// Whether a branch goes to `end`.
    reached: bool,
    /// The variables of the results, and their types.
    results: Vec<(u32, ValType)>,
    /// The stack's height below the block's parameters.
    height: usize,
}

pub struct Func<'a, 'il> {
    pub il: &'il mut Il,
    pub env: &'a Env<'a>,
    /// The heap's address.
    pub heap: Arg,
    pub stack: Vec<Value>,
    frames: Vec<Frame>,
    /// The types of the locals, whose variables are the first temporaries.
    locals: Vec<ValType>,
    results: Vec<ValType>,
    /// A local's value where the block has read or set it.
    known: Vec<Option<Value>>,
    defs: HashMap<u32, Def>,
    temporaries: u32,
    labels: Label,
    /// How many blocks opened in code that never runs, while in such code.
    dead: Option<u32>,
    /// Where the operator is in the module.
    pub at: u32,
}

impl<'a, 'il> Func<'a, 'il> {
    fn open(il: &'il mut Il, env: &'a Env<'a>, name: Name, params: &[ValType], result: Option<ValType>) -> Self {
        let mut temporaries = 0;
        let typed: Vec<(u32, Class)> = params
            .iter()
            .map(|ty| {
                temporaries += 1;
                (temporaries - 1, class(*ty))
            })
            .collect();
        il.begin(name, result.map(class), &typed);
        Func {
            il,
            env,
            heap: Arg::Const(0),
            stack: Vec::new(),
            frames: Vec::new(),
            locals: params.to_vec(),
            results: Vec::new(),
            known: Vec::new(),
            defs: HashMap::new(),
            temporaries,
            labels: 0,
            dead: None,
            at: 0,
        }
    }

    fn take_heap(&mut self) {
        self.heap = self.make(Class::L, "heap", &[]);
    }

    pub fn temporary(&mut self) -> u32 {
        self.temporaries += 1;
        self.temporaries - 1
    }

    pub fn new_label(&mut self) -> Label {
        self.labels += 1;
        self.labels - 1
    }

    /// Computes `op` of `args`.
    pub fn make(&mut self, class: Class, op: &str, args: &[Arg]) -> Arg {
        let to = self.temporary();
        self.il.op(to, class, op, args);
        Arg::Tmp(to)
    }

    pub fn push(&mut self, ty: ValType, arg: Arg) {
        self.stack.push(Value { arg, ty });
    }

    /// Validation has seen that the stack holds the operands.
    pub fn pop(&mut self) -> Value {
        self.stack.pop().unwrap_or(Value {
            arg: Arg::Const(0),
            ty: ValType::I32,
        })
    }

    fn unary(&mut self, ty: ValType, op: &str) {
        let a = self.pop();
        let r = self.make(class(ty), op, &[a.arg]);
        self.push(ty, r);
    }

    pub fn binary(&mut self, ty: ValType, op: &str) {
        let b = self.pop();
        let a = self.pop();
        let r = self.make(class(ty), op, &[a.arg, b.arg]);
        self.push(ty, r);
    }

    /// A shift, whose count the machine takes modulo the width.
    fn shift(&mut self, ty: ValType, op: &str) {
        if let Some(k) = self.stack.last().and_then(|v| v.constant()) {
            let bits = if ty == ValType::I32 { 32 } else { 64 };
            self.pop();
            #[allow(clippy::cast_possible_wrap, reason = "below 64")]
            self.push(ValType::I32, Arg::Const((k % bits) as i64));
        }
        self.binary(ty, op);
    }

    fn compare(&mut self, op: &'static str) {
        let b = self.pop().arg;
        let a = self.pop().arg;
        self.compare_of(op, a, b);
    }

    fn compare_of(&mut self, op: &'static str, a: Arg, b: Arg) {
        let to = self.temporary();
        self.il.op(to, Class::W, op, &[a, b]);
        self.defs.insert(to, Def::Comparison(op, a, b));
        self.push(ValType::I32, Arg::Tmp(to));
    }

    fn def(&self, arg: Arg) -> Option<Def> {
        match arg {
            Arg::Tmp(t) => self.defs.get(&t).copied(),
            _ => None,
        }
    }

    fn eqz(&mut self, op: &'static str) {
        let a = self.pop();
        if let Some(Def::Comparison(of, x, y)) = self.def(a.arg)
            && let Some(opposite) = opposite(of)
        {
            return self.compare_of(opposite, x, y);
        }
        self.compare_of(op, a.arg, Arg::Const(0));
        if a.ty == ValType::I32
            && let Some(Value { arg: Arg::Tmp(to), .. }) = self.stack.last()
        {
            self.defs.insert(*to, Def::Not(a.arg));
        }
    }

    /// Jumps by whether `condition` is not zero.
    fn branch(&mut self, condition: Arg, yes: Label, no: Label) {
        let (mut condition, mut yes, mut no) = (condition, yes, no);
        while let Some(Def::Not(of)) = self.def(condition) {
            condition = of;
            (yes, no) = (no, yes);
        }
        self.il.jnz(condition, yes, no);
    }

    /// Starts a block that more than the code above can come to.
    fn join(&mut self, label: Label) {
        self.known.fill(None);
        self.il.label(label);
    }

    fn set(&mut self, variable: u32, value: Value) {
        self.il.op(variable, class(value.ty), "copy", &[value.arg]);
    }

    fn get(&mut self, variable: u32, ty: ValType) {
        let r = self.make(class(ty), "copy", &[Arg::Tmp(variable)]);
        self.push(ty, r);
    }

    /// Notes which instruction the code that follows is of.
    pub fn mark(&mut self) {
        self.il.at(self.at);
    }

    /// Goes on only if `condition` is zero, and stops with `trap` if not.
    /// `next`, zero or one, is added to the trap's code.
    pub fn trap_if(&mut self, condition: Arg, trap: Trap, next: Option<Arg>) {
        let (stop, go) = (self.new_label(), self.new_label());
        self.branch(condition, stop, go);
        self.il.label(stop);
        self.stop(trap, next);
        self.il.label(go);
    }

    /// Ends the block with a write that `trap.rs` knows.
    pub fn stop(&mut self, trap: Trap, next: Option<Arg>) {
        self.mark();
        let place = layout::TRAPS + 16 * i64::from(trap as u8);
        let mut to = self.make(Class::L, "add", &[self.heap, Arg::Const(place)]);
        if let Some(next) = next {
            let next = self.make(Class::L, "extuw", &[next]);
            let next = self.make(Class::L, "shl", &[next, Arg::Const(4)]);
            to = self.make(Class::L, "add", &[to, next]);
        }
        self.il.store("storeb", Arg::Const(0), to);
        self.il.hlt();
    }

    /// The address `offset` from the heap's.
    pub fn place(&mut self, offset: i64) -> Arg {
        self.make(Class::L, "add", &[self.heap, Arg::Const(offset)])
    }

    /// The 64 bits at `offset` from the heap's address.
    pub fn field(&mut self, offset: i64) -> Arg {
        let place = self.place(offset);
        self.make(Class::L, "loadl", &[place])
    }

    /// The first byte of a memory.
    fn base(&mut self, memory: u32) -> Arg {
        if memory == 0 {
            return self.heap;
        }
        self.field(self.env.layout.memories[memory as usize] + 8)
    }

    /// The length of a memory in bytes.
    fn length(&mut self, memory: u32) -> Arg {
        let length = self.field(self.env.layout.memories[memory as usize]);
        self.make(Class::L, "loadl", &[length])
    }

    fn is_64(&self, memory: u32) -> bool {
        self.env.meta.memories[memory as usize].is_64()
    }

    /// The address of an access of `memarg`, whose operand is on the stack.
    ///
    /// A 32-bit address and a 32-bit offset reach less than 8 GiB, all of
    /// which a memory reserves (`memory.rs`), so an access past the end
    /// faults and needs no check. A 64-bit address has one of its high bits.
    pub fn address(&mut self, memarg: &MemArg) -> Arg {
        let a = self.pop();
        let base = self.base(memarg.memory);
        if let Some(k) = a.constant() {
            let sum = k.saturating_add(memarg.offset).min(layout::REACH_64);
            return self.make(Class::L, "add", &[base, Arg::Const(sum.cast_signed())]);
        }
        let index = self.index(a);
        if a.ty == ValType::I64 {
            self.check_reach(index);
        }
        let at = self.make(Class::L, "add", &[base, index]);
        if memarg.offset == 0 {
            return at;
        }
        if memarg.offset >= layout::PAST_64 {
            return self.make(Class::L, "add", &[base, Arg::Const(layout::REACH_64.cast_signed())]);
        }
        self.make(Class::L, "add", &[at, Arg::Const(memarg.offset.cast_signed())])
    }

    /// A value of a memory's address type, with 64 bits.
    fn index(&mut self, a: Value) -> Arg {
        match a.constant() {
            Some(k) => Arg::Const(k.cast_signed()),
            None if a.ty == ValType::I32 => self.make(Class::L, "extuw", &[a.arg]),
            None => a.arg,
        }
    }

    fn check_reach(&mut self, index: Arg) {
        let high = self.make(Class::L, "shr", &[index, Arg::Const(layout::REACH_64.ilog2().into())]);
        let high = self.make(Class::W, "cnel", &[high, Arg::Const(0)]);
        self.trap_if(high, Trap::MemoryOutOfBounds, None);
    }

    /// The first byte of `length` bytes at `at` of `memory`.
    fn range(&mut self, memory: u32, at: Value, length: Arg) -> Arg {
        let base = self.base(memory);
        let index = self.index(at);
        if self.is_64(memory) {
            let both = self.make(Class::L, "or", &[index, length]);
            self.check_reach(both);
            let end = self.make(Class::L, "add", &[index, length]);
            let limit = self.length(memory);
            let past = self.make(Class::W, "cugtl", &[end, limit]);
            self.trap_if(past, Trap::MemoryOutOfBounds, None);
        }
        self.make(Class::L, "add", &[base, index])
    }

    fn load(&mut self, memarg: &MemArg, op: &str, ty: ValType) {
        let from = self.address(memarg);
        let r = self.make(class(ty), op, &[from]);
        self.push(ty, r);
    }

    fn store(&mut self, memarg: &MemArg, op: &str) {
        let value = self.pop();
        let to = self.address(memarg);
        self.il.store(op, value.arg, to);
    }

    /// Calls a function of the engine.
    pub fn builtin(&mut self, builtin: Builtin, args: &[(Class, Arg)], result: bool) -> Arg {
        self.mark();
        let callee = self.field(layout::BUILTINS + 8 * builtin as i64);
        let to = result.then(|| self.temporary());
        self.il.call(to.map(|to| (to, Class::L)), callee, args);
        Arg::Tmp(to.unwrap_or(0))
    }

    fn request(&mut self, request: Request, args: &[Arg]) -> Arg {
        self.mark();
        let to = self.temporary();
        let args: Vec<(Class, Arg)> = args.iter().map(|arg| (Class::L, *arg)).collect();
        let callee = Arg::Name(Name::Request(request));
        self.il.call(Some((to, Class::L)), callee, &args);
        Arg::Tmp(to)
    }

    /// Pushes the result of a request as an i32.
    fn push_request(&mut self, request: Request, args: &[Arg]) {
        let r = self.request(request, args);
        let r = self.make(Class::W, "truncl", &[r]);
        self.push(ValType::I32, r);
    }

    /// The instance's number, for a request.
    fn instance(&mut self) -> Arg {
        self.field(self.env.layout.start)
    }

    /// Asks the engine whether to go on, if its epoch passed the deadline.
    fn check_epoch(&mut self) {
        if !self.env.epochs {
            return;
        }
        let epoch = self.field(layout::EPOCH);
        let now = self.make(Class::L, "loadl", &[epoch]);
        let deadline = self.field(layout::DEADLINE);
        let past = self.make(Class::W, "cugel", &[now, deadline]);
        let (ask, go) = (self.new_label(), self.new_label());
        self.il.jnz(past, ask, go);
        self.il.label(ask);
        self.request(Request::Epoch, &[]);
        self.il.label(go);
    }

    fn signature(&self, block: BlockType) -> (Vec<ValType>, Vec<ValType>) {
        match block {
            BlockType::Empty => (Vec::new(), Vec::new()),
            BlockType::Type(ty) => (Vec::new(), value_type(ty).into_iter().collect()),
            BlockType::FuncType(ty) => {
                let ty = &self.env.meta.types[ty as usize];
                (ty.params().collect(), ty.results().collect())
            }
        }
    }

    fn enter(&mut self, kind: Kind, params: usize, results: &[ValType]) {
        let results = results.iter().map(|ty| (self.temporary(), *ty)).collect();
        let end = self.new_label();
        self.frames.push(Frame {
            kind,
            end,
            reached: false,
            results,
            height: self.stack.len() - params,
        });
    }

    fn enter_loop(&mut self, block: BlockType) {
        let (params, results) = self.signature(block);
        let head = self.new_label();
        let variables: Vec<u32> = params.iter().map(|_| self.temporary()).collect();
        let height = self.stack.len() - params.len();
        for (k, variable) in variables.iter().enumerate() {
            self.set(*variable, self.stack[height + k]);
        }
        self.join(head);
        self.stack.truncate(height);
        for (variable, ty) in variables.iter().zip(&params) {
            self.get(*variable, *ty);
        }
        let kind = Kind::Loop {
            head,
            params: variables,
        };
        self.enter(kind, params.len(), &results);
        self.check_epoch();
    }

    fn enter_if(&mut self, block: BlockType) {
        let condition = self.pop();
        let (params, results) = self.signature(block);
        let (yes, no) = (self.new_label(), self.new_label());
        let below = self.stack.len() - params.len();
        let kind = Kind::If {
            no,
            params: self.stack[below..].to_vec(),
        };
        self.enter(kind, params.len(), &results);
        self.branch(condition.arg, yes, no);
        self.il.label(yes);
    }

    /// Leaves the results on the stack in a block's variables, and goes to
    /// its end.
    fn leave(&mut self, frame: usize) {
        let from = self.stack.len() - self.frames[frame].results.len();
        for k in 0..self.frames[frame].results.len() {
            self.set(self.frames[frame].results[k].0, self.stack[from + k]);
        }
        self.frames[frame].reached = true;
        self.il.jmp(self.frames[frame].end);
    }

    fn otherwise(&mut self) {
        let last = self.frames.len() - 1;
        if self.dead.is_none() {
            self.leave(last);
        }
        self.dead = None;
        let frame = &mut self.frames[last];
        if let Kind::If { no, params } = std::mem::replace(&mut frame.kind, Kind::Block) {
            self.stack.truncate(frame.height);
            self.stack.extend(params);
            self.join(no);
        }
    }

    fn end(&mut self) {
        if matches!(self.frames.last(), Some(Frame { kind: Kind::If { .. }, .. })) {
            self.otherwise();
        }
        let live = self.dead.is_none();
        let last = self.frames.len() - 1;
        if matches!(self.frames[last].kind, Kind::Body) {
            if live {
                self.give();
            }
            self.frames.pop();
            return;
        }
        if self.frames[last].reached {
            if live {
                self.leave(last);
            }
            self.dead = None;
        }
        if let Some(frame) = self.frames.pop()
            && frame.reached
        {
            self.stack.truncate(frame.height);
            self.join(frame.end);
            for (variable, ty) in frame.results {
                self.get(variable, ty);
            }
        } else if !live {
            // Nothing comes to the end either.
            self.dead = Some(0);
        }
    }

    /// Returns what is on the stack.
    fn give(&mut self) {
        let results = std::mem::take(&mut self.results);
        let from = self.stack.len() - results.len();
        let (places, _) = layout::results(results.iter().skip(1).copied());
        for (k, place) in places.into_iter().enumerate() {
            let value = self.stack[from + 1 + k];
            let to = self.place(layout::RESULTS + place);
            self.put(value, to);
        }
        let first = (!results.is_empty()).then(|| self.stack[from].arg);
        self.il.ret(first);
        self.results = results;
    }

    /// Stores a value of any type.
    pub fn put(&mut self, value: Value, to: Arg) {
        let op = match value.ty {
            ValType::I32 => "storew",
            ValType::I64 => "storel",
            ValType::F32 => "stores",
            ValType::F64 => "stored",
            ValType::V128 => "vstore",
        };
        self.il.store(op, value.arg, to);
    }

    /// Loads a value of any type.
    pub fn take(&mut self, ty: ValType, from: Arg) -> Arg {
        let op = match ty {
            ValType::I32 => "loadw",
            ValType::I64 => "loadl",
            ValType::F32 => "loads",
            ValType::F64 => "loadd",
            ValType::V128 => "vload",
        };
        self.make(class(ty), op, &[from])
    }

    fn jump(&mut self, depth: u32) {
        let frame = self.frames.len() - 1 - depth as usize;
        match &self.frames[frame].kind {
            Kind::Body => self.give(),
            Kind::Loop { head, params } => {
                let (head, params) = (*head, params.clone());
                let from = self.stack.len() - params.len();
                for (k, variable) in params.into_iter().enumerate() {
                    self.set(variable, self.stack[from + k]);
                }
                self.il.jmp(head);
            }
            Kind::Block | Kind::If { .. } => self.leave(frame),
        }
    }

    /// Where a branch goes that has nothing to do on the way.
    fn target(&mut self, depth: u32) -> Option<Label> {
        let frame = self.frames.len() - 1 - depth as usize;
        let frame = &mut self.frames[frame];
        match &frame.kind {
            Kind::Body => None,
            Kind::Loop { head, params } => params.is_empty().then_some(*head),
            Kind::Block | Kind::If { .. } => frame.results.is_empty().then(|| {
                frame.reached = true;
                frame.end
            }),
        }
    }

    fn jump_if(&mut self, depth: u32) {
        let condition = self.pop();
        let go = self.new_label();
        if let Some(target) = self.target(depth) {
            self.branch(condition.arg, target, go);
        } else {
            let way = self.new_label();
            self.branch(condition.arg, way, go);
            self.il.label(way);
            self.jump(depth);
        }
        self.il.label(go);
    }

    /// Finds the target of `index` by halves. `runs` are the first index of
    /// each and its depth, of which the last is the default's.
    fn table(&mut self, index: Arg, runs: &[(u32, u32)]) {
        let [(_, depth)] = runs else {
            let (low, high) = runs.split_at(runs.len() / 2);
            let below = self.make(Class::W, "cultw", &[index, Arg::Const(high[0].0.into())]);
            let (yes, no) = (self.new_label(), self.new_label());
            self.il.jnz(below, yes, no);
            self.il.label(yes);
            self.table(index, low);
            self.il.label(no);
            return self.table(index, high);
        };
        self.jump(*depth);
    }

    fn call(&mut self, callee: Arg, ty: &FuncType) {
        let from = self.stack.len() - ty.params().len();
        let args: Vec<(Class, Arg)> = self.stack.drain(from..).map(|v| (class(v.ty), v.arg)).collect();
        self.mark();
        let results: Vec<ValType> = ty.results().collect();
        let Some((&first, others)) = results.split_first() else {
            return self.il.call(None, callee, &args);
        };
        let to = self.temporary();
        self.il.call(Some((to, class(first))), callee, &args);
        self.push(first, Arg::Tmp(to));
        let (places, _) = layout::results(others.iter().copied());
        for (ty, place) in others.iter().zip(places) {
            let from = self.place(layout::RESULTS + place);
            let r = self.take(*ty, from);
            self.push(*ty, r);
        }
    }

    fn call_function(&mut self, func: u32) {
        let callee = if func < self.env.meta.imported_funcs {
            self.field(self.env.layout.functions[func as usize])
        } else {
            Arg::Name(Name::Func(func))
        };
        self.call(callee, self.env.meta.signature(func));
    }

    fn call_indirect(&mut self, ty: u32, table: u32) {
        let ty = &self.env.meta.types[ty as usize];
        let index = self.pop();
        let place = self.env.layout.tables[table as usize];
        let length = match self.env.meta.fixed_table(table) {
            Some(length) => Arg::Const(length.into()),
            None => {
                let length = self.field(place + 8);
                self.make(Class::W, "truncl", &[length])
            }
        };
        let past = self.make(Class::W, "cugew", &[index.arg, length]);
        self.trap_if(past, Trap::TableOutOfBounds, None);
        let first = self.field(place);
        let at = self.make(Class::L, "extuw", &[index.arg]);
        let at = self.make(Class::L, "shl", &[at, Arg::Const(4)]);
        let entry = self.make(Class::L, "add", &[first, at]);
        let number = self.make(Class::L, "add", &[entry, Arg::Const(8)]);
        let number = self.make(Class::W, "loadw", &[number]);
        let other = self.make(Class::W, "cnew", &[number, Arg::Const(ty.number().into())]);
        let (stop, go) = (self.new_label(), self.new_label());
        self.il.jnz(other, stop, go);
        self.il.label(stop);
        // An empty entry's number is 0.
        let some = self.make(Class::W, "cnew", &[number, Arg::Const(0)]);
        self.stop(Trap::IndirectCallToNull, Some(some));
        self.il.label(go);
        let callee = self.make(Class::L, "loadl", &[entry]);
        self.call(callee, ty);
    }

    fn select(&mut self) {
        let condition = self.pop();
        let b = self.pop();
        let a = self.pop();
        let r = self.choose(condition.arg, a, b);
        self.push(a.ty, r);
    }

    /// `a` if `condition` is not zero, else `b`: QBE makes a conditional
    /// move of these blocks where it can.
    pub fn choose(&mut self, condition: Arg, a: Value, b: Value) -> Arg {
        let (yes, no, end) = (self.new_label(), self.new_label(), self.new_label());
        self.branch(condition, yes, no);
        self.il.label(yes);
        self.il.jmp(end);
        self.il.label(no);
        self.il.label(end);
        let to = self.temporary();
        self.il.phi(to, class(a.ty), (yes, a.arg), (no, b.arg));
        Arg::Tmp(to)
    }

    fn global(&mut self, global: u32) -> Arg {
        let place = self.env.layout.globals[global as usize];
        if global < self.env.meta.imported_globals {
            self.field(place)
        } else {
            self.place(place)
        }
    }

    fn global_get(&mut self, global: u32) {
        let ty = *self.env.meta.globals[global as usize].content();
        let arg = match self.env.meta.fixed(global) {
            Some(Step::I32(k)) => Arg::Const(k.cast_signed().into()),
            Some(Step::F32(k)) => Arg::Const(k.into()),
            Some(Step::I64(k) | Step::F64(k)) => Arg::Const(k.cast_signed()),
            _ => {
                let from = self.global(global);
                self.take(ty, from)
            }
        };
        self.push(ty, arg);
    }

    fn local_get(&mut self, local: u32) {
        if let Some(value) = self.known[local as usize] {
            return self.stack.push(value);
        }
        self.get(local, self.locals[local as usize]);
        self.known[local as usize] = self.stack.last().copied();
    }

    fn local_set(&mut self, local: u32, value: Value) {
        self.set(local, value);
        self.known[local as usize] = Some(value);
    }

    fn atomic(&mut self, memarg: &MemArg, ty: ValType, op: super::atomic::Op, bytes: u8) {
        use super::atomic::Op;
        let expected = if op == Op::Exchange { Some(self.pop()) } else { None };
        let value = if op == Op::Load { None } else { Some(self.pop()) };
        // The compare-exchange has what it expects below the new value.
        let (value, expected) = match expected {
            Some(new) => (Some(new), value),
            None => (value, None),
        };
        let wide = |f: &mut Self, value: Option<Value>| match value {
            Some(value) => f.index(value),
            None => Arg::Const(0),
        };
        let value = wide(self, value);
        let expected = wide(self, expected);
        self.mark();
        let to = self.address(memarg);
        if bytes > 1 {
            let low = self.make(Class::L, "and", &[to, Arg::Const(i64::from(bytes) - 1)]);
            let low = self.make(Class::W, "cnel", &[low, Arg::Const(0)]);
            self.trap_if(low, Trap::HeapMisaligned, None);
        }
        let kind = Arg::Const(op.kind(bytes));
        let args = [to, value, expected, kind].map(|arg| (Class::L, arg));
        let old = self.builtin(Builtin::Atomic, &args, op != Op::Store);
        if op != Op::Store {
            let old = match ty {
                ValType::I32 => self.make(Class::W, "truncl", &[old]),
                _ => old,
            };
            self.push(ty, old);
        }
    }

    /// Skips an operator that never runs, up to the end of its block.
    fn operator(&mut self, operator: &Operator<'_>) -> Result<()> {
        use Operator as O;

        if let Some(depth) = self.dead.as_mut() {
            match operator {
                O::Block { .. } | O::Loop { .. } | O::If { .. } => *depth += 1,
                O::End if *depth > 0 => *depth -= 1,
                O::End | O::Else if *depth == 0 => return self.live_operator(operator),
                _ => {}
            }
            return Ok(());
        }
        self.live_operator(operator)
    }

    #[allow(clippy::too_many_lines, reason = "one arm for each instruction")]
    fn live_operator(&mut self, operator: &Operator<'_>) -> Result<()> {
        use Operator as O;
        use ValType::{F32, F64, I32, I64, V128};

        match operator {
            O::Nop => {}
            O::Unreachable => {
                self.mark();
                self.il.hlt();
                self.dead = Some(0);
            }
            O::Block { blockty } => {
                let (params, results) = self.signature(*blockty);
                self.enter(Kind::Block, params.len(), &results);
            }
            O::Loop { blockty } => self.enter_loop(*blockty),
            O::If { blockty } => self.enter_if(*blockty),
            O::Else => self.otherwise(),
            O::End => self.end(),
            O::Br { relative_depth } => {
                self.jump(*relative_depth);
                self.dead = Some(0);
            }
            O::BrIf { relative_depth } => self.jump_if(*relative_depth),
            O::BrTable { targets } => {
                let index = self.pop();
                let mut runs: Vec<(u32, u32)> = Vec::new();
                let depths = targets.targets().map(|t| t.map_err(bad));
                for (k, depth) in (0..).zip(depths.chain([Ok(targets.default())])) {
                    let depth = depth?;
                    if runs.last().is_none_or(|(_, last)| *last != depth) {
                        runs.push((k, depth));
                    }
                }
                self.table(index.arg, &runs);
                self.dead = Some(0);
            }
            O::Return => {
                self.give();
                self.dead = Some(0);
            }
            O::Call { function_index } => self.call_function(*function_index),
            O::CallIndirect {
                type_index,
                table_index,
            } => self.call_indirect(*type_index, *table_index),
            // The language promises no tail call (docs/compiler/wasm.md
            // §23.42), so a call and a return do.
            O::ReturnCall { function_index } => {
                self.call_function(*function_index);
                self.give();
                self.dead = Some(0);
            }
            O::ReturnCallIndirect {
                type_index,
                table_index,
            } => {
                self.call_indirect(*type_index, *table_index);
                self.give();
                self.dead = Some(0);
            }
            O::Drop => {
                self.pop();
            }
            O::Select | O::TypedSelect { .. } => self.select(),
            O::LocalGet { local_index } => self.local_get(*local_index),
            O::LocalSet { local_index } => {
                let value = self.pop();
                self.local_set(*local_index, value);
            }
            O::LocalTee { local_index } => {
                let value = self.pop();
                self.local_set(*local_index, value);
                self.stack.push(value);
            }
            O::GlobalGet { global_index } => self.global_get(*global_index),
            O::GlobalSet { global_index } => {
                let value = self.pop();
                let to = self.global(*global_index);
                self.put(value, to);
            }
            O::I32Const { value } => self.push(I32, Arg::Const((*value).into())),
            O::I64Const { value } => self.push(I64, Arg::Const(*value)),
            O::F32Const { value } => self.push(F32, Arg::Const(value.bits().into())),
            O::F64Const { value } => self.push(F64, Arg::Const(value.bits().cast_signed())),

            O::I32Add => self.binary(I32, "add"),
            O::I32Sub => self.binary(I32, "sub"),
            O::I32Mul => self.binary(I32, "mul"),
            O::I32And => self.binary(I32, "and"),
            O::I32Or => self.binary(I32, "or"),
            O::I32Xor => self.binary(I32, "xor"),
            O::I64Add => self.binary(I64, "add"),
            O::I64Sub => self.binary(I64, "sub"),
            O::I64Mul => self.binary(I64, "mul"),
            O::I64And => self.binary(I64, "and"),
            O::I64Or => self.binary(I64, "or"),
            O::I64Xor => self.binary(I64, "xor"),
            O::I32Shl => self.shift(I32, "shl"),
            O::I32ShrU => self.shift(I32, "shr"),
            O::I32ShrS => self.shift(I32, "sar"),
            O::I32Rotl => self.shift(I32, "rotl"),
            O::I32Rotr => self.shift(I32, "rotr"),
            O::I64Shl => self.shift(I64, "shl"),
            O::I64ShrU => self.shift(I64, "shr"),
            O::I64ShrS => self.shift(I64, "sar"),
            O::I64Rotl => self.shift(I64, "rotl"),
            O::I64Rotr => self.shift(I64, "rotr"),
            O::I32DivS => self.divide(I32, true, false),
            O::I32DivU => self.divide(I32, false, false),
            O::I32RemS => self.divide(I32, true, true),
            O::I32RemU => self.divide(I32, false, true),
            O::I64DivS => self.divide(I64, true, false),
            O::I64DivU => self.divide(I64, false, false),
            O::I64RemS => self.divide(I64, true, true),
            O::I64RemU => self.divide(I64, false, true),
            O::I64MulWideU => self.multiply_wide("umulh"),
            O::I64MulWideS => self.multiply_wide("smulh"),
            O::I64Add128 => self.add_wide(false),
            O::I64Sub128 => self.add_wide(true),
            O::I32Clz => self.unary(I32, "lzcnt"),
            O::I32Ctz => self.unary(I32, "tzcnt"),
            O::I32Popcnt => self.unary(I32, "popcnt"),
            O::I64Clz => self.unary(I64, "lzcnt"),
            O::I64Ctz => self.unary(I64, "tzcnt"),
            O::I64Popcnt => self.unary(I64, "popcnt"),

            O::I32Eqz => self.eqz("ceqw"),
            O::I32Eq => self.compare("ceqw"),
            O::I32Ne => self.compare("cnew"),
            O::I32LtS => self.compare("csltw"),
            O::I32LtU => self.compare("cultw"),
            O::I32GtS => self.compare("csgtw"),
            O::I32GtU => self.compare("cugtw"),
            O::I32LeS => self.compare("cslew"),
            O::I32LeU => self.compare("culew"),
            O::I32GeS => self.compare("csgew"),
            O::I32GeU => self.compare("cugew"),
            O::I64Eqz => self.eqz("ceql"),
            O::I64Eq => self.compare("ceql"),
            O::I64Ne => self.compare("cnel"),
            O::I64LtS => self.compare("csltl"),
            O::I64LtU => self.compare("cultl"),
            O::I64GtS => self.compare("csgtl"),
            O::I64GtU => self.compare("cugtl"),
            O::I64LeS => self.compare("cslel"),
            O::I64LeU => self.compare("culel"),
            O::I64GeS => self.compare("csgel"),
            O::I64GeU => self.compare("cugel"),
            O::F32Eq => self.binary(I32, "ceqs"),
            O::F32Ne => self.binary(I32, "cnes"),
            O::F32Lt => self.binary(I32, "clts"),
            O::F32Gt => self.binary(I32, "cgts"),
            O::F32Le => self.binary(I32, "cles"),
            O::F32Ge => self.binary(I32, "cges"),
            O::F64Eq => self.binary(I32, "ceqd"),
            O::F64Ne => self.binary(I32, "cned"),
            O::F64Lt => self.binary(I32, "cltd"),
            O::F64Gt => self.binary(I32, "cgtd"),
            O::F64Le => self.binary(I32, "cled"),
            O::F64Ge => self.binary(I32, "cged"),

            O::I32WrapI64 => self.unary(I32, "truncl"),
            O::I64ExtendI32U => self.unary(I64, "extuw"),
            O::I64ExtendI32S | O::I64Extend32S => self.unary(I64, "extsw"),
            O::I32Extend8S => self.unary(I32, "extsb"),
            O::I32Extend16S => self.unary(I32, "extsh"),
            O::I64Extend8S => self.unary(I64, "extsb"),
            O::I64Extend16S => self.unary(I64, "extsh"),
            O::I32ReinterpretF32 => self.unary(I32, "cast"),
            O::I64ReinterpretF64 => self.unary(I64, "cast"),
            O::F32ReinterpretI32 => self.unary(F32, "cast"),
            O::F64ReinterpretI64 => self.unary(F64, "cast"),
            O::F32ConvertI32S => self.unary(F32, "swtof"),
            O::F32ConvertI32U => self.unary(F32, "uwtof"),
            O::F32ConvertI64S => self.unary(F32, "sltof"),
            O::F32ConvertI64U => self.unary(F32, "ultof"),
            O::F64ConvertI32S => self.unary(F64, "swtof"),
            O::F64ConvertI32U => self.unary(F64, "uwtof"),
            O::F64ConvertI64S => self.unary(F64, "sltof"),
            O::F64ConvertI64U => self.unary(F64, "ultof"),
            O::F32DemoteF64 => self.unary(F32, "truncd"),
            O::F64PromoteF32 => self.unary(F64, "exts"),
            O::I32TruncF32S | O::I32TruncF64S => self.truncate(I32, true, false),
            O::I32TruncF32U | O::I32TruncF64U => self.truncate(I32, false, false),
            O::I64TruncF32S | O::I64TruncF64S => self.truncate(I64, true, false),
            O::I64TruncF32U | O::I64TruncF64U => self.truncate(I64, false, false),
            O::I32TruncSatF32S | O::I32TruncSatF64S => self.truncate(I32, true, true),
            O::I32TruncSatF32U | O::I32TruncSatF64U => self.truncate(I32, false, true),
            O::I64TruncSatF32S | O::I64TruncSatF64S => self.truncate(I64, true, true),
            O::I64TruncSatF32U | O::I64TruncSatF64U => self.truncate(I64, false, true),

            O::F32Add => self.binary(F32, "add"),
            O::F32Sub => self.binary(F32, "sub"),
            O::F32Mul => self.binary(F32, "mul"),
            O::F32Div => self.binary(F32, "div"),
            O::F32Neg => self.unary(F32, "neg"),
            O::F32Sqrt => self.unary(F32, "sqrt"),
            O::F32Floor => self.unary(F32, "floor"),
            O::F32Ceil => self.unary(F32, "ceil"),
            O::F32Trunc => self.unary(F32, "ftrunc"),
            O::F32Nearest => self.unary(F32, "rint"),
            O::F64Add => self.binary(F64, "add"),
            O::F64Sub => self.binary(F64, "sub"),
            O::F64Mul => self.binary(F64, "mul"),
            O::F64Div => self.binary(F64, "div"),
            O::F64Neg => self.unary(F64, "neg"),
            O::F64Sqrt => self.unary(F64, "sqrt"),
            O::F64Floor => self.unary(F64, "floor"),
            O::F64Ceil => self.unary(F64, "ceil"),
            O::F64Trunc => self.unary(F64, "ftrunc"),
            O::F64Nearest => self.unary(F64, "rint"),
            O::F32Abs | O::F64Abs => self.absolute(),
            O::F32Copysign | O::F64Copysign => self.copy_sign(),
            O::F32Min | O::F64Min => self.extreme(true),
            O::F32Max | O::F64Max => self.extreme(false),

            O::I32Load { memarg } => self.load(memarg, "loadw", I32),
            O::I32Load8S { memarg } => self.load(memarg, "loadsb", I32),
            O::I32Load8U { memarg } => self.load(memarg, "loadub", I32),
            O::I32Load16S { memarg } => self.load(memarg, "loadsh", I32),
            O::I32Load16U { memarg } => self.load(memarg, "loaduh", I32),
            O::I64Load { memarg } => self.load(memarg, "loadl", I64),
            O::I64Load8S { memarg } => self.load(memarg, "loadsb", I64),
            O::I64Load8U { memarg } => self.load(memarg, "loadub", I64),
            O::I64Load16S { memarg } => self.load(memarg, "loadsh", I64),
            O::I64Load16U { memarg } => self.load(memarg, "loaduh", I64),
            O::I64Load32S { memarg } => self.load(memarg, "loadsw", I64),
            O::I64Load32U { memarg } => self.load(memarg, "loaduw", I64),
            O::F32Load { memarg } => self.load(memarg, "loads", F32),
            O::F64Load { memarg } => self.load(memarg, "loadd", F64),
            O::V128Load { memarg } => self.load(memarg, "vload", V128),
            O::I32Store { memarg } | O::I64Store32 { memarg } => self.store(memarg, "storew"),
            O::I32Store8 { memarg } | O::I64Store8 { memarg } => self.store(memarg, "storeb"),
            O::I32Store16 { memarg } | O::I64Store16 { memarg } => self.store(memarg, "storeh"),
            O::I64Store { memarg } => self.store(memarg, "storel"),
            O::F32Store { memarg } => self.store(memarg, "stores"),
            O::F64Store { memarg } => self.store(memarg, "stored"),
            O::V128Store { memarg } => self.store(memarg, "vstore"),

            O::MemorySize { mem } => {
                let length = self.length(*mem);
                let pages = self.make(Class::L, "shr", &[length, Arg::Const(16)]);
                self.push_index(*mem, pages);
            }
            O::MemoryGrow { mem } => {
                let pages = self.pop();
                let pages = self.index(pages);
                let instance = self.instance();
                let old = self.request(
                    Request::MemoryGrow,
                    &[instance, Arg::Const((*mem).into()), pages],
                );
                self.push_index(*mem, old);
            }
            O::MemoryCopy { dst_mem, src_mem } => {
                let length = self.pop();
                let from = self.pop();
                let to = self.pop();
                let length = self.index(length);
                let from = self.range(*src_mem, from, length);
                let to = self.range(*dst_mem, to, length);
                let args = [to, from, length].map(|arg| (Class::L, arg));
                self.builtin(Builtin::Copy, &args, false);
            }
            O::MemoryFill { mem } => {
                let length = self.pop();
                let byte = self.pop();
                let to = self.pop();
                let length = self.index(length);
                let to = self.range(*mem, to, length);
                let args = [(Class::L, to), (Class::W, byte.arg), (Class::L, length)];
                self.builtin(Builtin::Fill, &args, false);
            }
            O::MemoryInit { data_index, mem } => {
                let args = [self.pop(), self.pop(), self.pop()].map(|v| self.index(v));
                let [length, from, to] = args;
                let instance = self.instance();
                let (mem, data) = (Arg::Const((*mem).into()), Arg::Const((*data_index).into()));
                self.request(Request::MemoryInit, &[instance, mem, data, to, from, length]);
            }
            O::DataDrop { data_index } => {
                let instance = self.instance();
                self.request(Request::DataDrop, &[instance, Arg::Const((*data_index).into())]);
            }
            O::MemoryAtomicWait32 { memarg } => {
                let args = [self.pop(), self.pop(), self.pop()].map(|v| self.index(v));
                let [timeout, expected, at] = args;
                let instance = self.instance();
                let at = self.make(Class::L, "add", &[at, Arg::Const(memarg.offset.cast_signed())]);
                let memory = Arg::Const(memarg.memory.into());
                self.push_request(Request::Wait, &[instance, memory, at, expected, timeout]);
            }
            O::MemoryAtomicNotify { memarg } => {
                let args = [self.pop(), self.pop()].map(|v| self.index(v));
                let [count, at] = args;
                let instance = self.instance();
                let at = self.make(Class::L, "add", &[at, Arg::Const(memarg.offset.cast_signed())]);
                let memory = Arg::Const(memarg.memory.into());
                self.push_request(Request::Notify, &[instance, memory, at, count]);
            }
            _ => {
                if let Some((memarg, ty, op, bytes)) = super::atomic::operator(operator) {
                    self.atomic(&memarg, ty, op, bytes);
                } else if !self.vector(operator) {
                    return Err(bad(format!("no translation of {operator:?}")));
                }
            }
        }
        Ok(())
    }

    /// Pushes a value of a memory's address type.
    fn push_index(&mut self, memory: u32, value: Arg) {
        if self.is_64(memory) {
            return self.push(ValType::I64, value);
        }
        let value = self.make(Class::W, "truncl", &[value]);
        self.push(ValType::I32, value);
    }
}

pub fn value_type(ty: wasmparser::ValType) -> Option<ValType> {
    Some(match ty {
        wasmparser::ValType::I32 => ValType::I32,
        wasmparser::ValType::I64 => ValType::I64,
        wasmparser::ValType::F32 => ValType::F32,
        wasmparser::ValType::F64 => ValType::F64,
        wasmparser::ValType::V128 => ValType::V128,
        wasmparser::ValType::Ref(_) => return None,
    })
}

/// Whether a function can run for long: it calls or repeats something.
fn repeats(body: &FunctionBody<'_>) -> Result<bool> {
    for operator in body.get_operators_reader().map_err(bad)? {
        if let Operator::Call { .. }
        | Operator::CallIndirect { .. }
        | Operator::ReturnCall { .. }
        | Operator::ReturnCallIndirect { .. } = operator.map_err(bad)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Writes the function `index`, and validates it on the way.
pub fn function<R: WasmModuleResources>(
    il: &mut Il,
    env: &Env<'_>,
    index: u32,
    body: &FunctionBody<'_>,
    validator: &mut FuncValidator<R>,
) -> Result<()> {
    let ty = env.meta.signature(index);
    let params: Vec<ValType> = ty.params().collect();
    let mut f = Func::open(il, env, Name::Func(index), &params, ty.results().next());
    f.results = ty.results().collect();
    let mut locals = body.get_locals_reader().map_err(bad)?;
    for _ in 0..locals.get_count() {
        let at = locals.original_position();
        let (count, ty) = locals.read().map_err(bad)?;
        validator.define_locals(at, count, ty).map_err(bad)?;
        let ty = value_type(ty).ok_or_else(|| bad("a local is a reference"))?;
        f.locals.extend((0..count).map(|_| ty));
    }
    f.known = vec![None; f.locals.len()];
    f.temporaries = u32::try_from(f.locals.len()).map_err(bad)?;
    f.take_heap();
    for local in params.len()..f.locals.len() {
        let ty = f.locals[local];
        let zero = if ty == ValType::V128 {
            f.make(Class::D, "vpack", &[Arg::Const(0), Arg::Const(0)])
        } else {
            Arg::Const(0)
        };
        #[allow(clippy::cast_possible_truncation, reason = "Wasm allows 50,000")]
        f.set(local as u32, Value { arg: zero, ty });
    }
    let results = f.results.clone();
    f.enter(Kind::Body, 0, &results);
    if env.epochs && repeats(body)? {
        f.at = u32::try_from(body.range().start).map_err(bad)?;
        f.check_epoch();
    }
    let mut operators = body.get_operators_reader().map_err(bad)?;
    while !operators.eof() {
        let (operator, at) = operators.read_with_offset().map_err(bad)?;
        validator.op(at, &operator).map_err(bad)?;
        f.at = u32::try_from(at).map_err(bad)?;
        f.operator(&operator)?;
    }
    operators.finish().map_err(bad)?;
    f.il.end();
    Ok(())
}

/// The bytes that each value of a buffer takes that code and the host share.
const SLOT: i64 = 16;

/// Writes the code of an import, which gives the host its arguments in a
/// buffer and takes the results from there. A direct call of an import goes
/// to the address that its instance has for it: this, or another's function.
pub fn import(il: &mut Il, env: &Env<'_>, index: u32) {
    let ty = env.meta.signature(index);
    let params: Vec<ValType> = ty.params().collect();
    let results: Vec<ValType> = ty.results().collect();
    let mut f = Func::open(il, env, Name::Func(index), &params, results.first().copied());
    f.take_heap();
    let number = f.field(env.layout.functions[index as usize] + 8);
    let slots = params.len().max(results.len()).max(1);
    let buffer = f.buffer(slots);
    for (k, ty) in (0..).zip(params) {
        let to = f.make(Class::L, "add", &[buffer, Arg::Const(SLOT * i64::from(k))]);
        f.put(Value { arg: Arg::Tmp(k), ty }, to);
    }
    f.host_call(number, buffer);
    for (k, ty) in (0..).zip(results.iter()) {
        let from = f.make(Class::L, "add", &[buffer, Arg::Const(SLOT * k)]);
        let r = f.take(*ty, from);
        f.push(*ty, r);
    }
    f.results = results;
    f.give();
    f.il.end();
}

/// Writes the code of a request, which is a call of the host too.
pub fn request(il: &mut Il, env: &Env<'_>, request: Request) {
    let params = [ValType::I64; 6];
    let mut f = Func::open(il, env, Name::Request(request), &params, Some(ValType::I64));
    f.take_heap();
    let buffer = f.buffer(params.len());
    let given = match request {
        Request::Epoch => 0,
        Request::MemoryGrow => 3,
        Request::MemoryInit => 6,
        Request::DataDrop => 2,
        Request::Wait => 5,
        Request::Notify => 4,
    };
    for k in 0..given {
        let to = f.make(Class::L, "add", &[buffer, Arg::Const(SLOT * i64::from(k))]);
        f.il.store("storel", Arg::Tmp(k), to);
    }
    f.host_call(Arg::Const((layout::REQUEST + request as u64).cast_signed()), buffer);
    let r = f.make(Class::L, "loadl", &[buffer]);
    f.il.ret(Some(r));
    f.il.end();
}

/// Writes the code that the host calls a function of `index`'s type by: it
/// takes the arguments from a buffer and leaves the results there.
pub fn entry(il: &mut Il, env: &Env<'_>, index: u32) {
    let ty = &env.meta.types[index as usize];
    let mut f = Func::open(il, env, Name::Entry(index), &[ValType::I64; 2], None);
    let (callee, buffer) = (Arg::Tmp(0), Arg::Tmp(1));
    f.take_heap();
    for (k, ty) in (0..).zip(ty.params()) {
        let from = f.make(Class::L, "add", &[buffer, Arg::Const(SLOT * k)]);
        let r = f.take(ty, from);
        f.push(ty, r);
    }
    f.call(callee, ty);
    for (k, value) in (0..).zip(std::mem::take(&mut f.stack)) {
        let to = f.make(Class::L, "add", &[buffer, Arg::Const(SLOT * k)]);
        f.put(value, to);
    }
    f.il.ret(None);
    f.il.end();
}

impl Func<'_, '_> {
    /// A buffer in the function's frame, which its first block makes.
    fn buffer(&mut self, slots: usize) -> Arg {
        let bytes = SLOT * i64::try_from(slots).unwrap_or(i64::MAX / SLOT);
        self.make(Class::L, "alloc16", &[Arg::Const(bytes)])
    }

    /// Leaves for the host, which answers in `buffer`.
    fn host_call(&mut self, number: Arg, buffer: Arg) {
        let callee = self.field(layout::HOST_CALL);
        let args = [self.heap, number, buffer].map(|arg| (Class::L, arg));
        self.il.call(None, callee, &args);
    }
}
