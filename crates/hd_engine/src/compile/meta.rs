//! What the compiler and an instance read of a module besides its code.

use std::ops::Range;

use hd_base::HashMap;
use wasmparser::{
    CompositeInnerType, ConstExpr, DataKind, ElementItems, ElementKind, ExternalKind, Operator,
    Parser, Payload, RefType, TypeRef,
};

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
    Func(u32),
    Null,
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

/// A module without its code.
#[derive(Default)]
pub struct Meta {
    pub types: Vec<FuncType>,
    /// Precomputed canonical index for each entry in `types`.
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

fn constant(expression: &ConstExpr<'_>) -> Result<Constant> {
    let mut steps = Vec::new();
    let mut reader = expression.get_operators_reader();
    loop {
        steps.push(match reader.read().map_err(bad)? {
            Operator::I32Const { value } => Step::I32(value.cast_unsigned()),
            Operator::I64Const { value } => Step::I64(value.cast_unsigned()),
            Operator::F32Const { value } => Step::F32(value.bits()),
            Operator::F64Const { value } => Step::F64(value.bits()),
            Operator::V128Const { value } => Step::V128(value.i128().cast_unsigned()),
            Operator::GlobalGet { global_index } => Step::Global(global_index),
            Operator::RefFunc { function_index } => Step::Func(function_index),
            Operator::RefNull { .. } => Step::Null,
            Operator::I32Add => Step::I32Add,
            Operator::I32Sub => Step::I32Sub,
            Operator::I32Mul => Step::I32Mul,
            Operator::I64Add => Step::I64Add,
            Operator::I64Sub => Step::I64Sub,
            Operator::I64Mul => Step::I64Mul,
            Operator::End => return Ok(steps.into()),
            other => return Err(bad(format!("a constant uses {other:?}"))),
        });
    }
}

fn value(ty: wasmparser::ValType) -> Result<ValType> {
    Ok(match ty {
        wasmparser::ValType::I32 => ValType::I32,
        wasmparser::ValType::I64 => ValType::I64,
        wasmparser::ValType::F32 => ValType::F32,
        wasmparser::ValType::F64 => ValType::F64,
        wasmparser::ValType::V128 => ValType::V128,
        wasmparser::ValType::Ref(_) => return Err(bad("a value is a reference")),
    })
}

fn memory(ty: &wasmparser::MemoryType) -> Result<MemoryType> {
    if ty.page_size_log2.is_some_and(|log| log != 16) {
        return Err(bad("a memory has pages of another size"));
    }
    Ok(MemoryType::of(
        ty.initial,
        ty.maximum,
        ty.memory64,
        ty.shared,
    ))
}

fn table(ty: &wasmparser::TableType) -> Result<TableType> {
    if ty.element_type != RefType::FUNCREF || ty.table64 || ty.shared {
        return Err(bad("a table holds other than functions"));
    }
    Ok(TableType::of(ty.initial, ty.maximum))
}

fn global(ty: wasmparser::GlobalType) -> Result<GlobalType> {
    Ok(GlobalType::of(value(ty.content_type)?, ty.mutable))
}

impl Meta {
    /// Reads `wasm`, whose code a validator has seen.
    pub fn read(wasm: &[u8]) -> Result<Meta> {
        let mut m = Meta::default();
        for payload in Parser::new(0).parse_all(wasm) {
            match payload.map_err(bad)? {
                Payload::TypeSection(section) => {
                    for group in section {
                        for ty in group.map_err(bad)?.into_types() {
                            let CompositeInnerType::Func(ty) = ty.composite_type.inner else {
                                return Err(bad("a type is not of a function"));
                            };
                            let of = |types: &[wasmparser::ValType]| {
                                types.iter().map(|ty| value(*ty)).collect::<Result<_>>()
                            };
                            m.types
                                .push(FuncType::of(of(ty.params())?, of(ty.results())?));
                        }
                    }
                }
                Payload::ImportSection(section) => {
                    for import in section.into_imports() {
                        let import = import.map_err(bad)?;
                        m.import(&import)?;
                    }
                }
                Payload::FunctionSection(section) => {
                    for ty in section {
                        m.funcs.push(ty.map_err(bad)?);
                    }
                }
                Payload::TableSection(section) => {
                    for item in section {
                        m.tables.push(table(&item.map_err(bad)?.ty)?);
                    }
                }
                Payload::MemorySection(section) => {
                    for item in section {
                        m.memories.push(memory(&item.map_err(bad)?)?);
                    }
                }
                Payload::GlobalSection(section) => {
                    for item in section {
                        let item = item.map_err(bad)?;
                        m.globals.push(global(item.ty)?);
                        m.starts.push(constant(&item.init_expr)?);
                    }
                }
                Payload::ExportSection(section) => {
                    for item in section {
                        let item = item.map_err(bad)?;
                        let place = match item.kind {
                            ExternalKind::Func => Extern::Func(item.index),
                            ExternalKind::Table => Extern::Table(item.index),
                            ExternalKind::Memory => Extern::Memory(item.index),
                            ExternalKind::Global => Extern::Global(item.index),
                            other => return Err(bad(format!("an export is a {other:?}"))),
                        };
                        m.exports.push((item.name.to_owned(), place));
                    }
                }
                Payload::StartSection { func, .. } => m.start = Some(func),
                Payload::ElementSection(section) => {
                    for item in section {
                        m.elements.push(element(item.map_err(bad)?)?);
                    }
                }
                Payload::DataSection(section) => {
                    for item in section {
                        let item = item.map_err(bad)?;
                        let end = usize::try_from(item.range.end).map_err(bad)?;
                        m.data.push(Data {
                            active: match &item.kind {
                                DataKind::Passive => None,
                                DataKind::Active {
                                    memory_index,
                                    offset_expr,
                                } => Some((*memory_index, constant(offset_expr)?)),
                            },
                            bytes: end - item.data.len()..end,
                        });
                    }
                }
                Payload::TagSection(_) => return Err(bad("the module has exceptions")),
                _ => {}
            }
        }
        let mut seen: HashMap<&FuncType, u32> = HashMap::default();
        seen.reserve(m.types.len());
        let mut canonical = Vec::with_capacity(m.types.len());
        for (i, ty) in m.types.iter().enumerate() {
            let idx = u32::try_from(i).unwrap_or(u32::MAX);
            canonical.push(*seen.entry(ty).or_insert(idx));
        }
        m.canonical = canonical;
        Ok(m)
    }

    fn import(&mut self, import: &wasmparser::Import<'_>) -> Result<()> {
        let ty = match import.ty {
            TypeRef::Func(ty) => {
                self.imported_funcs += 1;
                self.funcs.push(ty);
                Extern::Func(self.imported_funcs - 1)
            }
            TypeRef::Table(ty) => {
                self.imported_tables += 1;
                self.tables.push(table(&ty)?);
                Extern::Table(self.imported_tables - 1)
            }
            TypeRef::Memory(ty) => {
                self.imported_memories += 1;
                self.memories.push(memory(&ty)?);
                Extern::Memory(self.imported_memories - 1)
            }
            TypeRef::Global(ty) => {
                self.imported_globals += 1;
                self.globals.push(global(ty)?);
                Extern::Global(self.imported_globals - 1)
            }
            _ => return Err(bad(format!("it imports the tag `{}`", import.name))),
        };
        self.imports.push(Import {
            module: import.module.to_owned(),
            name: import.name.to_owned(),
            ty,
        });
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

fn element(item: wasmparser::Element<'_>) -> Result<Element> {
    let items = match item.items {
        ElementItems::Functions(items) => items
            .into_iter()
            .map(|f| f.map(Some).map_err(bad))
            .collect::<Result<_>>()?,
        ElementItems::Expressions(_, items) => items
            .into_iter()
            .map(|e| match constant(&e.map_err(bad)?)?[..] {
                [Step::Func(f)] => Ok(Some(f)),
                [Step::Null] => Ok(None),
                _ => Err(bad("a table's item is no function")),
            })
            .collect::<Result<_>>()?,
    };
    let active = match item.kind {
        ElementKind::Active {
            table_index,
            offset_expr,
        } => Some((table_index.unwrap_or(0), constant(&offset_expr)?)),
        ElementKind::Passive | ElementKind::Declared => None,
    };
    Ok(Element { active, items })
}
