//! What the compiler and an instance read of a program besides its code.

use std::ops::Range;

use super::program::{self, Program, cut};
use crate::types::{ExternType, FuncType, GlobalType, MemoryType, TableType, ValType};
use crate::{Error, Result};

/// A constant expression of a global or a segment.
#[derive(Clone, Copy, Debug)]
pub enum Step {
    I32(u32),
    I64(u64),
    F32(u32),
    F64(u64),
    V128(u128),
    Global(u32),
    I32Add,
    I32Sub,
    I32Mul,
    I64Add,
    I64Sub,
    I64Mul,
}

pub type Constant = Box<[Step]>;

pub struct Import {
    pub module: String,
    pub name: String,
    pub ty: Extern,
}

/// An import's or an export's kind, with the type or the place of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extern {
    Func(u32),
    Table(u32),
    Memory(u32),
    Global(u32),
}

pub struct Element {
    /// The table and where in it, or none for a segment that waits.
    pub active: Option<(u32, Constant)>,
    pub items: Vec<Option<u32>>,
}

pub struct Data {
    /// The memory and where in it, or none for a segment that waits.
    pub active: Option<(u32, Constant)>,
    pub bytes: Range<usize>,
}

/// A program without its code.
#[derive(Default)]
pub struct Meta {
    pub types: Vec<FuncType>,
    /// The first type equal to each.
    canonical: Vec<u32>,
    pub imports: Vec<Import>,
    /// The type of each function, the imports first; so are the others.
    pub funcs: Vec<u32>,
    pub tables: Vec<TableType>,
    pub memories: Vec<MemoryType>,
    pub globals: Vec<GlobalType>,
    pub imported_funcs: u32,
    pub imported_tables: u32,
    pub imported_memories: u32,
    pub imported_globals: u32,
    /// How each global starts that is not an import.
    pub starts: Vec<Constant>,
    pub exports: Vec<(String, Extern)>,
    pub elements: Vec<Element>,
    pub data: Vec<Data>,
    pub start: Option<u32>,
}

pub fn bad(error: impl std::fmt::Display) -> Error {
    Error::msg(format!("{error}"))
}

/// A value's type, by its number in Wasm.
fn value(ty: u8) -> Result<ValType> {
    Ok(match ty {
        0x7F => ValType::I32,
        0x7E => ValType::I64,
        0x7D => ValType::F32,
        0x7C => ValType::F64,
        0x7B => ValType::V128,
        _ => return Err(bad("a value is a reference")),
    })
}

/// The steps of a value.
fn constant(value: [u32; 3], steps: &[[u32; 3]]) -> Result<Constant> {
    let one = [value];
    let steps = match value {
        [STEPPED, first, count] => part(steps, first, count)?,
        _ => &one,
    };
    let mut out = Vec::with_capacity(steps.len());
    let mut steps = steps.iter();
    while let Some([op, a, b]) = steps.next().copied() {
        let long = u64::from(a) | u64::from(b) << 32;
        out.push(if op == 0xFD {
            let [_, a, b] = *steps.next().ok_or_else(cut)?;
            let high = u64::from(a) | u64::from(b) << 32;
            Step::V128(u128::from(long) | u128::from(high) << 64)
        } else {
            step(op, a, long)?
        });
    }
    Ok(out.into())
}

fn step(op: u32, a: u32, long: u64) -> Result<Step> {
    Ok(match op {
        0x41 => Step::I32(a),
        0x42 => Step::I64(long),
        0x43 => Step::F32(a),
        0x44 => Step::F64(long),
        0x23 => Step::Global(a),
        0x6A => Step::I32Add,
        0x6B => Step::I32Sub,
        0x6C => Step::I32Mul,
        0x7C => Step::I64Add,
        0x7D => Step::I64Sub,
        0x7E => Step::I64Mul,
        other => return Err(bad(format!("a constant uses the instruction {other:#x}"))),
    })
}

/// The flag of a global that changes.
const CHANGES: u32 = 0x100;
/// In place of an operation, for a value of other than one step.
const STEPPED: u32 = 0;

/// The flags of a table and a memory.
const BOUNDED: u32 = 1;
const SHARED: u32 = 2;
const WIDE: u32 = 4;

/// The least and the most of a table or a memory.
fn limits([flags, least, high, most, most_high]: [u32; 5]) -> (u64, Option<u64>) {
    let most = u64::from(most) | u64::from(most_high) << 32;
    let least = u64::from(least) | u64::from(high) << 32;
    (least, (flags & BOUNDED != 0).then_some(most))
}

fn memory(row: [u32; 5]) -> MemoryType {
    let (least, most) = limits(row);
    MemoryType::of(least, most, row[0] & WIDE != 0, row[0] & SHARED != 0)
}

fn table(row: [u32; 5]) -> Result<TableType> {
    if row[0] & (SHARED | WIDE) != 0 {
        return Err(bad("a table has 64-bit places or is shared"));
    }
    let (least, most) = limits(row);
    Ok(TableType::of(least, most))
}

fn place(kind: u32, index: u32) -> Result<Extern> {
    Ok(match kind {
        0 => Extern::Func(index),
        1 => Extern::Table(index),
        2 => Extern::Memory(index),
        3 => Extern::Global(index),
        _ => return Err(cut()),
    })
}

/// One of `all`, if the program has so many.
fn part<T>(all: &[T], first: u32, count: u32) -> Result<&[T]> {
    let all = all.get(first as usize..);
    all.and_then(|all| all.get(..count as usize))
        .ok_or_else(cut)
}

impl Meta {
    /// Reads all of `program` but its code.
    ///
    /// cost: one pass over the tables.
    pub fn read(program: Program<'_>) -> Result<Meta> {
        let mut m = Meta {
            start: program.start()?,
            ..Meta::default()
        };
        for [at, params, results, _, first] in program.rows(program::SIGNATURES)? {
            let types = |at, count| {
                let types = program.slice(program::TEXT, at, count)?;
                types.iter().map(|ty| value(*ty)).collect::<Result<_>>()
            };
            m.types.push(FuncType::of(
                types(at, params)?,
                types(at + params, results)?,
            ));
            m.canonical.push(first);
        }
        for [module, module_size, name, name_size, kind, index] in program.rows(program::IMPORTS)? {
            let ty = place(kind, index)?;
            *match ty {
                Extern::Func(_) => &mut m.imported_funcs,
                Extern::Table(_) => &mut m.imported_tables,
                Extern::Memory(_) => &mut m.imported_memories,
                Extern::Global(_) => &mut m.imported_globals,
            } += 1;
            m.imports.push(Import {
                module: program.text(module, module_size)?.to_owned(),
                name: program.text(name, name_size)?.to_owned(),
                ty,
            });
        }
        let functions = program.rows(program::FUNCTIONS)?;
        m.funcs = functions.map(|[ty]| ty).collect();
        let tables = program.rows(program::TABLES)?;
        m.tables = tables.map(table).collect::<Result<_>>()?;
        m.memories = program.rows(program::MEMORIES)?.map(memory).collect();
        let steps = program.rows(program::STEPS)?.collect::<Vec<_>>();
        for [ty, op, low, high] in program.rows(program::GLOBALS)? {
            let changes = ty & CHANGES != 0;
            let ty = value(u8::try_from(ty & !CHANGES)?)?;
            m.globals.push(GlobalType::of(ty, changes));
            if m.globals.len() > m.imported_globals as usize {
                m.starts.push(constant([op, low, high], &steps)?);
            }
        }
        for [name, size, kind, index] in program.rows(program::EXPORTS)? {
            let name = program.text(name, size)?.to_owned();
            m.exports.push((name, place(kind, index)?));
        }
        let items = program.rows(program::ITEMS)?;
        let items = items.map(|[func]| Some(func).filter(|func| *func != u32::MAX));
        let items = items.collect::<Vec<_>>();
        for [active, table, op, low, high, item, of] in program.rows(program::ELEMENTS)? {
            m.elements.push(Element {
                active: match active {
                    0 => None,
                    _ => Some((table, constant([op, low, high], &steps)?)),
                },
                items: part(&items, item, of)?.to_vec(),
            });
        }
        let bytes = program.place(program::BYTES)?;
        for [active, memory, op, low, high, at, size] in program.rows(program::DATA)? {
            program.slice(program::BYTES, at, size)?;
            let at = bytes.start + at as usize;
            m.data.push(Data {
                active: match active {
                    0 => None,
                    _ => Some((memory, constant([op, low, high], &steps)?)),
                },
                bytes: at..at + size as usize,
            });
        }
        Ok(m)
    }

    /// Checks that a call through a table knows a type by its number, which is a
    /// hash.
    pub fn has_numbers(&self) -> Result<()> {
        for (ty, first) in self.types.iter().zip(&self.canonical) {
            if self.types.get(*first as usize) != Some(ty) {
                return Err(bad("two function types of the module have one number"));
            }
        }
        Ok(())
    }

    pub fn signature(&self, func: u32) -> &FuncType {
        &self.types[self.funcs[func as usize] as usize]
    }

    pub fn extern_type(&self, place: Extern) -> ExternType {
        match place {
            Extern::Func(f) => ExternType::Func(self.signature(f).clone()),
            Extern::Table(t) => ExternType::Table(self.tables[t as usize].clone()),
            Extern::Memory(k) => ExternType::Memory(self.memories[k as usize].clone()),
            Extern::Global(g) => ExternType::Global(self.globals[g as usize].clone()),
        }
    }

    /// The first type equal to `ty`.
    pub fn canonical(&self, ty: u32) -> u32 {
        self.canonical.get(ty as usize).copied().unwrap_or(ty)
    }
}
