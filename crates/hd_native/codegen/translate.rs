//! Writes a stage's Wasm module as Rust source.
//!
//! A value on Wasm's operand stack becomes the text of the expression that
//! makes it, and is bound to a variable only where evaluating it later could
//! differ: a load and a call are bound where they stand, and an expression
//! that reads a local before the local is set. Wasm's control is structured,
//! so a `block` is a labelled block, a `loop` a labelled loop and a branch a
//! `break` or a `continue`. rustc's optimizer does the rest.
//!
//! Prior art: wasm2c, which Zig's bootstrap and Firefox's `RLBox` compile, and
//! w2c2. They write C, and find the control's shape with `goto`. Rust needs
//! no compiler that a build of `hd` does not have.
//!
//! An instruction that a stage does not use yet is an error that names it,
//! so a module that outgrows this file fails the build.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use super::names;
use wasmparser::{
    BlockType, ConstExpr, DataKind, ElementItems, ElementKind, FuncType, FunctionBody, MemArg,
    Operator, Parser, Payload, TypeRef, ValType,
};

/// The crates' sources: the context and each part, by file name.
pub struct Sources {
    /// The globals, the table's name, and the small functions, which each part
    /// has copies of to inline.
    pub small: Functions,
    /// The others, in parts of about the same size.
    pub parts: Vec<Functions>,
    /// The table, the data segments and the entries.
    pub root: String,
    /// The data segments' bytes, by the order in which `root` names them.
    pub data: Vec<Vec<u8>>,
}

/// A crate of functions.
pub struct Functions {
    /// What they use, which the crate's own file holds.
    pub head: String,
    /// The functions, in files of [`FILE`] bytes or little more, unless one
    /// function is longer.
    pub files: Vec<String>,
}

/// The size of a file of functions. `rustc` copies the whole file that an
/// expression in needless parentheses is in, twice for each of them, also where
/// no lint is on (`UnusedDelimLint`, `SourceMap::span_to_prev_source`). A
/// part's 9 MB in one file took 49 processor seconds, half of them for that,
/// and 24 in files of this size, with the same machine code.
const FILE: usize = 64 << 10;

impl Functions {
    fn new() -> Functions {
        Functions {
            head: String::new(),
            files: Vec::new(),
        }
    }

    /// The file that the next function goes into.
    fn file(&mut self) -> &mut String {
        if self.files.last().is_none_or(|file| file.len() >= FILE) {
            self.files.push(String::new());
        }
        self.files.last_mut().expect("a file")
    }
}

/// The imports a stage may have, which `rt.rs` serves.
const IMPORTS: [&str; 9] = [
    "answer",
    "ask",
    "bytes",
    "string_lower",
    "string_upper",
    "hash_seed",
    "path_is_windows",
    "panic",
    "stderr",
];

struct Global {
    ty: ValType,
    start: String,
    constant: bool,
}

#[derive(Default)]
struct Module<'a> {
    /// The stage's name, which each of its symbols has.
    stage: &'a str,
    types: Vec<FuncType>,
    /// The type of each function, the imports first.
    functions: Vec<u32>,
    imports: Vec<&'a str>,
    globals: Vec<Global>,
    bodies: Vec<FunctionBody<'a>>,
    elements: Vec<(u32, Vec<u32>)>,
    data: Vec<(u32, &'a [u8])>,
    slots: u64,
    /// The first pages of the heap and of the exchange buffer.
    pages: Vec<u64>,
    entries: BTreeMap<&'a str, u32>,
    /// What the source calls the functions, by their index.
    sources: BTreeMap<u32, &'a str>,
    /// The symbols of those with a body, by their place (`names.rs`).
    symbols: Vec<String>,
    /// The functions that never return ([`endless`]).
    endless: BTreeSet<u32>,
}

pub type Result<T, E = String> = std::result::Result<T, E>;

pub fn bad(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn constant(expression: &ConstExpr<'_>) -> Result<String> {
    match expression.get_operators_reader().read().map_err(bad)? {
        Operator::I32Const { value } => Ok(format!("{}u32", value.cast_unsigned())),
        Operator::I64Const { value } => Ok(format!("{}u64", value.cast_unsigned())),
        other => Err(format!("a global or a segment starts at {other:?}")),
    }
}

fn offset(expression: &ConstExpr<'_>) -> Result<u32> {
    match expression.get_operators_reader().read().map_err(bad)? {
        Operator::I32Const { value } => Ok(value.cast_unsigned()),
        other => Err(format!("a segment starts at {other:?}")),
    }
}

fn read(wasm: &[u8]) -> Result<Module<'_>> {
    let mut m = Module::default();
    for payload in Parser::new(0).parse_all(wasm) {
        match payload.map_err(bad)? {
            Payload::TypeSection(section) => {
                for ty in section.into_iter_err_on_gc_types() {
                    m.types.push(ty.map_err(bad)?);
                }
            }
            Payload::ImportSection(section) => {
                for import in section.into_imports() {
                    let import = import.map_err(bad)?;
                    let TypeRef::Func(ty) = import.ty else {
                        return Err(format!("it imports `{}`, no function", import.name));
                    };
                    if !IMPORTS.contains(&import.name) {
                        return Err(format!("it imports `{}.{}`", import.module, import.name));
                    }
                    m.functions.push(ty);
                    m.imports.push(import.name);
                }
            }
            Payload::FunctionSection(section) => {
                for ty in section {
                    m.functions.push(ty.map_err(bad)?);
                }
            }
            Payload::MemorySection(section) => {
                for memory in section {
                    let memory = memory.map_err(bad)?;
                    // `memory.grow` in `rt.rs` knows no other limit.
                    if memory.maximum.is_some_and(|most| most < 1 << 16) {
                        return Err("it limits a memory".to_owned());
                    }
                    m.pages.push(memory.initial);
                }
            }
            Payload::TableSection(section) => {
                for table in section {
                    m.slots = table.map_err(bad)?.ty.initial;
                }
            }
            Payload::GlobalSection(section) => {
                for global in section {
                    let global = global.map_err(bad)?;
                    m.globals.push(Global {
                        ty: global.ty.content_type,
                        start: constant(&global.init_expr)?,
                        constant: !global.ty.mutable,
                    });
                }
            }
            Payload::ExportSection(section) => {
                for export in section {
                    let export = export.map_err(bad)?;
                    m.entries.insert(export.name, export.index);
                }
            }
            Payload::ElementSection(section) => {
                for element in section {
                    let element = element.map_err(bad)?;
                    let (ElementKind::Active { offset_expr, .. }, ElementItems::Functions(items)) =
                        (element.kind, element.items)
                    else {
                        return Err("a table's segment is not of functions".to_owned());
                    };
                    let functions = items.into_iter().collect::<Result<_, _>>().map_err(bad)?;
                    m.elements.push((offset(&offset_expr)?, functions));
                }
            }
            Payload::DataSection(section) => {
                for data in section {
                    let data = data.map_err(bad)?;
                    let DataKind::Active {
                        memory_index: 0,
                        offset_expr,
                    } = data.kind
                    else {
                        return Err("a data segment is not of the heap".to_owned());
                    };
                    m.data.push((offset(&offset_expr)?, data.data));
                }
            }
            Payload::CustomSection(section) if section.name() == "hd.positions" => {
                m.sources = names::sources(section.data())?;
            }
            Payload::StartSection { .. } => return Err("it has a start function".to_owned()),
            Payload::CodeSectionEntry(body) => m.bodies.push(body),
            _ => {}
        }
    }
    if m.pages.len() != 2 {
        return Err(format!(
            "it has {} memories, not a heap and a buffer",
            m.pages.len()
        ));
    }
    Ok(m)
}

fn rust(ty: ValType) -> Result<&'static str> {
    Ok(match ty {
        ValType::I32 => "u32",
        ValType::I64 => "u64",
        ValType::F32 => "f32",
        ValType::F64 => "f64",
        ValType::V128 => "V",
        ValType::Ref(_) => return Err("it holds a reference in a local".to_owned()),
    })
}

/// The Rust type of a function's results. Two are [`Two`](super::rt), with a
/// register for each in C's calls, where a pair of `u32` has one for both.
fn results(types: &[ValType]) -> Result<String> {
    let names = types
        .iter()
        .map(|ty| rust(*ty))
        .collect::<Result<Vec<_>>>()?;
    Ok(match names.as_slice() {
        [] => String::new(),
        [one] => format!(" -> {one}"),
        [a, b] => format!(" -> Two<{}, {}>", wide(a), wide(b)),
        many => format!(" -> ({})", many.join(", ")),
    })
}

/// The type that one of two results has in [`Two`](super::rt).
fn wide(ty: &str) -> &str {
    if ty == "u32" { "u64" } else { ty }
}

/// The value of a function with the results `values`, of types `types`.
fn given(values: &[String], types: &[ValType]) -> Result<String> {
    Ok(match (values, types) {
        ([], _) => String::new(),
        ([one], _) => one.clone(),
        ([a, b], [left, right]) => {
            let (left, right) = (wide(rust(*left)?), wide(rust(*right)?));
            format!("Two({a} as {left}, {b} as {right})")
        }
        (many, _) => format!("({})", many.join(", ")),
    })
}

impl Module<'_> {
    /// The symbol of `function`, by which the stage's other crates link to it.
    fn name(&self, function: u32) -> &str {
        &self.symbols[function as usize - self.imports.len()]
    }

    fn signature(&self, function: u32) -> &FuncType {
        &self.types[self.functions[function as usize] as usize]
    }

    /// The first type equal to `ty`, which a call through the table compares.
    fn canonical(&self, ty: u32) -> usize {
        let own = &self.types[ty as usize];
        self.types
            .iter()
            .position(|other| other == own)
            .unwrap_or(ty as usize)
    }

    /// `function`'s declaration, with `mutable` before each parameter's name.
    fn declaration(&self, function: u32, mutable: &str) -> Result<String> {
        let ty = self.signature(function);
        let mut out = format!("fn {}(heap: *mut u8", self.name(function));
        for (index, param) in ty.params().iter().enumerate() {
            let _ = write!(out, ", {mutable}l{index}: {}", rust(*param)?);
        }
        out.push(')');
        if self.endless.contains(&function) {
            out.push_str(" -> !");
        } else {
            out.push_str(&results(ty.results())?);
        }
        Ok(out)
    }
}

/// A value of the operand stack.
#[derive(Clone)]
struct Value {
    /// The expression, which has no effect. A condition's is a `bool`.
    text: String,
    ty: ValType,
    /// The locals it reads.
    locals: Vec<u32>,
    condition: bool,
}

impl Value {
    /// A variable or a constant, which nothing changes.
    fn fixed(ty: ValType, text: String) -> Value {
        Value {
            text,
            ty,
            locals: Vec::new(),
            condition: false,
        }
    }

    fn number(&self) -> String {
        if self.condition {
            format!("(({}) as u32)", self.text)
        } else {
            self.text.clone()
        }
    }

    fn truth(&self) -> String {
        if self.condition {
            self.text.clone()
        } else {
            format!("{} != 0", self.text)
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Function,
    Block,
    Loop,
    If,
}

struct Frame {
    kind: Kind,
    label: u32,
    results: Vec<ValType>,
    /// The operands below it.
    height: usize,
}

/// The context's first part, which a stop needs.
const BASE: &str = "c(heap).cast()";
/// That after the operands of a helper that may stop.
const OR_STOP: &str = ", c(heap).cast()";

/// One function's text.
struct Writer<'a> {
    module: &'a Module<'a>,
    locals: Vec<ValType>,
    out: String,
    stack: Vec<Value>,
    frames: Vec<Frame>,
    /// How many variables and labels have a number.
    numbered: u32,
    /// The functions it calls.
    calls: BTreeSet<u32>,
    /// The code here cannot run, inside this many blocks that cannot either.
    dead: Option<u32>,
}

/// The longest expression that is not bound to a variable, in bytes. It
/// bounds the text of one that a block's branches repeat.
const LONGEST: usize = 160;

macro_rules! line {
    ($writer:expr, $($text:tt)*) => {{
        let _ = writeln!($writer.out, $($text)*);
    }};
}

impl Writer<'_> {
    fn number(&mut self) -> u32 {
        self.numbered += 1;
        self.numbered
    }

    /// Binds `text`, whose value or effect belongs here.
    fn bind(&mut self, ty: ValType, text: &str) {
        let variable = self.number();
        line!(self, "let v{variable} = {text};");
        self.stack.push(Value::fixed(ty, format!("v{variable}")));
    }

    /// Pushes the expression `text` over `from`.
    fn push(&mut self, ty: ValType, text: String, condition: bool, from: &[&Value]) {
        let read: BTreeSet<u32> = from.iter().flat_map(|v| v.locals.iter().copied()).collect();
        let long = text.len() > LONGEST;
        let value = Value {
            text,
            ty,
            locals: read.into_iter().collect(),
            condition,
        };
        if long {
            let number = value.number();
            self.bind(ty, &number);
        } else {
            self.stack.push(value);
        }
    }

    fn pop(&mut self) -> Result<Value> {
        self.stack
            .pop()
            .ok_or_else(|| "its operand stack is empty".to_owned())
    }

    /// Binds the operands that `which` picks.
    fn settle(&mut self, which: impl Fn(&Value) -> bool) {
        for at in 0..self.stack.len() {
            if which(&self.stack[at]) {
                let variable = self.number();
                line!(self, "let v{variable} = {};", self.stack[at].number());
                self.stack[at] = Value::fixed(self.stack[at].ty, format!("v{variable}"));
            }
        }
    }

    /// Opens a block of `kind`, whose results are variables that its end and
    /// each branch to it set.
    fn open(&mut self, kind: Kind, ty: BlockType) -> Result<u32> {
        self.settle(|value| !value.locals.is_empty());
        let results = match ty {
            BlockType::Empty => Vec::new(),
            BlockType::Type(ty) => vec![ty],
            BlockType::FuncType(ty) => {
                let ty = &self.module.types[ty as usize];
                if !ty.params().is_empty() {
                    return Err("a block takes operands".to_owned());
                }
                ty.results().to_vec()
            }
        };
        let label = self.number();
        for (index, ty) in results.iter().enumerate() {
            line!(self, "let r{label}_{index}: {};", rust(*ty)?);
        }
        let height = self.stack.len();
        self.frames.push(Frame {
            kind,
            label,
            results,
            height,
        });
        Ok(label)
    }

    /// The branch to the block `depth` out, which takes its results from the
    /// top of the stack and leaves them there.
    fn branch(&self, depth: u32) -> Result<String> {
        let frame = &self.frames[self.frames.len() - 1 - depth as usize];
        if frame.kind == Kind::Loop {
            return Ok(format!("continue 'b{};", frame.label));
        }
        let given = &self.stack[self.stack.len() - frame.results.len()..];
        if frame.kind == Kind::Function {
            let values: Vec<String> = given.iter().map(Value::number).collect();
            return Ok(format!("return {};", self::given(&values, &frame.results)?));
        }
        let mut out = String::new();
        for (index, value) in given.iter().enumerate() {
            let _ = write!(out, "r{}_{index} = {}; ", frame.label, value.number());
        }
        let _ = write!(out, "break 'b{};", frame.label);
        Ok(out)
    }

    fn leave(&mut self, depth: u32) -> Result<()> {
        let text = self.branch(depth)?;
        line!(self, "{text}");
        self.dead = Some(0);
        Ok(())
    }

    /// Gives the innermost block its results, where control reaches its end.
    fn fall(&mut self) -> Result<()> {
        if self.dead.is_some() {
            return Ok(());
        }
        let Some(frame) = self.frames.last() else {
            return Ok(());
        };
        let given = &self.stack[self.stack.len() - frame.results.len()..];
        let values: Vec<String> = given.iter().map(Value::number).collect();
        if frame.kind == Kind::Function {
            let value = self::given(&values, &frame.results)?;
            line!(self, "{value}");
            return Ok(());
        }
        let label = frame.label;
        for (index, value) in values.iter().enumerate() {
            line!(self, "r{label}_{index} = {value};");
        }
        Ok(())
    }

    fn close(&mut self) -> Result<()> {
        let falls = self.dead.is_none();
        self.fall()?;
        self.dead = None;
        let Some(frame) = self.frames.pop() else {
            return Ok(());
        };
        match frame.kind {
            Kind::Function | Kind::Block => self.out.push_str("}\n"),
            Kind::If => self.out.push_str("}}\n"),
            Kind::Loop if falls => line!(self, "break 'b{};\n}}", frame.label),
            Kind::Loop => self.out.push_str("}\n"),
        }
        if frame.kind == Kind::Function {
            return Ok(());
        }
        self.stack.truncate(frame.height);
        for (index, ty) in frame.results.iter().enumerate() {
            self.stack
                .push(Value::fixed(*ty, format!("r{}_{index}", frame.label)));
        }
        Ok(())
    }

    /// The address of a load or a store.
    fn place(&mut self, at: MemArg) -> Result<String> {
        let base = memory(at.memory);
        let address = self.pop()?.number();
        Ok(match at.offset {
            0 => format!("{base}.add({address} as usize)"),
            offset => format!("{base}.add({address} as usize + {offset})"),
        })
    }

    fn load(&mut self, at: MemArg, stored: &str, ty: ValType) -> Result<()> {
        let place = self.place(at)?;
        let cast = match (stored.as_bytes()[0], rust(ty)?) {
            (_, loaded) if loaded == stored => String::new(),
            // The sign is that of the stored width.
            (b'i', "u32") => " as i32 as u32".to_owned(),
            (b'i', "u64") => " as i64 as u64".to_owned(),
            (_, loaded) => format!(" as {loaded}"),
        };
        self.bind(
            ty,
            &format!("({place} as *const {stored}).read_unaligned(){cast}"),
        );
        Ok(())
    }

    fn store(&mut self, at: MemArg, stored: &str) -> Result<()> {
        let value = self.pop()?;
        let place = self.place(at)?;
        let cast = if rust(value.ty)? == stored {
            String::new()
        } else {
            format!(" as {stored}")
        };
        let value = value.number();
        line!(
            self,
            "({place} as *mut {stored}).write_unaligned({value}{cast});"
        );
        Ok(())
    }

    fn unary(&mut self, ty: ValType, before: &str, after: &str) -> Result<()> {
        let a = self.pop()?;
        self.push(ty, format!("({before}{}{after})", a.number()), false, &[&a]);
        Ok(())
    }

    fn binary(&mut self, ty: ValType, operator: &str) -> Result<()> {
        let (b, a) = (self.pop()?, self.pop()?);
        self.push(
            ty,
            format!("({} {operator} {})", a.number(), b.number()),
            false,
            &[&a, &b],
        );
        Ok(())
    }

    /// A shift or a rotation, whose count Wasm masks.
    fn shift(&mut self, ty: ValType, before: &str, between: &str, after: &str) -> Result<()> {
        let (b, a) = (self.pop()?, self.pop()?);
        let mask = if ty == ValType::I32 { 31 } else { 63 };
        let text = format!(
            "({before}{}{between}({} & {mask}){after})",
            a.number(),
            b.number()
        );
        self.push(ty, text, false, &[&a, &b]);
        Ok(())
    }

    /// A comparison of the operands as `cast`.
    fn compare(&mut self, operator: &str, cast: &str) -> Result<()> {
        let (b, a) = (self.pop()?, self.pop()?);
        let (left, right) = (a.number(), b.number());
        let text = if cast.is_empty() {
            format!("{left} {operator} {right}")
        } else {
            format!("({left} as {cast}) {operator} ({right} as {cast})")
        };
        self.push(ValType::I32, text, true, &[&a, &b]);
        Ok(())
    }

    fn arguments(&mut self, count: usize) -> Result<Vec<String>> {
        let first = (self.stack.len().checked_sub(count)).ok_or("a call lacks operands")?;
        Ok(self
            .stack
            .drain(first..)
            .map(|value| value.number())
            .collect())
    }

    /// A function of `rt.rs`, with `extra` after its operands.
    fn helper(&mut self, ty: ValType, name: &str, operands: usize, extra: &str) -> Result<()> {
        let arguments = self.arguments(operands)?.join(", ");
        self.bind(ty, &format!("{name}({arguments}{extra})"));
        Ok(())
    }

    /// Writes the call `callee(context, ..)` of a function of type `ty`.
    fn invoke(&mut self, callee: &str, context: &str, ty: &FuncType) -> Result<()> {
        let arguments = self.arguments(ty.params().len())?;
        let call = format!(
            "{callee}({})",
            [vec![context.to_owned()], arguments].concat().join(", ")
        );
        match ty.results() {
            [] => line!(self, "{call};"),
            [one] => self.bind(*one, &call),
            many => {
                let names: Vec<u32> = many.iter().map(|_| self.number()).collect();
                let bound: Vec<String> = names.iter().map(|n| format!("v{n}")).collect();
                if let [a, b] = many {
                    line!(self, "let Two({}) = {call};", bound.join(", "));
                    for (name, ty) in bound.iter().zip([a, b]) {
                        line!(self, "let {name} = {name} as {};", rust(*ty)?);
                    }
                } else {
                    line!(self, "let ({}) = {call};", bound.join(", "));
                }
                for (ty, name) in many.iter().zip(bound) {
                    self.stack.push(Value::fixed(*ty, name));
                }
            }
        }
        Ok(())
    }

    fn call(&mut self, function: u32) -> Result<()> {
        let module = self.module;
        let ty = module.signature(function);
        if let Some(import) = module.imports.get(function as usize) {
            return self.invoke(&format!("import_{import}"), BASE, ty);
        }
        self.calls.insert(function);
        if module.endless.contains(&function) {
            let arguments = self.arguments(ty.params().len())?;
            let given = [vec!["heap".to_owned()], arguments].concat().join(", ");
            line!(self, "{}({given})", module.name(function));
            self.dead = Some(0);
            return Ok(());
        }
        self.invoke(module.name(function), "heap", ty)
    }

    fn call_indirect(&mut self, ty: u32) -> Result<()> {
        let module = self.module;
        let (canonical, ty) = (module.canonical(ty), &module.types[ty as usize]);
        let slot = self.pop()?.number();
        let mut params = String::from("*mut u8");
        for param in ty.params() {
            let _ = write!(params, ", {}", rust(*param)?);
        }
        let pointer = format!("unsafe extern \"C\" fn({params}){}", results(ty.results())?);
        let found = format!(
            "slot(&hd_{}_table, {slot}, {canonical}, {BASE})",
            module.stage
        );
        self.invoke(
            &format!("transmute::<*const (), {pointer}>({found})"),
            "heap",
            ty,
        )
    }

    /// A call whose result is the function's. Its frame stays until the
    /// callee returns: Rust promises no tail call.
    fn returned(&mut self) -> Result<()> {
        let outermost = u32::try_from(self.frames.len() - 1).unwrap_or(u32::MAX);
        self.leave(outermost)
    }

    /// Whether the operator at hand cannot run, and only its blocks count.
    fn skips(&mut self, operator: &Operator<'_>) -> bool {
        let Some(depth) = &mut self.dead else {
            return false;
        };
        match operator {
            Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => *depth += 1,
            Operator::End | Operator::Else if *depth == 0 => return false,
            Operator::End => *depth -= 1,
            _ => {}
        }
        true
    }

    fn operator(&mut self, operator: &Operator<'_>) -> Result<()> {
        if self.skips(operator) {
            return Ok(());
        }
        if self.control(operator)? || self.integer(operator)? || self.memory(operator)? {
            return Ok(());
        }
        if self.float(operator)? || self.vector(operator)? {
            return Ok(());
        }
        Err(format!("no translation of {operator:?}"))
    }

    fn control(&mut self, operator: &Operator<'_>) -> Result<bool> {
        match *operator {
            Operator::Nop => {}
            Operator::Unreachable => {
                line!(self, "trap({BASE}, \"it came to an `unreachable`\");");
                self.dead = Some(0);
            }
            Operator::Block { blockty } => {
                let label = self.open(Kind::Block, blockty)?;
                line!(self, "'b{label}: {{");
            }
            Operator::Loop { blockty } => {
                let label = self.open(Kind::Loop, blockty)?;
                line!(self, "'b{label}: loop {{");
            }
            Operator::If { blockty } => {
                let condition = self.pop()?.truth();
                let label = self.open(Kind::If, blockty)?;
                line!(self, "'b{label}: {{ if {condition} {{");
            }
            Operator::Else => {
                self.fall()?;
                self.dead = None;
                let height = self.frames.last().map_or(0, |frame| frame.height);
                self.stack.truncate(height);
                self.out.push_str("} else {\n");
            }
            Operator::End => self.close()?,
            Operator::Br { relative_depth } => self.leave(relative_depth)?,
            Operator::BrIf { relative_depth } => {
                let condition = self.pop()?.truth();
                let branch = self.branch(relative_depth)?;
                line!(self, "if {condition} {{ {branch} }}");
            }
            Operator::BrTable { ref targets } => {
                let index = self.pop()?.number();
                let mut arms: BTreeMap<u32, Vec<String>> = BTreeMap::new();
                for (case, target) in targets.targets().enumerate() {
                    let target = target.map_err(bad)?;
                    if target != targets.default() {
                        arms.entry(target).or_default().push(case.to_string());
                    }
                }
                line!(self, "match {index} {{");
                for (target, cases) in arms {
                    let branch = self.branch(target)?;
                    line!(self, "{} => {{ {branch} }}", cases.join(" | "));
                }
                let branch = self.branch(targets.default())?;
                line!(self, "_ => {{ {branch} }}\n}}");
                self.dead = Some(0);
            }
            Operator::Return => self.returned()?,
            Operator::Call { function_index } => self.call(function_index)?,
            Operator::ReturnCall { function_index } => {
                self.call(function_index)?;
                if self.dead.is_none() {
                    self.returned()?;
                }
            }
            Operator::CallIndirect {
                type_index,
                table_index: 0,
            } => {
                self.call_indirect(type_index)?;
            }
            Operator::ReturnCallIndirect {
                type_index,
                table_index: 0,
            } => {
                self.call_indirect(type_index)?;
                self.returned()?;
            }
            Operator::Drop => {
                self.pop()?;
            }
            Operator::Select => {
                let (c, b, a) = (self.pop()?, self.pop()?, self.pop()?);
                let text = format!(
                    "(if {} {{ {} }} else {{ {} }})",
                    c.truth(),
                    a.number(),
                    b.number()
                );
                self.push(a.ty, text, false, &[&a, &b, &c]);
            }
            Operator::LocalGet { local_index } => self.local(local_index),
            Operator::LocalSet { local_index } => self.set(local_index)?,
            Operator::LocalTee { local_index } => {
                self.set(local_index)?;
                self.local(local_index);
            }
            Operator::GlobalGet { global_index } => {
                let global = &self.module.globals[global_index as usize];
                if global.constant {
                    self.stack
                        .push(Value::fixed(global.ty, global.start.clone()));
                } else {
                    self.bind(global.ty, &format!("(*c(heap)).g{global_index}"));
                }
            }
            Operator::GlobalSet { global_index } => {
                let value = self.pop()?.number();
                line!(self, "(*c(heap)).g{global_index} = {value};");
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn local(&mut self, local: u32) {
        let mut value = Value::fixed(self.locals[local as usize], format!("l{local}"));
        value.locals.push(local);
        self.stack.push(value);
    }

    fn set(&mut self, local: u32) -> Result<()> {
        let value = self.pop()?.number();
        self.settle(|value| value.locals.contains(&local));
        line!(self, "l{local} = {value};");
        Ok(())
    }

    fn integer(&mut self, operator: &Operator<'_>) -> Result<bool> {
        use ValType::{I32, I64};
        match operator {
            Operator::I32Const { value } => {
                let text = format!("{}u32", value.cast_unsigned());
                self.stack.push(Value::fixed(I32, text));
            }
            Operator::I64Const { value } => {
                let text = format!("{}u64", value.cast_unsigned());
                self.stack.push(Value::fixed(I64, text));
            }
            Operator::I32Add => self.binary(I32, "+")?,
            Operator::I32Sub => self.binary(I32, "-")?,
            Operator::I32Mul => self.binary(I32, "*")?,
            Operator::I32And => self.binary(I32, "&")?,
            Operator::I32Or => self.binary(I32, "|")?,
            Operator::I32Xor => self.binary(I32, "^")?,
            Operator::I64Add => self.binary(I64, "+")?,
            Operator::I64Sub => self.binary(I64, "-")?,
            Operator::I64Mul => self.binary(I64, "*")?,
            Operator::I64And => self.binary(I64, "&")?,
            Operator::I64Or => self.binary(I64, "|")?,
            Operator::I64Xor => self.binary(I64, "^")?,
            Operator::I32DivU => self.helper(I32, "div_u32", 2, OR_STOP)?,
            Operator::I32RemU => self.helper(I32, "rem_u32", 2, OR_STOP)?,
            Operator::I32DivS => self.helper(I32, "div_i32", 2, OR_STOP)?,
            Operator::I32RemS => self.helper(I32, "rem_i32", 2, OR_STOP)?,
            Operator::I64DivU => self.helper(I64, "div_u64", 2, OR_STOP)?,
            Operator::I64RemU => self.helper(I64, "rem_u64", 2, OR_STOP)?,
            Operator::I64DivS => self.helper(I64, "div_i64", 2, OR_STOP)?,
            Operator::I64RemS => self.helper(I64, "rem_i64", 2, OR_STOP)?,
            Operator::I32Shl => self.shift(I32, "", " << ", "")?,
            Operator::I32ShrU => self.shift(I32, "", " >> ", "")?,
            Operator::I32ShrS => self.shift(I32, "(", " as i32 >> ", ") as u32")?,
            Operator::I32Rotl => self.shift(I32, "", ".rotate_left(", ")")?,
            Operator::I32Rotr => self.shift(I32, "", ".rotate_right(", ")")?,
            Operator::I64Shl => self.shift(I64, "", " << ", "")?,
            Operator::I64ShrU => self.shift(I64, "", " >> ", "")?,
            Operator::I64ShrS => self.shift(I64, "(", " as i64 >> ", ") as u64")?,
            Operator::I64Rotl => self.shift(I64, "", ".rotate_left((", ") as u32)")?,
            Operator::I64Rotr => self.shift(I64, "", ".rotate_right((", ") as u32)")?,
            Operator::I32Eqz => {
                let a = self.pop()?;
                let text = if a.condition {
                    format!("!({})", a.text)
                } else {
                    format!("{} == 0", a.text)
                };
                self.push(I32, text, true, &[&a]);
            }
            Operator::I64Eqz => {
                let a = self.pop()?;
                self.push(I32, format!("{} == 0", a.text), true, &[&a]);
            }
            Operator::I32Eq | Operator::I64Eq => self.compare("==", "")?,
            Operator::I32Ne | Operator::I64Ne => self.compare("!=", "")?,
            Operator::I32LtU | Operator::I64LtU => self.compare("<", "")?,
            Operator::I32LeU | Operator::I64LeU => self.compare("<=", "")?,
            Operator::I32GtU | Operator::I64GtU => self.compare(">", "")?,
            Operator::I32GeU | Operator::I64GeU => self.compare(">=", "")?,
            Operator::I32LtS => self.compare("<", "i32")?,
            Operator::I32LeS => self.compare("<=", "i32")?,
            Operator::I32GtS => self.compare(">", "i32")?,
            Operator::I32GeS => self.compare(">=", "i32")?,
            Operator::I64LtS => self.compare("<", "i64")?,
            Operator::I64LeS => self.compare("<=", "i64")?,
            Operator::I64GtS => self.compare(">", "i64")?,
            Operator::I64GeS => self.compare(">=", "i64")?,
            Operator::I32WrapI64 => self.unary(I32, "", " as u32")?,
            Operator::I64ExtendI32U => self.unary(I64, "", " as u64")?,
            Operator::I64ExtendI32S | Operator::I64Extend32S => {
                self.unary(I64, "", " as i32 as i64 as u64")?;
            }
            Operator::I32Extend8S => self.unary(I32, "", " as i8 as i32 as u32")?,
            Operator::I32Extend16S => self.unary(I32, "", " as i16 as i32 as u32")?,
            Operator::I64Extend8S => self.unary(I64, "", " as i8 as i64 as u64")?,
            Operator::I64Extend16S => self.unary(I64, "", " as i16 as i64 as u64")?,
            Operator::I32Clz => self.unary(I32, "", ".leading_zeros()")?,
            Operator::I32Ctz => self.unary(I32, "", ".trailing_zeros()")?,
            Operator::I32Popcnt => self.unary(I32, "", ".count_ones()")?,
            Operator::I64Clz => self.unary(I64, "", ".leading_zeros() as u64")?,
            Operator::I64Ctz => self.unary(I64, "", ".trailing_zeros() as u64")?,
            Operator::I64Popcnt => self.unary(I64, "", ".count_ones() as u64")?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn memory(&mut self, operator: &Operator<'_>) -> Result<bool> {
        use ValType::{F32, F64, I32, I64, V128};
        match *operator {
            Operator::I32Load { memarg } => self.load(memarg, "u32", I32)?,
            Operator::I32Load8U { memarg } => self.load(memarg, "u8", I32)?,
            Operator::I32Load8S { memarg } => self.load(memarg, "i8", I32)?,
            Operator::I32Load16U { memarg } => self.load(memarg, "u16", I32)?,
            Operator::I32Load16S { memarg } => self.load(memarg, "i16", I32)?,
            Operator::I64Load { memarg } => self.load(memarg, "u64", I64)?,
            Operator::I64Load8U { memarg } => self.load(memarg, "u8", I64)?,
            Operator::I64Load8S { memarg } => self.load(memarg, "i8", I64)?,
            Operator::I64Load16U { memarg } => self.load(memarg, "u16", I64)?,
            Operator::I64Load16S { memarg } => self.load(memarg, "i16", I64)?,
            Operator::I64Load32U { memarg } => self.load(memarg, "u32", I64)?,
            Operator::I64Load32S { memarg } => self.load(memarg, "i32", I64)?,
            Operator::F32Load { memarg } => self.load(memarg, "f32", F32)?,
            Operator::F64Load { memarg } => self.load(memarg, "f64", F64)?,
            Operator::V128Load { memarg } => self.load(memarg, "V", V128)?,
            Operator::V128Load32Zero { memarg } => {
                self.load(memarg, "u32", I32)?;
                self.helper(V128, "low", 1, "")?;
            }
            Operator::V128Load64Zero { memarg } => {
                self.load(memarg, "u64", I64)?;
                self.helper(V128, "low", 1, "")?;
            }
            Operator::I32Store { memarg } => self.store(memarg, "u32")?,
            Operator::I64Store { memarg } => self.store(memarg, "u64")?,
            Operator::F32Store { memarg } => self.store(memarg, "f32")?,
            Operator::F64Store { memarg } => self.store(memarg, "f64")?,
            Operator::V128Store { memarg } => self.store(memarg, "V")?,
            Operator::I32Store8 { memarg } | Operator::I64Store8 { memarg } => {
                self.store(memarg, "u8")?;
            }
            Operator::I32Store16 { memarg } | Operator::I64Store16 { memarg } => {
                self.store(memarg, "u16")?;
            }
            Operator::I64Store32 { memarg } => self.store(memarg, "u32")?,
            Operator::MemorySize { mem } => {
                self.bind(I32, &format!("(*c(heap)).base.pages[{mem}]"));
            }
            Operator::MemoryGrow { mem } => {
                self.helper(I32, "(*c(heap)).base.grow", 1, &format!(", {mem}"))?;
            }
            Operator::MemoryCopy { dst_mem, src_mem } => {
                let (count, from, to) = (
                    self.pop()?.number(),
                    self.pop()?.number(),
                    self.pop()?.number(),
                );
                let (into, of) = (memory(dst_mem), memory(src_mem));
                line!(
                    self,
                    "copy({of}.add({from} as usize), {into}.add({to} as usize), {count} as usize);"
                );
            }
            Operator::MemoryFill { mem } => {
                let (count, byte, to) = (
                    self.pop()?.number(),
                    self.pop()?.number(),
                    self.pop()?.number(),
                );
                let into = memory(mem);
                line!(
                    self,
                    "write_bytes({into}.add({to} as usize), {byte} as u8, {count} as usize);"
                );
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn float(&mut self, operator: &Operator<'_>) -> Result<bool> {
        use ValType::{F32, F64, I32, I64};
        match operator {
            Operator::F32Const { value } => {
                self.stack.push(Value::fixed(
                    F32,
                    format!("f32::from_bits({})", value.bits()),
                ));
            }
            Operator::F64Const { value } => {
                self.stack.push(Value::fixed(
                    F64,
                    format!("f64::from_bits({})", value.bits()),
                ));
            }
            Operator::F64Add => self.binary(F64, "+")?,
            Operator::F64Sub => self.binary(F64, "-")?,
            Operator::F64Mul => self.binary(F64, "*")?,
            Operator::F64Div => self.binary(F64, "/")?,
            Operator::F32Eq | Operator::F64Eq => self.compare("==", "")?,
            Operator::F32Ne | Operator::F64Ne => self.compare("!=", "")?,
            Operator::F32Lt | Operator::F64Lt => self.compare("<", "")?,
            Operator::F32Le | Operator::F64Le => self.compare("<=", "")?,
            Operator::F32Gt | Operator::F64Gt => self.compare(">", "")?,
            Operator::F32Ge | Operator::F64Ge => self.compare(">=", "")?,
            Operator::F32Abs => self.unary(F32, "", ".abs()")?,
            Operator::F64Abs => self.unary(F64, "", ".abs()")?,
            Operator::F64Neg => self.unary(F64, "-", "")?,
            Operator::F64Copysign => self.helper(F64, "f64::copysign", 2, "")?,
            Operator::F32ReinterpretI32 => self.unary(F32, "f32::from_bits(", ")")?,
            Operator::F64ReinterpretI64 => self.unary(F64, "f64::from_bits(", ")")?,
            Operator::I32ReinterpretF32 => self.unary(I32, "", ".to_bits()")?,
            Operator::I64ReinterpretF64 => self.unary(I64, "", ".to_bits()")?,
            Operator::F64ConvertI32U | Operator::F64ConvertI64U | Operator::F64PromoteF32 => {
                self.unary(F64, "", " as f64")?;
            }
            Operator::F64ConvertI32S => self.unary(F64, "", " as i32 as f64")?,
            Operator::F64ConvertI64S => self.unary(F64, "", " as i64 as f64")?,
            Operator::F32DemoteF64 | Operator::F32ConvertI32U | Operator::F32ConvertI64U => {
                self.unary(F32, "", " as f32")?;
            }
            Operator::F32ConvertI32S => self.unary(F32, "", " as i32 as f32")?,
            Operator::F32ConvertI64S => self.unary(F32, "", " as i64 as f32")?,
            // Rust's own casts saturate, and give 0 for NaN, as these do.
            Operator::I32TruncSatF64U => self.unary(I32, "", " as u32")?,
            Operator::I32TruncSatF64S => self.unary(I32, "", " as i32 as u32")?,
            Operator::I64TruncSatF64U => self.unary(I64, "", " as u64")?,
            Operator::I64TruncSatF64S => self.unary(I64, "", " as i64 as u64")?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn vector(&mut self, operator: &Operator<'_>) -> Result<bool> {
        use ValType::{I32, I64, V128};
        let (name, operands) = match operator {
            Operator::V128Const { value } => {
                self.bind(
                    V128,
                    &format!("V::of({}u128)", value.i128().cast_unsigned()),
                );
                return Ok(true);
            }
            Operator::I8x16Shuffle { lanes } => {
                self.helper(V128, "shuffle", 2, &format!(", {lanes:?}"))?;
                return Ok(true);
            }
            Operator::I32x4ExtractLane { lane } => {
                self.helper(I32, "i32x4_lane", 1, &format!(", {lane}"))?;
                return Ok(true);
            }
            Operator::I64x2ExtractLane { lane } => {
                self.helper(I64, "i64x2_lane", 1, &format!(", {lane}"))?;
                return Ok(true);
            }
            Operator::I8x16ExtractLaneU { lane } => {
                self.helper(I32, "i8x16_lane_u", 1, &format!(", {lane}"))?;
                return Ok(true);
            }
            Operator::I8x16ExtractLaneS { lane } => {
                self.helper(I32, "i8x16_lane_s", 1, &format!(", {lane}"))?;
                return Ok(true);
            }
            Operator::I16x8ExtractLaneU { lane } => {
                self.helper(I32, "i16x8_lane_u", 1, &format!(", {lane}"))?;
                return Ok(true);
            }
            Operator::I16x8ExtractLaneS { lane } => {
                self.helper(I32, "i16x8_lane_s", 1, &format!(", {lane}"))?;
                return Ok(true);
            }
            Operator::I8x16ReplaceLane { lane } => {
                self.helper(V128, "i8x16_with", 2, &format!(", {lane}"))?;
                return Ok(true);
            }
            Operator::I16x8ReplaceLane { lane } => {
                self.helper(V128, "i16x8_with", 2, &format!(", {lane}"))?;
                return Ok(true);
            }
            Operator::I32x4ReplaceLane { lane } => {
                self.helper(V128, "i32x4_with", 2, &format!(", {lane}"))?;
                return Ok(true);
            }
            Operator::I64x2ReplaceLane { lane } => {
                self.helper(V128, "i64x2_with", 2, &format!(", {lane}"))?;
                return Ok(true);
            }
            Operator::I8x16Bitmask => {
                return self.helper(I32, "i8x16_bitmask", 1, "").map(|()| true);
            }
            Operator::I16x8Bitmask => {
                return self.helper(I32, "i16x8_bitmask", 1, "").map(|()| true);
            }
            Operator::I32x4Bitmask => {
                return self.helper(I32, "i32x4_bitmask", 1, "").map(|()| true);
            }
            Operator::I64x2Bitmask => {
                return self.helper(I32, "i64x2_bitmask", 1, "").map(|()| true);
            }
            Operator::I8x16AllTrue => return self.helper(I32, "i8x16_all", 1, "").map(|()| true),
            Operator::I16x8AllTrue => return self.helper(I32, "i16x8_all", 1, "").map(|()| true),
            Operator::I32x4AllTrue => return self.helper(I32, "i32x4_all", 1, "").map(|()| true),
            Operator::I64x2AllTrue => return self.helper(I32, "i64x2_all", 1, "").map(|()| true),
            Operator::V128AnyTrue => return self.helper(I32, "any", 1, "").map(|()| true),
            Operator::I8x16Splat => ("i8x16_splat", 1),
            Operator::I16x8Splat => ("i16x8_splat", 1),
            Operator::I32x4Splat => ("i32x4_splat", 1),
            Operator::I64x2Splat => ("i64x2_splat", 1),
            Operator::I8x16Eq => ("i8x16_eq", 2),
            Operator::I8x16Ne => ("i8x16_ne", 2),
            Operator::I8x16LtU => ("i8x16_lt_u", 2),
            Operator::I8x16LtS => ("i8x16_lt_s", 2),
            Operator::I8x16GtU => ("i8x16_gt_u", 2),
            Operator::I8x16GtS => ("i8x16_gt_s", 2),
            Operator::I8x16LeU => ("i8x16_le_u", 2),
            Operator::I8x16LeS => ("i8x16_le_s", 2),
            Operator::I8x16GeU => ("i8x16_ge_u", 2),
            Operator::I8x16GeS => ("i8x16_ge_s", 2),
            Operator::I16x8Eq => ("i16x8_eq", 2),
            Operator::I16x8Ne => ("i16x8_ne", 2),
            Operator::I16x8LtU => ("i16x8_lt_u", 2),
            Operator::I16x8LtS => ("i16x8_lt_s", 2),
            Operator::I16x8GtU => ("i16x8_gt_u", 2),
            Operator::I16x8GtS => ("i16x8_gt_s", 2),
            Operator::I16x8LeU => ("i16x8_le_u", 2),
            Operator::I16x8LeS => ("i16x8_le_s", 2),
            Operator::I16x8GeU => ("i16x8_ge_u", 2),
            Operator::I16x8GeS => ("i16x8_ge_s", 2),
            Operator::I32x4Eq => ("i32x4_eq", 2),
            Operator::I32x4Ne => ("i32x4_ne", 2),
            Operator::I32x4LtU => ("i32x4_lt_u", 2),
            Operator::I32x4LtS => ("i32x4_lt_s", 2),
            Operator::I32x4GtU => ("i32x4_gt_u", 2),
            Operator::I32x4GtS => ("i32x4_gt_s", 2),
            Operator::I32x4LeU => ("i32x4_le_u", 2),
            Operator::I32x4LeS => ("i32x4_le_s", 2),
            Operator::I32x4GeU => ("i32x4_ge_u", 2),
            Operator::I32x4GeS => ("i32x4_ge_s", 2),
            Operator::I64x2Eq => ("i64x2_eq", 2),
            Operator::I64x2Ne => ("i64x2_ne", 2),
            Operator::I64x2LtS => ("i64x2_lt_s", 2),
            Operator::I64x2GtS => ("i64x2_gt_s", 2),
            Operator::I64x2LeS => ("i64x2_le_s", 2),
            Operator::I64x2GeS => ("i64x2_ge_s", 2),
            Operator::I8x16Add => ("i8x16_add", 2),
            Operator::I8x16Sub => ("i8x16_sub", 2),
            Operator::I8x16SubSatU => ("i8x16_sub_sat_u", 2),
            Operator::I8x16ShrU => ("i8x16_shr_u", 2),
            Operator::I8x16Swizzle => ("swizzle", 2),
            Operator::I16x8Mul => ("i16x8_mul", 2),
            Operator::I16x8Shl => ("i16x8_shl", 2),
            Operator::I16x8ShrU => ("i16x8_shr_u", 2),
            Operator::I32x4DotI16x8S => ("i32x4_dot_i16x8_s", 2),
            Operator::I32x4ShrU => ("i32x4_shr_u", 2),
            Operator::I64x2Add => ("i64x2_add", 2),
            Operator::I64x2Mul => ("i64x2_mul", 2),
            Operator::I64x2ShrU => ("i64x2_shr_u", 2),
            Operator::I8x16AddSatU => ("i8x16_add_sat_u", 2),
            Operator::I8x16AddSatS => ("i8x16_add_sat_s", 2),
            Operator::I8x16SubSatS => ("i8x16_sub_sat_s", 2),
            Operator::I8x16MinU => ("i8x16_min_u", 2),
            Operator::I8x16MinS => ("i8x16_min_s", 2),
            Operator::I8x16MaxU => ("i8x16_max_u", 2),
            Operator::I8x16MaxS => ("i8x16_max_s", 2),
            Operator::I16x8Add => ("i16x8_add", 2),
            Operator::I16x8Sub => ("i16x8_sub", 2),
            Operator::I16x8AddSatU => ("i16x8_add_sat_u", 2),
            Operator::I16x8AddSatS => ("i16x8_add_sat_s", 2),
            Operator::I16x8SubSatU => ("i16x8_sub_sat_u", 2),
            Operator::I16x8SubSatS => ("i16x8_sub_sat_s", 2),
            Operator::I16x8MinU => ("i16x8_min_u", 2),
            Operator::I16x8MinS => ("i16x8_min_s", 2),
            Operator::I16x8MaxU => ("i16x8_max_u", 2),
            Operator::I16x8MaxS => ("i16x8_max_s", 2),
            Operator::I32x4Add => ("i32x4_add", 2),
            Operator::I32x4Sub => ("i32x4_sub", 2),
            Operator::I32x4Mul => ("i32x4_mul", 2),
            Operator::I32x4MinU => ("i32x4_min_u", 2),
            Operator::I32x4MinS => ("i32x4_min_s", 2),
            Operator::I32x4MaxU => ("i32x4_max_u", 2),
            Operator::I32x4MaxS => ("i32x4_max_s", 2),
            Operator::I64x2Sub => ("i64x2_sub", 2),
            Operator::V128AndNot => ("and_not", 2),
            Operator::I8x16Neg => ("i8x16_neg", 1),
            Operator::I8x16Abs => ("i8x16_abs", 1),
            Operator::I8x16Shl => ("i8x16_shl", 2),
            Operator::I8x16ShrS => ("i8x16_shr_s", 2),
            Operator::I16x8Neg => ("i16x8_neg", 1),
            Operator::I16x8Abs => ("i16x8_abs", 1),
            Operator::I16x8ShrS => ("i16x8_shr_s", 2),
            Operator::I32x4Neg => ("i32x4_neg", 1),
            Operator::I32x4Abs => ("i32x4_abs", 1),
            Operator::I32x4Shl => ("i32x4_shl", 2),
            Operator::I32x4ShrS => ("i32x4_shr_s", 2),
            Operator::I64x2Neg => ("i64x2_neg", 1),
            Operator::I64x2Abs => ("i64x2_abs", 1),
            Operator::I64x2Shl => ("i64x2_shl", 2),
            Operator::I64x2ShrS => ("i64x2_shr_s", 2),
            Operator::V128Not => ("not", 1),
            Operator::I16x8ExtendLowI8x16S => ("i16x8_extend_low_s", 1),
            Operator::I16x8ExtendLowI8x16U => ("i16x8_extend_low_u", 1),
            Operator::I16x8ExtendHighI8x16S => ("i16x8_extend_high_s", 1),
            Operator::I16x8ExtendHighI8x16U => ("i16x8_extend_high_u", 1),
            Operator::I16x8ExtAddPairwiseI8x16S => ("i16x8_pairs_s", 1),
            Operator::I16x8ExtAddPairwiseI8x16U => ("i16x8_pairs_u", 1),
            Operator::I32x4ExtendLowI16x8S => ("i32x4_extend_low_s", 1),
            Operator::I32x4ExtendLowI16x8U => ("i32x4_extend_low_u", 1),
            Operator::I32x4ExtendHighI16x8S => ("i32x4_extend_high_s", 1),
            Operator::I32x4ExtendHighI16x8U => ("i32x4_extend_high_u", 1),
            Operator::I32x4ExtAddPairwiseI16x8S => ("i32x4_pairs_s", 1),
            Operator::I32x4ExtAddPairwiseI16x8U => ("i32x4_pairs_u", 1),
            Operator::I64x2ExtendLowI32x4S => ("i64x2_extend_low_s", 1),
            Operator::I64x2ExtendLowI32x4U => ("i64x2_extend_low_u", 1),
            Operator::I64x2ExtendHighI32x4S => ("i64x2_extend_high_s", 1),
            Operator::I64x2ExtendHighI32x4U => ("i64x2_extend_high_u", 1),
            Operator::I8x16NarrowI16x8S => ("i8x16_narrow_s", 2),
            Operator::I8x16NarrowI16x8U => ("i8x16_narrow_u", 2),
            Operator::I16x8NarrowI32x4S => ("i16x8_narrow_s", 2),
            Operator::I16x8NarrowI32x4U => ("i16x8_narrow_u", 2),
            Operator::V128And => ("and", 2),
            Operator::V128Or => ("or", 2),
            Operator::V128Xor => ("xor", 2),
            Operator::V128Bitselect => ("select", 3),
            _ => return Ok(false),
        };
        self.helper(V128, name, operands, "")?;
        Ok(true)
    }
}

/// The base of a memory: the heap, or the exchange buffer.
fn memory(index: u32) -> &'static str {
    if index == 0 {
        "heap"
    } else {
        "(*c(heap)).base.exchange"
    }
}

/// The functions of `m` that never return, such as the reports of a panic:
/// no end, `return` or tail call of theirs is reached. `rustc` then knows that
/// nothing follows a call of one, which it cannot find out about another
/// crate's function. Each such call had a second call behind it, for the
/// `unreachable` that hd's compiler writes there, and that `unreachable` is why
/// one pass finds them all.
///
/// One in the table is left out, as its callers expect its results' type.
///
/// cost: one pass over the bodies.
fn endless(m: &Module<'_>) -> Result<BTreeSet<u32>> {
    let called: BTreeSet<u32> = m.elements.iter().flat_map(|e| e.1.clone()).collect();
    let entries: BTreeSet<u32> = m.entries.values().copied().collect();
    let mut found = BTreeSet::new();
    for (function, body) in (0..).skip(m.imports.len()).zip(&m.bodies) {
        if !called.contains(&function) && !entries.contains(&function) && !ends(body)? {
            found.insert(function);
        }
    }
    Ok(found)
}

/// Whether control may leave `body` other than by a trap.
fn ends(body: &FunctionBody<'_>) -> Result<bool> {
    // How many blocks are open, the body's own too, and since how many of them
    // the code cannot run.
    let (mut open, mut dead) = (1u32, None);
    let mut operators = body.get_operators_reader().map_err(bad)?;
    while !operators.eof() {
        let operator = operators.read().map_err(bad)?;
        match operator {
            Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => open += 1,
            Operator::Else if dead == Some(open) => dead = None,
            Operator::End => {
                if open == 1 {
                    return Ok(dead.is_none());
                }
                if dead == Some(open) {
                    dead = None;
                }
                open -= 1;
            }
            _ if dead.is_some() => {}
            Operator::Unreachable => dead = Some(open),
            Operator::Return
            | Operator::ReturnCall { .. }
            | Operator::ReturnCallIndirect { .. } => return Ok(true),
            Operator::Br { relative_depth } | Operator::BrIf { relative_depth }
                if relative_depth + 1 == open =>
            {
                return Ok(true);
            }
            Operator::BrTable { ref targets } => {
                for target in targets.targets().chain([Ok(targets.default())]) {
                    if target.map_err(bad)? + 1 == open {
                        return Ok(true);
                    }
                }
                dead = Some(open);
            }
            Operator::Br { .. } => dead = Some(open),
            _ => {}
        }
    }
    Ok(true)
}

/// Writes `function`, whose body is `body`, and gives what it calls.
fn function(
    m: &Module<'_>,
    function: u32,
    body: &FunctionBody<'_>,
    out: &mut String,
) -> Result<BTreeSet<u32>> {
    let ty = m.signature(function);
    let mut locals = ty.params().to_vec();
    let _ = writeln!(
        out,
        "pub unsafe extern \"C\" {} {{",
        m.declaration(function, "mut ")?
    );
    for group in body.get_locals_reader().map_err(bad)? {
        let (count, ty) = group.map_err(bad)?;
        let zero = match ty {
            ValType::V128 => "V::of(0)",
            ValType::F32 | ValType::F64 => "0.0",
            _ => "0",
        };
        for _ in 0..count {
            let _ = writeln!(out, "let mut l{}: {} = {zero};", locals.len(), rust(ty)?);
            locals.push(ty);
        }
    }
    let mut writer = Writer {
        module: m,
        locals,
        out: std::mem::take(out),
        stack: Vec::new(),
        frames: vec![Frame {
            kind: Kind::Function,
            label: 0,
            results: ty.results().to_vec(),
            height: 0,
        }],
        numbered: 0,
        calls: BTreeSet::new(),
        dead: None,
    };
    let mut operators = body.get_operators_reader().map_err(bad)?;
    while !operators.eof() {
        let operator = operators.read().map_err(bad)?;
        (writer.operator(&operator)).map_err(|why| format!("function {function}: {why}"))?;
    }
    *out = writer.out;
    Ok(writer.calls)
}

/// Declares `functions`, which another crate defines.
fn externs(m: &Module<'_>, functions: impl IntoIterator<Item = u32>) -> Result<String> {
    let mut out = String::from("unsafe extern \"C\" {\n");
    for function in functions {
        let _ = writeln!(out, "pub {};", m.declaration(function, "")?);
    }
    out.push_str("}\n");
    Ok(out)
}

/// The largest body, in bytes of Wasm, of a function that every part has a
/// copy of. Without them the checker is 5% slower, and as fast as one crate
/// with them.
const SMALL: usize = 100;

/// Translates `wasm`, the module of `stage`, into `count` parts, and others for
/// the functions whose symbols are in `seldom`.
///
/// `rustc` finds a part's copy of a small function in a profile by the part's
/// name too. So a function that seldom runs leaves its part, and no other
/// moves to another one.
///
/// cost: one pass over the module, and the small functions once for each part
/// of `cold`.
pub fn translate(stage: &str, wasm: &[u8], count: usize) -> Result<Sources> {
    let mut m = read(wasm)?;
    m.stage = stage;
    let first = m.imports.len();
    let sources = (m.sources.iter())
        .filter_map(|(function, name)| Some(((*function as usize).checked_sub(first)?, *name)))
        .collect();
    let signatures = m.functions[first..].iter().map(|ty| &m.types[*ty as usize]);
    m.symbols = names::symbols(stage, &sources, signatures.zip(&m.bodies))?;
    m.endless = endless(&m)?;
    let numbered = |at: usize| u32::try_from(first + at).map_err(bad);
    let mut small_ones = Functions::new();
    let (mut small, mut calls, mut total) = (BTreeSet::new(), BTreeSet::new(), 0);
    for (at, body) in m.bodies.iter().enumerate() {
        if body.as_bytes().len() <= SMALL {
            small.insert(numbered(at)?);
            let file = small_ones.file();
            file.push_str("#[inline] ");
            calls.append(&mut function(&m, numbered(at)?, body, file)?);
        } else {
            total += body.as_bytes().len();
        }
    }
    calls.retain(|f| !small.contains(f));
    small_ones.head = globals(&m)? + &externs(&m, calls)?;
    let (mut at, mut done, mut parts) = (0, 0, Vec::new());
    for part in 1..=count {
        let (mut own, mut calls, start) = (Functions::new(), BTreeSet::new(), numbered(at)?);
        while at < m.bodies.len() && (part == count || done * count < total * part) {
            if !small.contains(&numbered(at)?) {
                let file = own.file();
                file.push_str("#[unsafe(no_mangle)] ");
                calls.append(&mut function(&m, numbered(at)?, &m.bodies[at], file)?);
                done += m.bodies[at].as_bytes().len();
            }
            at += 1;
        }
        let here = start..numbered(at)?;
        calls.retain(|f| !here.contains(f) && !small.contains(f));
        own.head = externs(&m, calls)?;
        parts.push(own);
    }
    Ok(Sources {
        small: small_ones,
        parts,
        root: root(&m, &small)?,
        data: m.data.iter().map(|d| d.1.to_vec()).collect(),
    })
}

/// The context ends where the heap starts, so a function that is given the
/// heap has both.
const CONTEXT: &str = "#[inline(always)]
pub unsafe fn c(heap: *mut u8) -> *mut C { heap.sub(size_of::<C>()).cast() }
";

/// The context's type and its first values, and the table's declaration.
fn globals(m: &Module<'_>) -> Result<String> {
    let mut context = String::from("#[repr(C)]\npub struct C {\npub base: Base,\n");
    let mut starts = String::from("pub unsafe fn start(heap: *mut u8) {\n");
    for (index, global) in m.globals.iter().enumerate().filter(|(_, g)| !g.constant) {
        let _ = writeln!(context, "pub g{index}: {},", rust(global.ty)?);
        let _ = writeln!(starts, "(*c(heap)).g{index} = {};", global.start);
    }
    Ok(format!(
        "{context}}}\n{CONTEXT}{starts}}}\nunsafe extern \"C\" {{ pub static hd_{}_table: [Slot; {}]; }}\n",
        m.stage, m.slots
    ))
}

/// The table's slots, the data segments and the entries.
fn root(m: &Module<'_>, small: &BTreeSet<u32>) -> Result<String> {
    let entry = |name: &str| {
        m.entries
            .get(name)
            .copied()
            .ok_or_else(|| format!("it exports no `{name}`"))
    };
    let (init, poll) = (entry("hd.init")?, entry("hd.poll")?);
    let mut named: BTreeSet<u32> = m
        .elements
        .iter()
        .flat_map(|e| e.1.iter().copied())
        .collect();
    named.extend([init, poll]);
    let mut out = externs(m, named.into_iter().filter(|f| !small.contains(f)))?;
    let mut slots = vec!["Slot::EMPTY".to_owned(); usize::try_from(m.slots).map_err(bad)?];
    for (start, functions) in &m.elements {
        for (index, function) in functions.iter().enumerate() {
            let ty = m.canonical(m.functions[*function as usize]);
            slots[*start as usize + index] =
                format!("Slot::of({} as *const (), {ty})", m.name(*function));
        }
    }
    let _ = writeln!(
        out,
        "#[unsafe(no_mangle)] pub static hd_{}_table: [Slot; {}] = [\n{}\n];",
        m.stage,
        m.slots,
        slots.join(",\n")
    );
    let data: Vec<String> = (m.data.iter().enumerate())
        .map(|(index, (start, _))| format!("({start}, include_bytes!(\"data{index}\"))"))
        .collect();
    let _ = writeln!(
        out,
        "pub static STAGE: Stage = Stage {{ name: {:?}, context: size_of::<C>(), \
         pages: {:?}, data: &[{}], start, init, poll }};\n\
         entry!(init, |heap, _| {{ {}(heap); 0 }});\nentry!(poll, |heap, task| {}(heap, task));",
        m.stage,
        m.pages,
        data.join(", "),
        m.name(init),
        m.name(poll)
    );
    Ok(out)
}
