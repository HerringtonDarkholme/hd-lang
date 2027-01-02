//! What the compiler and an instance read of a program besides its code.

use std::ops::Range;

use super::program::{self, C_MODULE, Program, cut};
use crate::rodata::{Fixup, FixupTarget, Shape};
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
    /// Byte offset into the instance's `.rodata` mapping (native OS-memory).
    Rodata(u32),
    Global(u32),
    I32Add,
    I32Sub,
    I32Mul,
    I64Add,
    I64Sub,
    I64Mul,
}

/// The first value of a global or the place of a segment: the steps to it.
///
/// A module has thousands, nearly all of one step, so that one is in place.
pub enum Constant {
    One(Step),
    Steps(Box<[Step]>),
}

pub struct Import {
    pub module: String,
    pub name: String,
    pub ty: Extern,
}

/// An import's or an export's kind, with the place of it. That of a function
/// is in [`Meta::known`].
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
    /// A function for each, and the number that a call of it compares.
    pub items: Vec<Option<(u32, u32)>>,
}

pub struct Data {
    /// The memory and where in it, or none for a segment that waits.
    pub active: Option<(u32, Constant)>,
    pub bytes: Range<usize>,
}

/// The load-time fixups of the static data of `program`, for the system's memory.
pub fn fixups(program: Program<'_>) -> Result<impl Iterator<Item = Fixup>> {
    let rows = program.rows(program::DATA)?;
    Ok(rows.filter_map(|[kind, offset, to]| {
        let target = match kind {
            0 => FixupTarget::Rodata(to),
            1 => FixupTarget::Func(to),
            _ => return None,
        };
        Some(Fixup { offset, target })
    }))
}

/// A program without its code.
#[derive(Default)]
pub struct Meta {
    /// The functions that the outside knows, by number, with their types: the
    /// imports, then those that the host calls.
    pub known: Vec<(u32, FuncType)>,
    /// How many functions there are.
    pub functions: u32,
    /// The names of C's functions, the first of the functions: what is after a `/`
    /// is of the code's alone (`C_MODULE` in `selfhost/src/low/program.hd`).
    pub c_functions: Vec<String>,
    /// What a host gives. These have the imports first, as the functions do.
    pub imports: Vec<Import>,
    pub tables: Vec<TableType>,
    /// The length of the table that only typed code calls through, whose calls
    /// do not look what is there. The program has no other then.
    pub typed: Option<u32>,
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
    /// The place in `known` of the function that runs first.
    pub start: Option<u32>,
    /// Whether this program uses direct 64-bit native OS pointers (`hdp2`).
    pub native_mem: bool,
    /// Load-time 64-bit pointer fixups inside `.rodata` of a module that no linked
    /// program describes: [`fixups`] has those of one.
    pub rodata_fixups: Box<[Fixup]>,
    /// How the static data lies in memory (`hdp2`).
    pub rodata: Shape,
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

/// The steps of a value. The upper half of `head` is its operation.
fn constant(head: u32, first: u32, second: u32, steps: &[[u32; 3]]) -> Result<Constant> {
    let op = head >> 16;
    if op != STEPPED {
        let long = u64::from(first) | u64::from(second) << 32;
        return step(op, first, long).map(Constant::One);
    }
    let steps = part(steps, first, second)?;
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
    Ok(Constant::Steps(out.into()))
}

fn step(op: u32, a: u32, long: u64) -> Result<Step> {
    Ok(match op {
        0x41 => Step::I32(a),
        0x42 => Step::I64(long),
        0x43 => Step::F32(a),
        0x44 => Step::F64(long),
        0x45 => Step::Rodata(a),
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
/// Only typed code calls through the table, whose calls do not look what is there
/// (`selfhost/src/low/program.hd`).
const TYPED: u32 = 8;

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
            functions: program.functions()?,
            native_mem: program.is_native_mem(),
            ..Meta::default()
        };
        for [function, at, params, results] in program.rows(program::KNOWN)? {
            let types = |at, count| {
                let types = program.slice(program::TEXT, at, count)?;
                types.iter().map(|ty| value(*ty)).collect::<Result<_>>()
            };
            let results = types(at.checked_add(params).ok_or_else(cut)?, results)?;
            let ty = FuncType::of(types(at, params)?, results);
            m.known.push((function, ty));
        }
        let mut imported = [0; 4];
        for [module, module_size, name, name_size, kind] in program.rows(program::IMPORTS)? {
            let count = imported.get_mut(kind as usize).ok_or_else(cut)?;
            let ty = place(kind, *count)?;
            *count += 1;
            let module = program.text(module, module_size)?;
            let name = program.text(name, name_size)?;
            if module == C_MODULE {
                // No host's function has a number below one of these, and a program in
                // a linear memory has no address to give C.
                if !m.native_mem || !m.imports.is_empty() || !matches!(ty, Extern::Func(_)) {
                    return Err(cut());
                }
                let (symbol, _) = name.split_once('/').unwrap_or((name, ""));
                m.c_functions.push(symbol.to_owned());
                continue;
            }
            m.imports.push(Import {
                module: module.to_owned(),
                name: name.to_owned(),
                ty,
            });
        }
        [
            m.imported_funcs,
            m.imported_tables,
            m.imported_memories,
            m.imported_globals,
        ] = imported;
        let tables = program.rows(program::TABLES)?;
        let tables = tables.collect::<Vec<_>>();
        m.tables = tables.iter().copied().map(table).collect::<Result<_>>()?;
        m.memories = program.rows(program::MEMORIES)?.map(memory).collect();
        let steps = program.rows(program::STEPS)?.collect::<Vec<_>>();
        for [head, first, second] in program.rows(program::GLOBALS)? {
            let changes = head & CHANGES != 0;
            let ty = value(head.to_le_bytes()[0])?;
            m.globals.push(GlobalType::of(ty, changes));
            if m.globals.len() > m.imported_globals as usize {
                m.starts.push(constant(head, first, second, &steps)?);
            }
        }
        for [name, size, kind, index] in program.rows(program::EXPORTS)? {
            let name = program.text(name, size)?.to_owned();
            let place = match place(kind, index)? {
                Extern::Func(func) => Extern::Func(m.known(func)?),
                place => place,
            };
            m.exports.push((name, place));
        }
        m.start = program.start()?.map(|start| m.known(start)).transpose()?;
        let imported = (0..m.imported_funcs).zip(&m.known);
        if imported.filter(|(own, (func, _))| own == func).count() != m.imported_funcs as usize {
            return Err(cut());
        }
        for [head, table, first, second, item, of] in program.rows(program::ELEMENTS)? {
            let items = program.rows(program::ITEMS)?;
            let (item, of) = (item as usize, of as usize);
            if item.checked_add(of).is_none_or(|end| end > items.len()) {
                return Err(cut());
            }
            let items = items.skip(item).take(of);
            m.elements.push(Element {
                active: match head & 1 {
                    0 => None,
                    _ => Some((table, constant(head, first, second, &steps)?)),
                },
                items: items
                    .map(|[func, number]| (func != u32::MAX).then_some((func, number)))
                    .collect(),
            });
        }
        if tables.iter().any(|row| row[0] & TYPED != 0) {
            m.typed = Some(m.typed_table().ok_or_else(|| {
                bad("a table that no call looks into is not the program's own and full")
            })?);
        }
        if m.native_mem {
            let mut parts = Vec::new();
            for [kind, a, b] in program.rows(program::DATA)? {
                match kind {
                    // A start takes them from the image ([`fixups`]): one of
                    // a megabyte has thousands.
                    0 | 1 => {}
                    2 => (m.rodata.writable, m.rodata.size) = (a, b),
                    3 => parts.push((a, b)),
                    _ => return Err(cut()),
                }
            }
            m.rodata.parts = parts.into_boxed_slice();
        } else {
            let bytes = program.place(program::BYTES)?;
            for [head, memory, first, second, at, size] in program.rows(program::DATA)? {
                program.slice(program::BYTES, at, size)?;
                let at = bytes.start + at as usize;
                m.data.push(Data {
                    active: match head & 1 {
                        0 => None,
                        _ => Some((memory, constant(head, first, second, &steps)?)),
                    },
                    bytes: at..at + size as usize,
                });
            }
        }
        Ok(m)
    }

    /// Whether an instance has the memory of another in its store. Then it has a
    /// part of its own, as they share the heap's address. A shared memory has
    /// another address in each store (`memory.rs`).
    ///
    /// Without a memory it is one that has another's table: each calls functions
    /// of the other through that, which find their context where the caller's is.
    pub fn is_beside(&self) -> bool {
        if self.native_mem {
            return self.imported_tables > 0;
        }
        self.memories[..self.imported_memories as usize]
            .iter()
            .any(|memory| !memory.is_shared())
    }

    /// The length of the program's table if it can be one whose calls do not look
    /// what is there: the only one, not an import or an export, as long as it may
    /// be, and with a function in each place from the start. The program is its
    /// store's first, as the table is below that one's part.
    ///
    /// cost: one step a place.
    fn typed_table(&self) -> Option<u32> {
        let [table] = &self.tables[..] else {
            return None;
        };
        let items = match &self.elements[..] {
            // Code that never runs calls through it.
            [] => &[][..],
            [
                Element {
                    active: Some((0, Constant::One(Step::I32(0)))),
                    items,
                },
            ] => items,
            _ => return None,
        };
        let outside = |place: &Extern| matches!(place, Extern::Table(_));
        let length = u32::try_from(items.len()).ok()?;
        let whole = self.imported_tables == 0
            && !self.is_beside()
            && !self.exports.iter().any(|(_, place)| outside(place))
            && (table.minimum(), table.maximum()) == (length.into(), Some(length.into()))
            && items.iter().all(Option::is_some);
        whole.then_some(length)
    }

    /// The place of a function in `known`.
    ///
    /// cost: the logarithm of how many there are.
    fn known(&self, func: u32) -> Result<u32> {
        let found = self.known.binary_search_by_key(&func, |(own, _)| *own);
        Ok(u32::try_from(found.map_err(|_| cut())?)?)
    }

    /// The type of the function at the place `known`.
    pub fn signature(&self, known: u32) -> &FuncType {
        &self.known[known as usize].1
    }

    pub fn extern_type(&self, place: Extern) -> ExternType {
        match place {
            Extern::Func(f) => ExternType::Func(self.signature(f).clone()),
            Extern::Table(t) => ExternType::Table(self.tables[t as usize].clone()),
            Extern::Memory(k) => ExternType::Memory(self.memories[k as usize].clone()),
            Extern::Global(g) => ExternType::Global(self.globals[g as usize].clone()),
        }
    }
}
