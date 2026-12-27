//! hd patch: the incremental cache found by a function's Wasm.
//!
//! Upstream finds a function's machine code by its CLIF, so each compile
//! validates and translates every function. [`BodyKey`] says what CLIF a
//! function translates to without translating it: the function's bytes, with
//! each index replaced by what the translation reads of the item it names.
//! Under it the cache holds the CLIF's key and the names that the code calls.
//!
//! The callees are numbered in the order of first use, so a function keeps its
//! key where only other functions came or went, unless an index takes another
//! number of bytes: the code's source positions count them.
//!
//! This lists the operators whose translation reads nothing else. A function
//! with any other operator, a reference type or a branch hint has no key, and
//! compiles as upstream does. A key also says what the validator reads, so a
//! function with a kept entry was valid.
//!
//! Cost: one read of the operators and one hash of the bytes.
use cranelift_codegen::ir::{Function, SourceLoc, UserExternalName};
use cranelift_codegen::isa::TargetIsa;
use sha2::Digest as _;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use wasmparser::{
    BlockType, BrTable, Ieee32, Ieee64, MemArg, MemArgTarget, Operator, Ordering, V128, ValType,
};
use wasmtime_environ::{
    DefinedFuncIndex, FuncIndex, FuncKey, FuncKeyKind, FunctionBodyData, GlobalConstValue,
    GlobalIndex, ModuleInternedTypeIndex, ModuleTranslation, ModuleTypesBuilder, TableIndex,
    Tunables, TypeIndex, VMOffsets, WasmFuncType, WasmValType,
};

/// The version of the keys and entries.
const VERSION: u8 = 1;

/// The names a cached function may hold, by callee.
const WASM: u8 = 0;
const ARRAY: u8 = 1;
const FIXED: u8 = 2;

/// The base of a function with no source location.
const NO_BASE: u32 = u32::MAX;

/// What a function's Wasm is known by.
pub struct BodyKey {
    /// One byte longer than a CLIF key, so the two never meet.
    pub key: [u8; 33],
    /// Where the function starts, from which its entry counts source locations.
    start: u32,
    callees: Vec<DefinedFuncIndex>,
    number: HashMap<DefinedFuncIndex, u32>,
}

/// Bytes to hash.
#[derive(Default)]
struct Bytes(Vec<u8>);

impl Hasher for Bytes {
    fn finish(&self) -> u64 {
        unreachable!("the bytes are hashed whole")
    }
    fn write(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }
}

/// What every function of a compiler shares: the target and the settings.
pub fn settings(isa: &dyn TargetIsa, tunables: &Tunables) -> [u8; 32] {
    let mut out = Bytes::default();
    VERSION.hash(&mut out);
    isa.name().hash(&mut out);
    isa.triple().hash(&mut out);
    isa.flags().hash(&mut out);
    isa.isa_flags_hash_key().hash(&mut out);
    tunables.hash(&mut out);
    sha2::Sha256::digest(&out.0).into()
}

struct Reading<'a> {
    out: Bytes,
    translation: &'a ModuleTranslation<'a>,
    types: &'a ModuleTypesBuilder,
    offsets: VMOffsets<u8>,
    callees: Vec<DefinedFuncIndex>,
    /// Where each callee is in `callees`.
    number: HashMap<DefinedFuncIndex, u32>,
}

/// The key of `body`, a function of type `ty`; `None` when it reads more of the
/// module than a key says.
pub fn body_key(
    settings: &[u8; 32],
    isa: &dyn TargetIsa,
    translation: &ModuleTranslation<'_>,
    types: &ModuleTypesBuilder,
    index: FuncIndex,
    ty: &WasmFuncType,
    input: &FunctionBodyData<'_>,
) -> Option<BodyKey> {
    let body = &input.body;
    if translation.branch_hints(index).is_some() {
        return None;
    }
    let bytes = body.as_bytes();
    let mut r = Reading {
        out: Bytes(Vec::with_capacity(bytes.len() + 256)),
        translation,
        types,
        offsets: VMOffsets::new(isa.pointer_bytes(), &translation.module),
        callees: Vec::new(),
        number: HashMap::new(),
    };
    r.out.0.extend_from_slice(settings);
    input.validator.features.hash(&mut r.out);
    r.function_type(ty)?;
    r.memories();
    for local in body.get_locals_reader().ok()? {
        number(local.ok()?.1)?;
    }
    let start = body.range().start;
    let mut ops = body.get_operators_reader().ok()?;
    let mut from = 0;
    while !ops.eof() {
        let at = usize::try_from(ops.original_position() - start).ok()?;
        let op = ops.read().ok()?;
        if !r.is_plain(&op)? {
            r.out.0.extend_from_slice(&bytes[from..=at]);
            r.names(&op)?;
            from = usize::try_from(ops.original_position() - start).ok()?;
            // How long its indices are, which moves the positions after them.
            (from - at).hash(&mut r.out);
        }
    }
    r.out.0.extend_from_slice(&bytes[from..]);
    let mut key = [0; 33];
    key[1..].copy_from_slice(&sha2::Sha256::digest(&r.out.0));
    Some(BodyKey {
        key,
        start: u32::try_from(start).ok()?,
        callees: r.callees,
        number: r.number,
    })
}

/// `ty` as one byte, for a number or a vector.
fn number(ty: ValType) -> Option<u8> {
    match ty {
        ValType::I32 => Some(0),
        ValType::I64 => Some(1),
        ValType::F32 => Some(2),
        ValType::F64 => Some(3),
        ValType::V128 => Some(4),
        ValType::Ref(_) => None,
    }
}

/// Whether an operator's operand reads nothing of the module but its memories.
trait Operand {
    fn is_plain(&self) -> bool {
        true
    }
}

impl Operand for MemArg {
    fn is_plain(&self) -> bool {
        matches!(self.target, MemArgTarget::Memory(_))
    }
}

macro_rules! plain_operands {
    ($($ty:ty)*) => { $( impl Operand for $ty {} )* };
}
plain_operands!(u8 u32 i32 i64 [u8; 16] Ieee32 Ieee64 V128 BlockType BrTable<'_> Ordering);

impl Reading<'_> {
    /// Whether the operator's own bytes say all its translation reads. `None`
    /// for one that has no key.
    fn is_plain(&self, op: &Operator<'_>) -> Option<bool> {
        macro_rules! plain {
            ($( @$proposal:ident $op:ident $({ $($arg:ident: $argty:ty),* })? => $visit:ident ($($ann:tt)*) )*) => {
                match op {
                    Operator::Block { blockty } | Operator::Loop { blockty } | Operator::If { blockty } => {
                        match blockty {
                            BlockType::Empty => Some(true),
                            BlockType::Type(ty) => number(*ty).map(|_| true),
                            BlockType::FuncType(_) => Some(false),
                        }
                    }
                    Operator::Call { .. }
                    | Operator::CallIndirect { .. }
                    | Operator::ReturnCall { .. }
                    | Operator::ReturnCallIndirect { .. }
                    | Operator::GlobalGet { .. }
                    | Operator::GlobalSet { .. }
                    | Operator::RefFunc { .. } => Some(false),
                    Operator::MemoryCopy { .. } | Operator::MemoryFill { .. } => Some(true),
                    Operator::TypedSelect { ty } => number(*ty).map(|_| true),
                    $( Operator::$op { $($($arg),*)? } => plain!(one @$proposal $($($arg)*)?), )*
                    _ => None,
                }
            };
            (one @mvp $($arg:ident)*) => { Some(true $(&& $arg.is_plain())*) };
            (one @simd $($arg:ident)*) => { Some(true $(&& $arg.is_plain())*) };
            (one @relaxed_simd $($arg:ident)*) => { Some(true $(&& $arg.is_plain())*) };
            (one @threads $($arg:ident)*) => { Some(true $(&& $arg.is_plain())*) };
            (one @sign_extension $($arg:ident)*) => { Some(true $(&& $arg.is_plain())*) };
            (one @saturating_float_to_int $($arg:ident)*) => { Some(true $(&& $arg.is_plain())*) };
            (one @wide_arithmetic $($arg:ident)*) => { Some(true $(&& $arg.is_plain())*) };
            (one @$proposal:ident $($arg:ident)*) => {{ $( let _ = $arg; )* None }};
        }
        #[allow(
            unreachable_patterns,
            reason = "the operators that need more than their group are listed first"
        )]
        {
            wasmparser::for_each_operator!(plain)
        }
    }

    /// Writes what the translation reads of what `op` names, in place of the
    /// indices in its bytes.
    fn names(&mut self, op: &Operator<'_>) -> Option<()> {
        match *op {
            Operator::Block { blockty } | Operator::Loop { blockty } | Operator::If { blockty } => {
                let BlockType::FuncType(ty) = blockty else {
                    return None;
                };
                self.signature(self.interned(ty)?)
            }
            Operator::Call { function_index } | Operator::ReturnCall { function_index } => {
                self.call(FuncIndex::from_u32(function_index))
            }
            Operator::CallIndirect {
                type_index,
                table_index,
            }
            | Operator::ReturnCallIndirect {
                type_index,
                table_index,
            } => {
                let ty = self.interned(type_index)?;
                ty.as_u32().hash(&mut self.out);
                self.signature(ty)?;
                self.table(TableIndex::from_u32(table_index))
            }
            Operator::GlobalGet { global_index } | Operator::GlobalSet { global_index } => {
                self.global(GlobalIndex::from_u32(global_index))
            }
            Operator::RefFunc { function_index } => {
                let index = FuncIndex::from_u32(function_index);
                let def = self.translation.module.defined_func_index(index)?;
                let func = &self.translation.module.functions[index];
                if !func.is_escaping() {
                    return None;
                }
                self.offsets
                    .func_refs()
                    .at(func.func_ref)
                    .hash(&mut self.out);
                func.signature
                    .unwrap_module_type_index()
                    .as_u32()
                    .hash(&mut self.out);
                self.callee(def);
                Some(())
            }
            _ => None,
        }
    }

    fn interned(&self, ty: u32) -> Option<ModuleInternedTypeIndex> {
        let index = *self.translation.module.types.get(TypeIndex::from_u32(ty))?;
        Some(index.unwrap_module_type_index())
    }

    fn signature(&mut self, ty: ModuleInternedTypeIndex) -> Option<()> {
        let types = self.types;
        let ty = &types[ty];
        if !ty.is_final || ty.supertype.is_some() || ty.composite_type.shared {
            return None;
        }
        self.function_type(ty.as_func()?)
    }

    fn function_type(&mut self, ty: &WasmFuncType) -> Option<()> {
        for side in [ty.params(), ty.results()] {
            side.len().hash(&mut self.out);
            for ty in side {
                self.out.0.push(value(ty)?);
            }
        }
        Some(())
    }

    fn callee(&mut self, def: DefinedFuncIndex) {
        let next = u32::try_from(self.callees.len()).expect("no more callees than functions");
        let k = *self.number.entry(def).or_insert(next);
        if k == next {
            self.callees.push(def);
        }
        k.hash(&mut self.out);
    }

    fn call(&mut self, index: FuncIndex) -> Option<()> {
        let t = self.translation;
        if let Some(def) = t.module.defined_func_index(index) {
            self.out.0.push(0);
            self.callee(def);
        } else {
            if t.known_imported_functions[index].is_some() {
                return None;
            }
            self.out.0.push(1);
            let vmctx = t.imported_func_vmctx_representative[index].expand();
            for index in [index, vmctx.unwrap_or(index)] {
                self.offsets
                    .imported_functions()
                    .at(index)
                    .hash(&mut self.out);
            }
            t.imported_funcs_never_throw
                .contains(index)
                .hash(&mut self.out);
        }
        let ty = t.module.functions.get(index)?.signature;
        self.signature(ty.unwrap_module_type_index())
    }

    fn table(&mut self, index: TableIndex) -> Option<()> {
        let t = self.translation;
        t.module.tables.get(index)?.hash(&mut self.out);
        let def = t.module.defined_table_index(index);
        def.is_some().hash(&mut self.out);
        match def {
            Some(def) => {
                (t.module.is_exported_table(index) && !t.tables_known_to_importers.contains(def))
                    .hash(&mut self.out);
                self.offsets.tables().at(def).hash(&mut self.out);
            }
            None if t.known_imported_tables[index].is_some() => return None,
            None => self.offsets.imported_tables().at(index).hash(&mut self.out),
        }
        Some(())
    }

    fn global(&mut self, index: GlobalIndex) -> Option<()> {
        let t = self.translation;
        let global = t.module.globals.get(index)?;
        self.out.0.push(value(&global.wasm_ty)?);
        global.mutability.hash(&mut self.out);
        let def = t.module.defined_global_index(index);
        def.is_some().hash(&mut self.out);
        match def {
            Some(def) => {
                // The code holds the value of one that never changes.
                let known = &t.module.global_initializers;
                let known = known.binary_search_by_key(&def, |(def, _)| *def);
                let known = known.ok().map(|i| t.module.global_initializers[i].1);
                match known.filter(|_| !global.mutability) {
                    Some(GlobalConstValue::I32(x)) => (1u8, x).hash(&mut self.out),
                    Some(GlobalConstValue::I64(x)) => (2u8, x).hash(&mut self.out),
                    Some(GlobalConstValue::F32(x)) => (3u8, x).hash(&mut self.out),
                    Some(GlobalConstValue::F64(x)) => (4u8, x).hash(&mut self.out),
                    Some(GlobalConstValue::V128(x)) => (5u8, x).hash(&mut self.out),
                    None => {
                        self.out.0.push(0);
                        (t.module.is_exported_global(index)
                            && !t.globals_known_to_importers.contains(def))
                        .hash(&mut self.out);
                        self.offsets.globals().at(def).hash(&mut self.out);
                    }
                }
            }
            None if t.known_imported_globals[index].is_some() => return None,
            None => self
                .offsets
                .imported_globals()
                .at(index)
                .hash(&mut self.out),
        }
        Some(())
    }

    /// Every memory of the module: an operator's bytes hold a memory's index.
    fn memories(&mut self) {
        let t = self.translation;
        t.module.memories.len().hash(&mut self.out);
        for (index, memory) in t.module.memories.iter() {
            memory.hash(&mut self.out);
            let def = t.module.defined_memory_index(index);
            def.is_some().hash(&mut self.out);
            match def {
                Some(def) => {
                    (t.module.is_exported_memory(index)
                        && !t.memories_known_to_importers.contains(def))
                    .hash(&mut self.out);
                    if memory.shared {
                        self.offsets.memories().at(def).hash(&mut self.out);
                    } else {
                        let owned = t.module.owned_memory_index(def);
                        self.offsets.owned_memories().at(owned).hash(&mut self.out);
                    }
                }
                None => {
                    self.offsets
                        .imported_memories()
                        .at(index)
                        .hash(&mut self.out);
                    t.known_imported_memories[index]
                        .map(|m| (m.module, m.index))
                        .hash(&mut self.out);
                }
            }
        }
    }
}

fn value(ty: &WasmValType) -> Option<u8> {
    match ty {
        WasmValType::I32 => Some(0),
        WasmValType::I64 => Some(1),
        WasmValType::F32 => Some(2),
        WasmValType::F64 => Some(3),
        WasmValType::V128 => Some(4),
        WasmValType::Ref(_) => None,
    }
}

impl BodyKey {
    /// The entry of the translated function `func`, whose CLIF has key `clif`;
    /// `None` when it names what a key does not say.
    pub fn entry(&self, clif: &[u8], func: &Function) -> Option<Vec<u8>> {
        let base = func.params.base_srcloc();
        let base = if base.is_default() {
            NO_BASE
        } else {
            base.bits().checked_sub(self.start)?
        };
        let mut out = vec![VERSION];
        out.extend_from_slice(clif);
        out.extend_from_slice(&base.to_le_bytes());
        for name in func.params.user_named_funcs().values() {
            let of = |def| self.number.get(&def).copied();
            let (kind, a, b) = match FuncKey::from_raw_parts(name.namespace, name.index) {
                FuncKey::DefinedWasmFunction(_, def) => (WASM, 0, of(def)?),
                FuncKey::ArrayToWasmTrampoline(_, def) => (ARRAY, 0, of(def)?),
                key if matches!(
                    key.kind(),
                    FuncKeyKind::WasmToBuiltinTrampoline | FuncKeyKind::PulleyHostCall
                ) =>
                {
                    (FIXED, name.namespace, name.index)
                }
                _ => return None,
            };
            out.push(kind);
            out.extend_from_slice(&a.to_le_bytes());
            out.extend_from_slice(&b.to_le_bytes());
        }
        Some(out)
    }

    /// The CLIF key of an [`entry`](Self::entry). `func` gets what the code
    /// under that key reads of its function.
    pub fn read(
        &self,
        translation: &ModuleTranslation<'_>,
        entry: &[u8],
        func: &mut Function,
    ) -> Option<[u8; 32]> {
        let (&[version], rest) = entry.split_first_chunk::<1>()?;
        let (clif, rest) = rest.split_first_chunk::<32>()?;
        let (base, rest) = rest.split_first_chunk::<4>()?;
        if version != VERSION || rest.len() % 9 != 0 {
            return None;
        }
        let module = translation.module_index();
        let base = u32::from_le_bytes(*base);
        if base != NO_BASE {
            let base = SourceLoc::new(self.start.checked_add(base)?);
            func.params.ensure_base_srcloc(base);
        }
        for name in rest.chunks_exact(9) {
            let a = u32::from_le_bytes(name[1..5].try_into().ok()?);
            let b = u32::from_le_bytes(name[5..9].try_into().ok()?);
            let callee = || self.callees.get(usize::try_from(b).ok()?).copied();
            let (namespace, index) = match name[0] {
                WASM => FuncKey::DefinedWasmFunction(module, callee()?).into_raw_parts(),
                ARRAY => FuncKey::ArrayToWasmTrampoline(module, callee()?).into_raw_parts(),
                FIXED => (a, b),
                _ => return None,
            };
            func.declare_imported_user_function(UserExternalName { namespace, index });
        }
        Some(*clif)
    }
}
