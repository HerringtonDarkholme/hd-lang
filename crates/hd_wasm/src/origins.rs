//! Off-band source origins. They never participate in optimization or encoding.

/// A module and its optional development-tool source information.
#[derive(Clone, Debug)]
pub struct MappedModule {
    pub wasm: Vec<u8>,
    pub functions: Vec<FunctionOrigins>,
}

/// Source origins of one final Wasm function, including generated functions.
#[derive(Clone, Debug)]
pub struct FunctionOrigins {
    pub index: u32,
    pub name: String,
    /// The source TIR item's stable path; generated runtime helpers have none.
    pub item: Option<String>,
    /// An instance's type arguments, each by its printed name (`i32`,
    /// `main.Body`); empty for a function of no type parameter.
    pub type_args: Vec<String>,
    /// Origins before module optimization/lowering, for pass regression checks.
    pub before_opt: Vec<Option<u32>>,
    /// Count/free operations that survived optimization, with source type labels.
    pub counts: Vec<crate::views::CountOperation>,
    /// One entry per encoded instruction, including the final implicit `end`.
    pub instructions: Vec<InstructionOrigin>,
    /// Each Wasm local's name, by index, parameters first: TIR local `N`
    /// as `$N` (`$N.K` for its `K`th value when it has several), a role
    /// (`frame`, `env`, `ctx`, `providerN`, `providerN.vtable`,
    /// `args`), or `None` for a temporary.
    pub locals: Vec<Option<String>>,
    /// Each static data address the body pushes, with what it holds.
    pub statics: Vec<(u32, StaticData)>,
    /// Each global the body names: its index and its name.
    pub globals: Vec<(u32, String)>,
}

/// What a static data address holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StaticData {
    /// Bytes, such as a string literal's.
    Bytes(Vec<u8>),
    /// A named object: `empty-object`, `empty-buffer`, `""`, or the path
    /// of the top-level binding a static slot holds.
    Named(String),
    /// A vtable: the function index of each slot.
    VTable(Vec<u32>),
}

/// One encoded instruction's offset and originating TIR instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InstructionOrigin {
    /// Byte offset within the function body, including its local declarations.
    pub offset: u32,
    /// An instruction of `FunctionOrigins::item`, resolvable through its syntax map.
    pub origin: Option<u32>,
}
