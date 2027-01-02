//! The types and values of Wasm.

use std::sync::Arc;

use crate::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ValType {
    I32,
    I64,
    F32,
    F64,
    V128,
}

/// A 128-bit vector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct V128(u128);

impl From<u128> for V128 {
    fn from(bits: u128) -> V128 {
        V128(bits)
    }
}

impl V128 {
    #[must_use]
    pub fn as_u128(self) -> u128 {
        self.0
    }
}

/// A value; a float is its bits.
#[derive(Clone, Copy, Debug)]
pub enum Val {
    I32(i32),
    I64(i64),
    F32(u32),
    F64(u64),
    V128(V128),
}

impl Val {
    #[must_use]
    pub fn ty(&self) -> ValType {
        match self {
            Val::I32(_) => ValType::I32,
            Val::I64(_) => ValType::I64,
            Val::F32(_) => ValType::F32,
            Val::F64(_) => ValType::F64,
            Val::V128(_) => ValType::V128,
        }
    }

    #[must_use]
    pub fn i32(&self) -> Option<i32> {
        match self {
            Val::I32(v) => Some(*v),
            _ => None,
        }
    }

    #[must_use]
    pub fn i64(&self) -> Option<i64> {
        match self {
            Val::I64(v) => Some(*v),
            _ => None,
        }
    }

    #[must_use]
    pub fn f32(&self) -> Option<f32> {
        match self {
            Val::F32(bits) => Some(f32::from_bits(*bits)),
            _ => None,
        }
    }

    #[must_use]
    pub fn f64(&self) -> Option<f64> {
        match self {
            Val::F64(bits) => Some(f64::from_bits(*bits)),
            _ => None,
        }
    }

    /// The value as compiled code holds one: 32 bits have zeros above them.
    pub(crate) fn raw(&self) -> u128 {
        match self {
            Val::I32(v) => u128::from(v.cast_unsigned()),
            Val::I64(v) => u128::from(v.cast_unsigned()),
            Val::F32(bits) => u128::from(*bits),
            Val::F64(bits) => u128::from(*bits),
            Val::V128(v) => v.0,
        }
    }

    pub(crate) fn from_raw(ty: ValType, raw: u128) -> Val {
        match ty {
            ValType::I32 => Val::I32((raw as u32).cast_signed()),
            ValType::I64 => Val::I64((raw as u64).cast_signed()),
            ValType::F32 => Val::F32(raw as u32),
            ValType::F64 => Val::F64(raw as u64),
            ValType::V128 => Val::V128(V128(raw)),
        }
    }
}

/// What a table holds.
#[derive(Clone, Copy, Debug)]
pub enum Ref {
    Func(Option<crate::Func>),
}

/// A function's parameters and results.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FuncType(Arc<(Types, Types)>);

type Types = Box<[ValType]>;

impl FuncType {
    /// The type of `params` and `results`.
    pub fn new(
        _engine: &crate::Engine,
        params: impl IntoIterator<Item = ValType>,
        results: impl IntoIterator<Item = ValType>,
    ) -> FuncType {
        FuncType::of(params.into_iter().collect(), results.into_iter().collect())
    }

    pub(crate) fn of(params: Box<[ValType]>, results: Box<[ValType]>) -> FuncType {
        FuncType(Arc::new((params, results)))
    }

    pub fn params(&self) -> impl ExactSizeIterator<Item = ValType> + '_ {
        self.0.0.iter().copied()
    }

    pub fn results(&self) -> impl ExactSizeIterator<Item = ValType> + '_ {
        self.0.1.iter().copied()
    }

    /// The number that a call through a table compares. It is the same in
    /// each process, as a module's code holds it, and never 0, an empty
    /// place's. The translation (`selfhost/src/qbe/wasm.hd`) refuses a module
    /// with two types of one number.
    pub(crate) fn number(&self) -> u32 {
        // FNV-1a.
        let mut hash = 0x811C_9DC5_u32;
        let letters = self.0.0.iter().map(|ty| *ty as u8 + 1).chain([0]);
        for byte in letters.chain(self.0.1.iter().map(|ty| *ty as u8 + 1)) {
            hash = (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
        }
        // Below 2^31, so that an instruction can hold it.
        (hash >> 1).max(1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mutability {
    Const,
    Var,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlobalType {
    content: ValType,
    mutability: Mutability,
}

impl GlobalType {
    #[must_use]
    pub fn new(content: ValType, mutability: Mutability) -> GlobalType {
        GlobalType {
            content,
            mutability,
        }
    }

    pub(crate) fn of(content: ValType, mutable: bool) -> GlobalType {
        GlobalType::new(
            content,
            if mutable {
                Mutability::Var
            } else {
                Mutability::Const
            },
        )
    }

    #[must_use]
    pub fn content(&self) -> &ValType {
        &self.content
    }

    #[must_use]
    pub fn mutability(&self) -> Mutability {
        self.mutability
    }

    pub(crate) fn mutable(&self) -> bool {
        self.mutability == Mutability::Var
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryType {
    minimum: u64,
    maximum: Option<u64>,
    is_64: bool,
    shared: bool,
}

impl MemoryType {
    #[must_use]
    pub fn new(minimum: u32, maximum: Option<u32>) -> MemoryType {
        MemoryType::of(minimum.into(), maximum.map(Into::into), false, false)
    }

    pub fn shared(minimum: u32, maximum: u32) -> Result<MemoryType> {
        MemoryTypeBuilder::new()
            .min(minimum.into())
            .max(Some(maximum.into()))
            .shared(true)
            .build()
    }

    pub(crate) fn of(minimum: u64, maximum: Option<u64>, is_64: bool, shared: bool) -> MemoryType {
        MemoryType {
            minimum,
            maximum,
            is_64,
            shared,
        }
    }

    #[must_use]
    pub fn minimum(&self) -> u64 {
        self.minimum
    }

    #[must_use]
    pub fn maximum(&self) -> Option<u64> {
        self.maximum
    }

    #[must_use]
    pub fn is_64(&self) -> bool {
        self.is_64
    }

    #[must_use]
    pub fn is_shared(&self) -> bool {
        self.shared
    }
}

/// A memory's type, one part at a time.
#[derive(Clone, Debug)]
pub struct MemoryTypeBuilder(MemoryType);

impl Default for MemoryTypeBuilder {
    fn default() -> MemoryTypeBuilder {
        MemoryTypeBuilder::new()
    }
}

impl MemoryTypeBuilder {
    #[must_use]
    pub fn new() -> MemoryTypeBuilder {
        MemoryTypeBuilder(MemoryType::of(0, None, false, false))
    }

    pub fn min(&mut self, pages: u64) -> &mut Self {
        self.0.minimum = pages;
        self
    }

    pub fn max(&mut self, pages: Option<u64>) -> &mut Self {
        self.0.maximum = pages;
        self
    }

    pub fn memory64(&mut self, on: bool) -> &mut Self {
        self.0.is_64 = on;
        self
    }

    pub fn shared(&mut self, on: bool) -> &mut Self {
        self.0.shared = on;
        self
    }

    pub fn build(&self) -> Result<MemoryType> {
        let ty = self.0.clone();
        let pages = if ty.is_64 { 1 << 48 } else { 1 << 16 };
        let most = ty.maximum.unwrap_or(ty.minimum);
        if ty.minimum > most || most > pages {
            return Err(Error::msg("a memory's length is out of range"));
        }
        if ty.shared && ty.maximum.is_none() {
            return Err(Error::msg("a shared memory has no maximum"));
        }
        Ok(ty)
    }
}

/// A table of functions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableType {
    minimum: u64,
    maximum: Option<u64>,
}

impl TableType {
    pub(crate) fn of(minimum: u64, maximum: Option<u64>) -> TableType {
        TableType { minimum, maximum }
    }

    #[must_use]
    pub fn minimum(&self) -> u64 {
        self.minimum
    }

    #[must_use]
    pub fn maximum(&self) -> Option<u64> {
        self.maximum
    }
}

#[derive(Clone, Debug)]
pub enum ExternType {
    Func(FuncType),
    Global(GlobalType),
    Table(TableType),
    Memory(MemoryType),
}

impl ExternType {
    #[must_use]
    pub fn func(&self) -> Option<&FuncType> {
        match self {
            ExternType::Func(ty) => Some(ty),
            _ => None,
        }
    }

    #[must_use]
    pub fn global(&self) -> Option<&GlobalType> {
        match self {
            ExternType::Global(ty) => Some(ty),
            _ => None,
        }
    }

    #[must_use]
    pub fn memory(&self) -> Option<&MemoryType> {
        match self {
            ExternType::Memory(ty) => Some(ty),
            _ => None,
        }
    }
}

/// An import of a module.
#[derive(Clone, Debug)]
pub struct ImportType<'module> {
    pub(crate) module: &'module str,
    pub(crate) name: &'module str,
    pub(crate) ty: ExternType,
    pub(crate) c_caller: Option<CCaller>,
}

/// The module's code that calls a function of a C library, whose import it is made for:
/// with the function's address and its arguments, a word each, of which a narrow one
/// takes the low bytes. It gives the bits of what the import does in the low ones, or 0
/// (`selfhost/src/qbe/provider.hd`).
///
/// The code is the module's, so nothing may call it once that is gone.
pub type CCaller = unsafe extern "C" fn(*const std::ffi::c_void, *const u64) -> u64;

impl<'module> ImportType<'module> {
    #[must_use]
    pub fn module(&self) -> &'module str {
        self.module
    }

    #[must_use]
    pub fn name(&self) -> &'module str {
        self.name
    }

    #[must_use]
    pub fn ty(&self) -> ExternType {
        self.ty.clone()
    }

    /// What calls it if it is a method of a C library (`selfhost/src/host_abi/c.hd`).
    #[must_use]
    pub fn c_caller(&self) -> Option<CCaller> {
        self.c_caller
    }
}

/// An export of a module.
#[derive(Clone, Debug)]
pub struct ExportType<'module> {
    pub(crate) name: &'module str,
    pub(crate) ty: ExternType,
}

impl<'module> ExportType<'module> {
    #[must_use]
    pub fn name(&self) -> &'module str {
        self.name
    }

    #[must_use]
    pub fn ty(&self) -> ExternType {
        self.ty.clone()
    }
}
