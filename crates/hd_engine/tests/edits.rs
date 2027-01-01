//! A store that saw a module before an edit gives the code that a compile without
//! one makes, whatever the edit changed, and only what changed is translated.

use hd_base::{HashMap, SliceSort as _};
use wasm_encoder::{
    BlockType, CodeSection, ConstExpr, DataSection, ElementSection, Elements, EntityType,
    ExportKind, ExportSection, Function, FunctionSection, GlobalSection, GlobalType, ImportSection,
    Instruction, MemArg, MemorySection, MemoryType, Module, RefType, TableSection, TableType,
    TypeSection, ValType,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Default)]
struct Kept {
    code: HashMap<Vec<u8>, Vec<u8>>,
    last: Option<Vec<u8>>,
    compiled: usize,
    translated: usize,
}

impl hd_engine::CodeStore for Kept {
    fn get(&mut self, key: &[u8]) -> Option<&[u8]> {
        self.code.get(key).map(Vec::as_slice)
    }

    fn insert(&mut self, key: &[u8], code: Vec<u8>) {
        self.compiled += 1;
        self.code.insert(key.to_vec(), code);
    }

    fn translated(&mut self, functions: usize) {
        self.translated += functions;
    }

    fn last(&self) -> Option<&[u8]> {
        self.last.as_deref()
    }

    fn set_last(&mut self, module: Vec<u8>) {
        self.last = Some(module);
    }
}

/// One step of a body, which adds to the number that it has.
#[derive(Clone)]
enum Step {
    Number(i32),
    Param,
    Global(u32),
    Load(u32),
    /// Of a function, by its number without the imports, or of the import.
    Call(usize),
    Imported,
    /// Through the table, of the type of so many parameters.
    Indirect(u32),
    /// In a block that runs if the number is not zero.
    If(i32),
}

#[derive(Clone)]
struct Body {
    params: u32,
    steps: Vec<Step>,
}

/// A module that is small and has one of all that code depends on.
#[derive(Clone)]
struct Shape {
    imports: u32,
    /// The value of each, and whether it may change.
    globals: Vec<(i32, bool)>,
    pages: u64,
    table: Vec<usize>,
    /// Whether the table may hold more than it has at first.
    grows: bool,
    data: Vec<u8>,
    bodies: Vec<Body>,
    exported: Vec<usize>,
}

const TYPES: u32 = 4;

fn small(count: usize) -> u32 {
    u32::try_from(count).expect("a small count")
}

impl Shape {
    fn wasm(&self) -> Vec<u8> {
        let mut types = TypeSection::new();
        for count in 0..TYPES {
            let params = (0..count).map(|_| ValType::I32);
            types.ty().function(params, [ValType::I32]);
        }
        let mut imports = ImportSection::new();
        for k in 0..self.imports {
            imports.import("env", &format!("f{k}"), EntityType::Function(0));
        }
        let mut functions = FunctionSection::new();
        let mut code = CodeSection::new();
        for body in &self.bodies {
            functions.function(body.params);
            code.function(&self.code(body));
        }
        let mut tables = TableSection::new();
        let count = self.table.len() as u64;
        tables.table(TableType {
            element_type: RefType::FUNCREF,
            table64: false,
            minimum: count,
            maximum: (!self.grows).then_some(count),
            shared: false,
        });
        let mut memories = MemorySection::new();
        memories.memory(MemoryType {
            minimum: self.pages,
            maximum: None,
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
        let mut globals = GlobalSection::new();
        for &(value, mutable) in &self.globals {
            let ty = GlobalType {
                val_type: ValType::I32,
                mutable,
                shared: false,
            };
            globals.global(ty, &ConstExpr::i32_const(value));
        }
        let mut exports = ExportSection::new();
        for &k in &self.exported {
            exports.export(&format!("f{k}"), ExportKind::Func, self.imports + small(k));
        }
        let mut elements = ElementSection::new();
        let table: Vec<u32> = (self.table.iter())
            .map(|k| self.imports + small(*k))
            .collect();
        elements.active(
            None,
            &ConstExpr::i32_const(0),
            Elements::Functions(table.into()),
        );
        let mut data = DataSection::new();
        data.active(0, &ConstExpr::i32_const(8), self.data.iter().copied());
        let mut module = Module::new();
        module
            .section(&types)
            .section(&imports)
            .section(&functions)
            .section(&tables)
            .section(&memories)
            .section(&globals)
            .section(&exports)
            .section(&elements)
            .section(&code)
            .section(&data);
        module.finish()
    }

    fn code(&self, body: &Body) -> Function {
        let mut code = Function::new([(1, ValType::I32)]);
        let it = body.params;
        for step in &body.steps {
            code.instruction(&Instruction::LocalGet(it));
            match *step {
                Step::Number(k) => code.instruction(&Instruction::I32Const(k)),
                Step::Param => code.instruction(&Instruction::LocalGet(0)),
                Step::Global(k) => code.instruction(&Instruction::GlobalGet(k)),
                Step::Load(at) => {
                    code.instruction(&Instruction::LocalGet(it))
                        .instruction(&Instruction::I32Load(MemArg {
                            offset: at.into(),
                            align: 2,
                            memory_index: 0,
                        }))
                }
                Step::Call(k) => {
                    for _ in 0..self.bodies[k].params {
                        code.instruction(&Instruction::LocalGet(it));
                    }
                    code.instruction(&Instruction::Call(self.imports + small(k)))
                }
                Step::Imported => code.instruction(&Instruction::Call(0)),
                Step::Indirect(params) => {
                    for _ in 0..=params {
                        code.instruction(&Instruction::LocalGet(it));
                    }
                    code.instruction(&Instruction::CallIndirect {
                        type_index: params,
                        table_index: 0,
                    })
                }
                Step::If(k) => code
                    .instruction(&Instruction::LocalGet(it))
                    .instruction(&Instruction::If(BlockType::Result(ValType::I32)))
                    .instruction(&Instruction::I32Const(k))
                    .instruction(&Instruction::Else)
                    .instruction(&Instruction::LocalGet(it))
                    .instruction(&Instruction::End),
            };
            code.instruction(&Instruction::I32Add)
                .instruction(&Instruction::LocalSet(it));
        }
        code.instruction(&Instruction::LocalGet(it))
            .instruction(&Instruction::End);
        code
    }
}

/// Numbers that are the same on each run.
struct Random(u64);

impl Random {
    fn below(&mut self, most: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % most
    }

    fn is(&mut self, one_in: usize) -> bool {
        self.below(one_in) == 0
    }

    fn step(&mut self, of: &Shape, params: u32) -> Step {
        match self.below(12) {
            0 if params > 0 => Step::Param,
            1 | 2 => Step::Global(small(self.below(of.globals.len()))),
            3 => Step::Load(small(self.below(64))),
            4..=6 => Step::Call(self.below(of.bodies.len())),
            7 if of.imports > 0 => Step::Imported,
            8 => Step::Indirect(small(self.below(TYPES as usize))),
            9 => Step::If(small(self.below(1000)).cast_signed()),
            _ => Step::Number(small(self.below(100_000)).cast_signed()),
        }
    }

    /// Mostly small ones, some of which go in each call, and some that are too large
    /// to move into their only caller.
    fn body(&mut self, of: &Shape) -> Body {
        let params = small(self.below(TYPES as usize));
        let most = [3, 3, 8, 30, 90][self.below(5)];
        let steps = (0..=self.below(most))
            .map(|_| self.step(of, params))
            .collect();
        Body { params, steps }
    }

    fn shape(&mut self) -> Shape {
        let empty = Body {
            params: 0,
            steps: Vec::new(),
        };
        let mut shape = Shape {
            imports: 1,
            globals: vec![(1, true), (2, false)],
            pages: 1,
            table: vec![0, 3, 5],
            grows: false,
            data: vec![1, 2, 3],
            bodies: vec![empty; 24],
            exported: vec![0, 7],
        };
        for k in 0..shape.bodies.len() {
            shape.bodies[k] = self.body(&shape);
        }
        shape
    }

    /// One change, of each kind that a module can have.
    fn edit(&mut self, of: &mut Shape) -> &'static str {
        let k = self.below(of.bodies.len());
        let at = self.below(of.bodies[k].steps.len().max(1));
        let calls = |k: usize| move |step: &Step| matches!(*step, Step::Call(to) if to == k);
        match self.below(18) {
            0..=2 => {
                let step = self.step(of, of.bodies[k].params);
                of.bodies[k].steps.insert(at, step);
                "a step more"
            }
            3 if !of.bodies[k].steps.is_empty() => {
                of.bodies[k].steps.remove(at);
                "a step less"
            }
            4 => {
                let more = vec![Step::Number(1); [1, 14, 200][self.below(3)]];
                of.bodies[k].steps.extend(more);
                "a larger body"
            }
            5 => {
                of.bodies[k].steps.truncate(1);
                "a small body"
            }
            6 => {
                of.bodies[k] = self.body(of);
                "another body"
            }
            7 => {
                let body = self.body(of);
                of.bodies.push(body);
                "one function more, the last"
            }
            8 => {
                // Those after it have other numbers, and who calls them names those.
                let body = self.body(of);
                of.bodies.insert(k, body);
                let moved = |to: &mut usize| *to += usize::from(*to >= k);
                let steps = of.bodies.iter_mut().flat_map(|body| &mut body.steps);
                steps.for_each(|step| {
                    if let Step::Call(to) = step {
                        moved(to);
                    }
                });
                of.table.iter_mut().chain(&mut of.exported).for_each(moved);
                "one function more, between others"
            }
            9 => {
                let last = of.bodies.len() - 1;
                of.bodies.pop();
                for body in &mut of.bodies {
                    body.steps.retain(|step| !calls(last)(step));
                }
                of.table.retain(|to| *to != last);
                of.exported.retain(|to| *to != last);
                "one function less"
            }
            10 => {
                let value = &mut of.globals[k % 2];
                value.0 += 1;
                "a global's first value"
            }
            11 => {
                let value = &mut of.globals[k % 2];
                value.1 = !value.1;
                "whether a global changes"
            }
            12 => {
                of.globals.push((7, self.is(2)));
                "one global more"
            }
            13 => {
                of.pages += 1;
                of.data.push(9);
                "the memory"
            }
            14 => {
                if self.is(2) {
                    of.grows = !of.grows;
                } else {
                    of.table.push(k);
                }
                "the table"
            }
            15 => {
                // An export is no longer called from one place alone.
                let was = of.exported.len();
                of.exported.retain(|to| *to != k);
                if of.exported.len() == was {
                    of.exported.push(k);
                    of.exported.sort_stable();
                }
                "an export"
            }
            16 => {
                of.imports += 1;
                "one import more"
            }
            _ => {
                let body = &mut of.bodies[k];
                body.params = (body.params + 1) % TYPES;
                if body.params == 0 {
                    body.steps.retain(|step| !matches!(step, Step::Param));
                }
                "a function's type"
            }
        }
    }
}

fn engines() -> Result<[hd_engine::Engine; 2]> {
    let mut plain = hd_engine::Config::new();
    plain.compile_threads(2);
    let mut counts = plain.clone();
    counts.epoch_interruption(true).consume_fuel(true);
    Ok([
        hd_engine::Engine::new(&plain)?,
        hd_engine::Engine::new(&counts)?,
    ])
}

#[test]
fn an_edit_gives_the_code_of_a_whole_compile() -> Result<()> {
    const EDITS: usize = 60;
    let engines = engines()?;
    for seed in 1..=4 {
        let mut random = Random(0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(seed));
        let mut shape = random.shape();
        let mut undo = shape.clone();
        let mut kept = Kept::default();
        let mut engine = &engines[0];
        for k in 0..EDITS {
            let whole = hd_engine::Module::new(engine, shape.wasm())?.serialize()?;
            let edited =
                hd_engine::Module::with_store(engine, &shape.wasm(), &mut kept)?.serialize()?;
            assert!(whole == edited, "seed {seed}, after the edit {k}");
            if random.is(8) {
                // The store lost some, as a pack does that is not read again.
                let mut keys: Vec<_> = kept.code.keys().cloned().collect();
                keys.sort_stable();
                for key in keys.iter().step_by(3) {
                    kept.code.remove(key);
                }
            }
            if random.is(10) {
                engine = &engines[random.below(2)];
            }
            if random.is(8) {
                std::mem::swap(&mut shape, &mut undo);
            } else {
                undo = shape.clone();
                for _ in 0..=random.below(3) {
                    random.edit(&mut shape);
                }
            }
        }
    }
    Ok(())
}

/// Each function has the next one's number in it, and calls none.
fn apart(count: u32) -> Shape {
    Shape {
        imports: 0,
        globals: vec![(1, true)],
        pages: 1,
        table: Vec::new(),
        grows: false,
        data: Vec::new(),
        bodies: (0..count)
            .map(|k| Body {
                params: 1,
                steps: vec![Step::Number(k.cast_signed()), Step::Param],
            })
            .collect(),
        exported: vec![0],
    }
}

#[test]
fn an_edit_costs_what_it_changes_whatever_the_size_of_the_program() -> Result<()> {
    let [engine, _] = engines()?;
    let mut costs = Vec::new();
    for count in [100, 400] {
        let mut shape = apart(count);
        let mut kept = Kept::default();
        hd_engine::Module::with_store(&engine, &shape.wasm(), &mut kept)?;
        assert!(kept.compiled >= count as usize && kept.translated >= count as usize);
        (kept.compiled, kept.translated) = (0, 0);
        shape.bodies[50].steps[0] = Step::Number(-1);
        hd_engine::Module::with_store(&engine, &shape.wasm(), &mut kept)?;
        // The glue is translated too each time: what the outside calls.
        assert_eq!(kept.compiled, 1);
        costs.push((kept.compiled, kept.translated));
    }
    assert_eq!(costs[0], costs[1], "of 100 functions, and of 400");
    Ok(())
}
