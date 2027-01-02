//! Programs of host calls alone, written by hand: a file as hd's own link writes one
//! (`selfhost/src/link/write.hd`), whose `hd.init` runs some steps and whose `hd.poll`
//! gives a status.

use wasm_encoder::{CustomSection, ExportKind, ExportSection, Module};

/// The types of a number, by their bytes in a signature.
pub use wasm_encoder::ValType;

/// A step of `hd.init`, on a stack of values, as Wasm's instructions are.
#[derive(Clone, Copy, Debug)]
pub enum Do {
    I32(i32),
    /// The address and the length of these bytes, which the program shares with the test.
    Bytes(&'static [u8]),
    /// An address.
    At(usize),
    /// The address and the length of what the host replied last.
    Reply,
    /// Calls the import of that number.
    Call(u32),
    Drop,
    Set(usize),
    Get(usize),
    /// Stops the program. Nothing comes after it.
    Stop,
}

/// A function that the host gives: its module, name, parameters and results.
pub type Import<'a> = (&'a str, &'a str, &'a [ValType], &'a [ValType]);

/// What a program of `init` is besides its imports.
#[derive(Default)]
pub struct Guest<'a> {
    pub imports: &'a [Import<'a>],
    pub init: &'a [Do],
    /// What `hd.poll` gives: 0 is a program that ended well.
    pub status: i32,
    /// What runs as an instance starts, before `hd.init`.
    pub start: Option<&'a [Do]>,
    /// What `hd.wake` runs, which a program without these lacks.
    pub wake: &'a [Do],
    /// One more function that the program exports.
    pub more: Option<(&'a str, &'a [ValType], &'a [ValType], Code)>,
    /// The file's other sections.
    pub sections: &'a [(&'a str, Vec<u8>)],
}

// The operations by their numbers in `selfhost/src/low/stored.hd`.
const PARAM: u8 = 0;
const CONST: u8 = 1;
const GET: u8 = 4;
const SET: u8 = 5;
const SUB: u8 = 7;
const CALL: u8 = 70;
const RESULT: u8 = 72;
const POLL: u8 = 73;
const JUMP: u8 = 74;
const BRANCH: u8 = 75;
const RETURN: u8 = 76;
const STOP: u8 = 77;
const REPLY_PTR: u8 = 89;
const REPLY_LEN: u8 = 90;

/// The parts of a program, by their numbers in `selfhost/src/low/program.hd`.
const KNOWN: usize = 0;
const IMPORTS: usize = 1;
const EXPORTS: usize = 9;
const TEXT: usize = 10;
const SIGNATURES: usize = 14;
const FUNCTIONS: usize = 15;
const CODES: usize = 16;
const REFERS: usize = 17;
const CODE: usize = 18;
const PARTS: usize = 19;

fn small(out: &mut Vec<u8>, number: u64) {
    hd_base::leb::put(out, number);
}

fn number(ty: ValType) -> u8 {
    match ty {
        ValType::I32 => 0,
        ValType::I64 => 1,
        ValType::F32 => 2,
        ValType::F64 => 3,
        other => panic!("no host call takes {other:?}"),
    }
}

/// The code of one function (`stored` of `low/stored.hd`).
#[derive(Clone, Default)]
pub struct Code {
    ops: Vec<u8>,
    count: u64,
    variables: Vec<ValType>,
    /// The blocks after the first.
    blocks: u8,
}

impl Code {
    /// Adds an operation: its number, its type, its operands and its `imm`.
    fn add(&mut self, op: u8, ty: Option<u8>, operands: &[u64], imm: u64) -> u64 {
        let few = operands.len() < 7;
        let count = if few { operands.len() } else { 7 };
        let second = ty.map_or(0, |ty| ty + 1)
            | if imm == 0 { 0 } else { 8 }
            | u8::try_from(count << 5).expect("a count of three bits");
        self.ops.extend([op, second]);
        if !few {
            small(&mut self.ops, operands.len() as u64);
        }
        for operand in operands {
            small(&mut self.ops, self.count - operand);
        }
        if imm != 0 {
            small(&mut self.ops, imm);
        }
        self.count += 1;
        self.count - 1
    }

    /// `f(n)`, which counts `n` down to 0 and gives that. Each round polls.
    pub fn count_down() -> Code {
        let i32 = Some(number(ValType::I32));
        let mut code = Code {
            variables: vec![ValType::I32],
            blocks: 2,
            ..Code::default()
        };
        let n = code.add(PARAM, i32, &[], 0);
        code.add(SET, None, &[n], 0);
        code.add(JUMP, None, &[], 0);
        code.ops.push(1);
        code.add(POLL, None, &[], 0);
        let now = code.add(GET, i32, &[], 0);
        let one = code.add(CONST, i32, &[], 1);
        let next = code.add(SUB, i32, &[now, one], 0);
        code.add(SET, None, &[next], 0);
        code.add(BRANCH, None, &[next], 0);
        code.ops.extend([1, 2]);
        let last = code.add(GET, i32, &[], 0);
        code.add(RETURN, None, &[last], 0);
        code
    }

    fn function(self, params: &[ValType], results: &[ValType]) -> Vec<u8> {
        // It costs nothing and calls none, as far as who puts it in place knows.
        let mut out = vec![0, 0];
        for types in [params, results, &self.variables] {
            small(&mut out, types.len() as u64);
            out.extend(types.iter().map(|ty| number(*ty)));
        }
        out.push(self.blocks + 1);
        out.extend(self.ops);
        out
    }
}

/// The tables of a program as they are made.
#[derive(Default)]
struct Tables {
    parts: [Vec<u8>; PARTS],
    signatures: Vec<Vec<u8>>,
}

fn word(number: usize) -> u32 {
    u32::try_from(number).expect("a small program")
}

impl Tables {
    fn row(&mut self, part: usize, words: &[u32]) {
        self.parts[part].extend(words.iter().flat_map(|word| word.to_le_bytes()));
    }

    fn text(&mut self, text: &[u8]) -> [u32; 2] {
        let at = word(self.parts[TEXT].len());
        self.parts[TEXT].extend(text);
        [at, word(text.len())]
    }

    /// Takes the next function, which the outside knows by `index`.
    fn function(&mut self, index: usize, params: &[ValType], results: &[ValType]) {
        let byte = |ty: &ValType| match ty {
            ValType::I32 => 0x7F,
            ValType::I64 => 0x7E,
            ValType::F32 => 0x7D,
            _ => 0x7C,
        };
        let types: Vec<u8> = params.iter().chain(results).map(byte).collect();
        let [at, _] = self.text(&types);
        let shape = [at, word(params.len()), word(results.len())];
        self.row(KNOWN, &[word(index), shape[0], shape[1], shape[2]]);
        let mut named = types;
        named.push(u8::try_from(params.len()).expect("few parameters"));
        let known = self.signatures.iter().position(|own| *own == named);
        let signature = known.unwrap_or_else(|| {
            let number = word(self.signatures.len() + 1);
            self.row(SIGNATURES, &[shape[0], shape[1], shape[2], number]);
            self.signatures.push(named);
            self.signatures.len() - 1
        });
        self.row(FUNCTIONS, &[word(signature)]);
    }

    fn code(&mut self, code: &[u8], calls: &[u32]) {
        let at = word(self.parts[CODE].len());
        self.parts[CODE].extend(code);
        for callee in calls {
            self.row(REFERS, &[0, *callee, 0]);
        }
        self.row(CODES, &[at, word(code.len()), 0, word(calls.len())]);
    }
}

impl Guest<'_> {
    /// The code of a function of `steps`, and which imports it calls, a row for each
    /// call.
    fn steps(&self, steps: &[Do], params: &[ValType]) -> (Vec<u8>, Vec<u32>) {
        let (i32, i64) = (Some(number(ValType::I32)), Some(number(ValType::I64)));
        let mut code = Code::default();
        let mut calls = Vec::new();
        let mut stack = Vec::new();
        let mut held = [0; 4];
        for step in steps {
            match *step {
                Do::I32(value) => {
                    stack.push(code.add(CONST, i32, &[], value.cast_unsigned().into()));
                }
                Do::At(address) => stack.push(code.add(CONST, i64, &[], address as u64)),
                Do::Bytes(bytes) => {
                    stack.push(code.add(CONST, i64, &[], bytes.as_ptr() as u64));
                    stack.push(code.add(CONST, i64, &[], bytes.len() as u64));
                }
                Do::Reply => {
                    stack.push(code.add(REPLY_PTR, Some(5), &[], 0));
                    stack.push(code.add(REPLY_LEN, i64, &[], 0));
                }
                Do::Call(import) => {
                    let (_, _, params, results) = self.imports[import as usize];
                    let operands = stack.split_off(stack.len() - params.len());
                    let first = results.first().map(|ty| number(*ty));
                    let call = code.add(CALL, first, &operands, calls.len() as u64);
                    calls.push(import);
                    if first.is_some() {
                        stack.push(call);
                    }
                    for (index, ty) in results.iter().enumerate().skip(1) {
                        stack.push(code.add(RESULT, Some(number(*ty)), &[], index as u64));
                    }
                }
                Do::Drop => {
                    stack.pop().expect("a value");
                }
                Do::Set(to) => held[to] = stack.pop().expect("a value"),
                Do::Get(from) => stack.push(held[from]),
                Do::Stop => {
                    code.add(STOP, None, &[], 0);
                }
            }
        }
        assert!(stack.is_empty(), "the steps leave values");
        if !matches!(steps.last(), Some(Do::Stop)) {
            code.add(RETURN, None, &[], 0);
        }
        (code.function(params, &[]), calls)
    }

    /// The program's file.
    pub fn file(&self) -> Vec<u8> {
        let mut tables = Tables::default();
        for (index, (module, name, params, results)) in self.imports.iter().enumerate() {
            tables.function(index, params, results);
            let [at, size] = tables.text(module.as_bytes());
            let [name_at, name_size] = tables.text(name.as_bytes());
            tables.row(IMPORTS, &[at, size, name_at, name_size, 0]);
        }
        // Each after the imports: its name outside if it has one, its type, its code
        // and whom that calls.
        let one = &[ValType::I32][..];
        let mut functions = Vec::new();
        let (init, calls) = self.steps(self.init, &[]);
        functions.push((Some("hd.init"), &[][..], &[][..], init, calls));
        let mut poll = Code::default();
        poll.add(PARAM, Some(0), &[], 0);
        let status = poll.add(CONST, Some(0), &[], self.status.cast_unsigned().into());
        poll.add(RETURN, None, &[status], 0);
        functions.push((Some("hd.poll"), one, one, poll.function(one, one), vec![]));
        if !self.wake.is_empty() {
            let (wake, calls) = self.steps(self.wake, one);
            functions.push((Some("hd.wake"), one, &[], wake, calls));
        }
        if let Some((name, params, results, code)) = self.more.clone() {
            let code = code.function(params, results);
            functions.push((Some(name), params, results, code, vec![]));
        }
        if let Some(start) = self.start {
            let (start, calls) = self.steps(start, &[]);
            functions.push((None, &[], &[], start, calls));
        }

        let base = self.imports.len();
        let mut exports = ExportSection::new();
        for (index, (name, params, results, code, calls)) in functions.iter().enumerate() {
            tables.function(base + index, params, results);
            tables.code(code, calls);
            if let Some(name) = name {
                let [at, size] = tables.text(name.as_bytes());
                tables.row(EXPORTS, &[at, size, 0, word(base + index)]);
                exports.export(name, ExportKind::Func, word(base + index));
            }
        }
        let count = base + functions.len();
        let start = self.start.map_or(u32::MAX, |_| word(count - 1));
        let mut program = b"hdp2".to_vec();
        let sizes = tables.parts.iter().map(|part| word(part.len()));
        for number in [start, word(count)].into_iter().chain(sizes) {
            program.extend(number.to_le_bytes());
        }
        for part in &tables.parts {
            program.extend(part);
            program.resize(program.len().next_multiple_of(4), 0);
        }
        let mut file = Module::new();
        file.section(&exports);
        let own = [("hd.program", program)];
        for (name, data) in own.iter().chain(self.sections) {
            file.section(&CustomSection {
                name: (*name).into(),
                data: data.into(),
            });
        }
        file.finish()
    }
}
