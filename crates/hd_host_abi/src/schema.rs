//! Package host contracts contain data, never executable JavaScript, in
//! toolchain ABI v2. Separate build metadata records the optimization level.

use std::collections::{BTreeMap, BTreeSet};

pub const SECTION: &str = "hd.capabilities";
/// Build metadata: version 1, then 0 for dev or 1 for optimized.
pub const BUILD_SECTION: &str = "hd.build";
pub const VERSION: u32 = 2;
const MAX_DEPTH: usize = 32;

/// The exact selected package, version, and package-relative trait name.
/// Local packages use a directory hash, never an absolute path here.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Identity {
    pub package: String,
    pub version: String,
    pub trait_path: String,
}

/// `package@version/trait_path`, or `package/trait_path` for a local
/// package, whose identity has no version
/// (`module.host.package.local-identity`). The JS host's `identityName`
/// (`host/core-package.ts`) writes the same text.
impl std::fmt::Display for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.version.is_empty() {
            write!(f, "{}/{}", self.package, self.trait_path)
        } else {
            write!(f, "{}@{}/{}", self.package, self.version, self.trait_path)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Void,
    Bool,
    Char,
    Int {
        bits: u8,
        signed: bool,
    },
    F32,
    F64,
    String,
    Bytes,
    List(Box<Self>),
    Option(Box<Self>),
    Tuple(Vec<Self>),
    Record(String, Vec<Field>),
    Enum(String, Vec<Variant>),
    Result(Box<Self>, Box<Self>),
    /// `Map[K, V]`: its entry count, then each key and value in the
    /// order the map holds them.
    Map(Box<Self>, Box<Self>),
    /// A private-field boundary's Serialize/Deserialize value (typed transport).
    Json,
    /// The import module of a host-returned handle interface.
    Handle(String),
    /// A recursive struct or enum: `Rec(id, body)` binds `id`, and each
    /// [`Value::Ref`] of `id` inside `body` is the whole type again. A
    /// `Ref` lies under a list, an option, an enum or a result between it
    /// and its binder, so every value of the type is finite.
    Rec(u32, Box<Self>),
    /// The recursive type its enclosing `Rec` of the same id binds.
    Ref(u32),
    /// A method's whole result `never`: the call never returns, and a
    /// provider that returns broke its contract
    /// (`module.boundary.never-result`). No other position holds it.
    Never,
    /// A local reference a method that returns at once lends its native
    /// provider (`module.host.package.native-references`): `&T` or
    /// `&mut T` of a number ([`crate::c::Param::Ref`]), or of a list of
    /// numbers or an `AsSpan` of them ([`crate::c::Param::List`]). It
    /// crosses as its address, and its length for a list, as the C value
    /// table's row does, so the provider reads it, and writes a `&mut`
    /// one, in the guest heap until the call returns. Only a whole
    /// parameter holds it.
    Lent(crate::c::Param),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub value: Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variant {
    pub name: String,
    pub fields: Vec<Field>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Method {
    /// Wasm import name, qualified for an inherited method when necessary.
    pub name: String,
    /// The plain JavaScript method name, independent of import qualification.
    pub member: String,
    pub params: Vec<Field>,
    pub result: Value,
    pub suspends: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interface {
    pub identity: Identity,
    pub module: String,
    /// Root-program source paths for explicit registration, not identity.
    pub selectors: Vec<String>,
    /// Handles come from provider results, rather than startup registration.
    pub handle: bool,
    /// Reachable slots only, in source order. Uncalled slots have no import.
    pub methods: Vec<Method>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Contract {
    /// Emission sorts these by nominal identity and role.
    pub interfaces: Vec<Interface>,
}

/// The imports one contract describes, including handle release, indexed
/// once by module, then name: each maps to the method it calls, as
/// (interface, method) indices and the [`Part`] of the call it is; a
/// `$release` maps to its handle interface, method 0. Building it is one
/// pass over the contract's methods; a probe is two ordered-map lookups.
#[derive(Clone, Debug, Default)]
pub struct Imports(BTreeMap<Box<str>, Names>);

/// One module's import names and the method call each names.
type Names = BTreeMap<Box<str>, (usize, usize, Part)>;

/// Which import of a method a name is: a plain method's one call, a
/// suspending method's `.start` or `.finish`, or a handle trait's
/// `$release`. A handle method's `Call` or `Start` takes the handle first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Call,
    Start,
    Finish,
    Release,
}

impl Imports {
    #[must_use]
    pub fn new(contract: &Contract) -> Self {
        let mut modules: BTreeMap<Box<str>, Names> = BTreeMap::new();
        for (i, interface) in contract.interfaces.iter().enumerate() {
            let names = modules.entry(interface.module.as_str().into()).or_default();
            if interface.handle {
                names.insert("$release".into(), (i, 0, Part::Release));
            }
            for (n, method) in interface.methods.iter().enumerate() {
                let call = |part| (i, n, part);
                if method.suspends {
                    names.insert(format!("{}.start", method.name).into(), call(Part::Start));
                    names.insert(format!("{}.finish", method.name).into(), call(Part::Finish));
                } else {
                    names.insert(method.name.as_str().into(), call(Part::Call));
                }
            }
        }
        Self(modules)
    }

    /// Whether the contract describes the import `module` `name`.
    #[must_use]
    pub fn describes(&self, module: &str, name: &str) -> bool {
        self.0
            .get(module)
            .is_some_and(|names| names.contains_key(name))
    }

    /// The method the import `module` `name` calls, and which part of its
    /// call it is.
    #[must_use]
    pub fn call(&self, module: &str, name: &str) -> Option<(usize, usize, Part)> {
        self.0.get(module)?.get(name).copied()
    }
}

impl Contract {
    /// A deterministic, length-delimited representation. The compiler
    /// validates its own constructed contract before embedding these bytes.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer(Vec::new());
        w.0.extend_from_slice(&VERSION.to_le_bytes());
        w.len(self.interfaces.len());
        for i in &self.interfaces {
            w.string(&i.identity.package);
            w.string(&i.identity.version);
            w.string(&i.identity.trait_path);
            w.string(&i.module);
            w.len(i.selectors.len());
            for selector in &i.selectors {
                w.string(selector);
            }
            w.0.push(u8::from(i.handle));
            w.len(i.methods.len());
            for m in &i.methods {
                w.string(&m.name);
                w.string(&m.member);
                w.0.push(u8::from(m.suspends));
                w.fields(&m.params);
                w.value(&m.result);
            }
        }
        w.0
    }

    /// Reject unknown versions/tags, truncation, trailing bytes, identity
    /// collisions, missing handle interfaces, and recursive/deep schemas.
    pub fn decode(bytes: &[u8]) -> Result<Self, &'static str> {
        let mut r = Reader { bytes, at: 0 };
        let version = r.take(4)?;
        if version != VERSION.to_le_bytes() {
            return Err("unsupported package host ABI version");
        }
        let mut interfaces = Vec::new();
        for _ in 0..r.len()? {
            let identity = Identity {
                package: r.string()?,
                version: r.string()?,
                trait_path: r.string()?,
            };
            let module = r.string()?;
            let selectors = (0..r.len()?)
                .map(|_| r.string())
                .collect::<Result<Vec<_>, _>>()?;
            let handle = r.boolean()?;
            let mut methods = Vec::new();
            for _ in 0..r.len()? {
                methods.push(Method {
                    name: r.string()?,
                    member: r.string()?,
                    suspends: r.boolean()?,
                    params: r.named_values(0)?,
                    result: r.value(0)?,
                });
            }
            interfaces.push(Interface {
                identity,
                module,
                selectors,
                handle,
                methods,
            });
        }
        if r.at != bytes.len() {
            return Err("trailing package host contract bytes");
        }
        let contract = Self { interfaces };
        contract.validate()?;
        if contract.encode() != bytes {
            return Err("noncanonical package host contract");
        }
        Ok(contract)
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        let mut identities = BTreeSet::new();
        let mut modules = BTreeSet::new();
        let mut selectors = BTreeSet::new();
        for i in &self.interfaces {
            if i.identity.package.is_empty()
                || i.identity.trait_path.is_empty()
                || !i.module.starts_with("hd:pkg:")
                || i.module.len() == "hd:pkg:".len()
            {
                return Err("invalid package host identity or namespace");
            }
            if !identities.insert((&i.identity, i.handle)) || !modules.insert(&i.module) {
                return Err("duplicate package host identity or namespace");
            }
            for selector in &i.selectors {
                let parts: Vec<_> = selector.split('.').collect();
                if i.handle
                    || parts.len() < 2
                    || !matches!(parts[0], "pkg" | "dep")
                    || parts.iter().any(|p| p.is_empty())
                    || !selectors.insert(selector)
                {
                    return Err("invalid or duplicate package host selector");
                }
            }
            let mut names = BTreeSet::new();
            let mut imports = BTreeSet::new();
            if i.handle {
                imports.insert("$release".to_owned());
            }
            for m in &i.methods {
                if m.name.is_empty() || m.member.is_empty() || !names.insert(&m.name) {
                    return Err("empty or duplicate package host method");
                }
                let expanded = if m.suspends {
                    vec![format!("{}.start", m.name), format!("{}.finish", m.name)]
                } else {
                    vec![m.name.clone()]
                };
                for name in expanded {
                    if !imports.insert(name) {
                        return Err("colliding package host import names");
                    }
                }
                // A whole parameter may be lent (`Value::Lent`), by a
                // method that returns at once: a suspending call outlives
                // the frame that lends it.
                let mut values = Vec::with_capacity(m.params.len() + 1);
                for p in &m.params {
                    match &p.value {
                        Value::Lent(crate::c::Param::Ref { .. } | crate::c::Param::List { .. })
                            if !m.suspends => {}
                        Value::Lent(_) => return Err("invalid lent package host parameter"),
                        v => values.push(v),
                    }
                }
                values.extend((m.result != Value::Never).then_some(&m.result));
                for v in values {
                    self.validate_value(v, 0, &mut Binders::default())?;
                }
            }
        }
        Ok(())
    }

    fn validate_value(
        &self,
        v: &Value,
        depth: usize,
        binders: &mut Binders,
    ) -> Result<(), &'static str> {
        if depth > MAX_DEPTH {
            return Err("package host value nesting exceeds the boundary limit");
        }
        // A list, an option, a result or an enum of more than one variant
        // guards every binder around it: each has a value without the part
        // below it, so a `Ref` there is a finite value's part.
        let guard = binders.guard;
        if matches!(
            v,
            Value::List(_) | Value::Option(_) | Value::Result(..) | Value::Map(..)
        ) || matches!(v, Value::Enum(_, vs) if vs.len() > 1)
        {
            binders.guard = binders.ids.len();
        }
        let checked = self.validate_shape(v, depth, binders);
        binders.guard = guard;
        checked
    }

    fn validate_shape(
        &self,
        v: &Value,
        depth: usize,
        binders: &mut Binders,
    ) -> Result<(), &'static str> {
        match v {
            Value::Int { bits, .. } if ![8, 16, 32, 64].contains(bits) => {
                return Err("invalid package host integer width");
            }
            Value::Never => return Err("`never` outside a package host method's whole result"),
            Value::Lent(_) => return Err("a lent reference outside a package host parameter"),
            Value::Handle(module)
                if !self
                    .interfaces
                    .iter()
                    .any(|i| i.handle && &i.module == module) =>
            {
                return Err("missing package host handle interface");
            }
            Value::List(t) | Value::Option(t) => self.validate_value(t, depth + 1, binders)?,
            Value::Result(a, b) | Value::Map(a, b) => {
                self.validate_value(a, depth + 1, binders)?;
                self.validate_value(b, depth + 1, binders)?;
            }
            Value::Tuple(ts) => {
                for t in ts {
                    self.validate_value(t, depth + 1, binders)?;
                }
            }
            Value::Record(_, fs) => self.validate_fields(fs, depth + 1, binders)?,
            Value::Enum(_, vs) => {
                let mut names = BTreeSet::new();
                for variant in vs {
                    if variant.name.is_empty() || !names.insert(&variant.name) {
                        return Err("empty or duplicate package host variant");
                    }
                    self.validate_fields(&variant.fields, depth + 1, binders)?;
                }
            }
            Value::Rec(id, body) => {
                if binders.ids.contains(id)
                    || !matches!(**body, Value::Record(_, _) | Value::Enum(_, _))
                {
                    return Err("invalid package host recursive type");
                }
                binders.ids.push(*id);
                let checked = self.validate_value(body, depth + 1, binders);
                binders.ids.pop();
                checked?;
            }
            Value::Ref(id) => match binders.ids.iter().rposition(|b| b == id) {
                Some(at) if at < binders.guard => {}
                _ => return Err("unbound or unguarded package host recursive type"),
            },
            _ => {}
        }
        Ok(())
    }

    fn validate_fields(
        &self,
        fs: &[Field],
        depth: usize,
        binders: &mut Binders,
    ) -> Result<(), &'static str> {
        let mut names = BTreeSet::new();
        for f in fs {
            if f.name.is_empty() || !names.insert(&f.name) {
                return Err("empty or duplicate package host field");
            }
            self.validate_value(&f.value, depth, binders)?;
        }
        Ok(())
    }
}

/// The recursive types around a value being validated, outermost first,
/// and how many of them a list, option, enum or result guards.
#[derive(Default)]
struct Binders {
    ids: Vec<u32>,
    guard: usize,
}

pub(crate) struct Writer(pub(crate) Vec<u8>);
impl Writer {
    pub(crate) fn len(&mut self, n: usize) {
        self.number(u32::try_from(n).expect("Wasm contract length"));
    }
    pub(crate) fn number(&mut self, n: u32) {
        hd_base::leb::put(&mut self.0, u64::from(n));
    }
    pub(crate) fn string(&mut self, s: &str) {
        self.len(s.len());
        self.0.extend_from_slice(s.as_bytes());
    }
    fn values(&mut self, vs: &[Value]) {
        self.len(vs.len());
        for v in vs {
            self.value(v);
        }
    }
    fn fields(&mut self, fs: &[Field]) {
        self.len(fs.len());
        for f in fs {
            self.string(&f.name);
            self.value(&f.value);
        }
    }
    fn value(&mut self, v: &Value) {
        self.0.push(match v {
            Value::Void => 0,
            Value::Bool => 1,
            Value::Char => 2,
            Value::Int { .. } => 3,
            Value::F32 => 4,
            Value::F64 => 5,
            Value::String => 6,
            Value::Bytes => 7,
            Value::List(_) => 8,
            Value::Option(_) => 9,
            Value::Tuple(_) => 10,
            Value::Record(_, _) => 11,
            Value::Enum(_, _) => 12,
            Value::Result(..) => 13,
            Value::Json => 14,
            Value::Handle(_) => 15,
            Value::Rec(..) => 16,
            Value::Ref(_) => 17,
            Value::Map(..) => 18,
            Value::Never => 19,
            Value::Lent(_) => 20,
        });
        match v {
            Value::Int { bits, signed } => self.0.extend_from_slice(&[*bits, u8::from(*signed)]),
            Value::List(t) | Value::Option(t) => self.value(t),
            Value::Tuple(ts) => self.values(ts),
            Value::Record(name, fs) => {
                self.string(name);
                self.fields(fs);
            }
            Value::Enum(name, vs) => {
                self.string(name);
                self.len(vs.len());
                for variant in vs {
                    self.string(&variant.name);
                    self.fields(&variant.fields);
                }
            }
            Value::Result(a, b) | Value::Map(a, b) => {
                self.value(a);
                self.value(b);
            }
            Value::Handle(module) => self.string(module),
            Value::Rec(id, body) => {
                self.number(*id);
                self.value(body);
            }
            Value::Ref(id) => self.number(*id),
            Value::Lent(param) => {
                let (num, mutable, list) = match *param {
                    crate::c::Param::Ref { num, mutable } => (num, mutable, false),
                    crate::c::Param::List { num, mutable } => (num, mutable, true),
                    // ruled out: `Contract::validate` admits only these
                    // two rows, and only it builds a contract's bytes.
                    _ => (crate::c::Num::U8, false, false),
                };
                self.0
                    .extend_from_slice(&[num.code(), u8::from(mutable), u8::from(list)]);
            }
            _ => {}
        }
    }
}

pub(crate) struct Reader<'a> {
    pub(crate) bytes: &'a [u8],
    pub(crate) at: usize,
}
impl<'a> Reader<'a> {
    pub(crate) fn take(&mut self, n: usize) -> Result<&'a [u8], &'static str> {
        let end = self
            .at
            .checked_add(n)
            .ok_or("oversized package host contract")?;
        let b = self
            .bytes
            .get(self.at..end)
            .ok_or("truncated package host contract")?;
        self.at = end;
        Ok(b)
    }
    pub(crate) fn byte(&mut self) -> Result<u8, &'static str> {
        Ok(self.take(1)?[0])
    }
    pub(crate) fn boolean(&mut self) -> Result<bool, &'static str> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err("invalid package host boolean"),
        }
    }
    pub(crate) fn len(&mut self) -> Result<usize, &'static str> {
        let n = self.number()? as usize;
        if n <= self.bytes.len() - self.at {
            Ok(n)
        } else {
            Err("truncated package host contract vector")
        }
    }
    pub(crate) fn number(&mut self) -> Result<u32, &'static str> {
        let start = self.at;
        hd_base::leb::get(self.bytes, &mut self.at, u32::BITS)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| {
                if self.at - start == (u32::BITS as usize).div_ceil(7) {
                    "oversized package host contract length"
                } else {
                    "truncated package host contract"
                }
            })
    }
    pub(crate) fn string(&mut self) -> Result<String, &'static str> {
        let n = self.len()?;
        String::from_utf8(self.take(n)?.to_vec())
            .map_err(|_| "invalid UTF-8 in package host contract")
    }
    fn values(&mut self, depth: usize) -> Result<Vec<Value>, &'static str> {
        (0..self.len()?).map(|_| self.value(depth)).collect()
    }
    fn fields(&mut self, depth: usize) -> Result<Vec<Field>, &'static str> {
        self.named_values(depth + 1)
    }
    fn named_values(&mut self, depth: usize) -> Result<Vec<Field>, &'static str> {
        (0..self.len()?)
            .map(|_| {
                Ok(Field {
                    name: self.string()?,
                    value: self.value(depth)?,
                })
            })
            .collect()
    }
    fn value(&mut self, depth: usize) -> Result<Value, &'static str> {
        if depth > MAX_DEPTH {
            return Err("package host value nesting exceeds the boundary limit");
        }
        Ok(match self.byte()? {
            0 => Value::Void,
            1 => Value::Bool,
            2 => Value::Char,
            3 => Value::Int {
                bits: self.byte()?,
                signed: self.boolean()?,
            },
            4 => Value::F32,
            5 => Value::F64,
            6 => Value::String,
            7 => Value::Bytes,
            8 => Value::List(Box::new(self.value(depth + 1)?)),
            9 => Value::Option(Box::new(self.value(depth + 1)?)),
            10 => Value::Tuple(self.values(depth + 1)?),
            11 => Value::Record(self.string()?, self.fields(depth)?),
            12 => Value::Enum(
                self.string()?,
                (0..self.len()?)
                    .map(|_| {
                        Ok(Variant {
                            name: self.string()?,
                            fields: self.fields(depth)?,
                        })
                    })
                    .collect::<Result<_, &'static str>>()?,
            ),
            13 => Value::Result(
                Box::new(self.value(depth + 1)?),
                Box::new(self.value(depth + 1)?),
            ),
            14 => Value::Json,
            15 => Value::Handle(self.string()?),
            16 => Value::Rec(self.number()?, Box::new(self.value(depth + 1)?)),
            17 => Value::Ref(self.number()?),
            18 => Value::Map(
                Box::new(self.value(depth + 1)?),
                Box::new(self.value(depth + 1)?),
            ),
            19 => Value::Never,
            20 => {
                let num = crate::c::Num::of(self.byte()?)?;
                let mutable = self.boolean()?;
                if self.boolean()? {
                    Value::Lent(crate::c::Param::List { num, mutable })
                } else {
                    Value::Lent(crate::c::Param::Ref { num, mutable })
                }
            }
            _ => return Err("unknown package host value codec"),
        })
    }
}

/// The package contract, its C tables and compilation level, read in one
/// section walk.
pub struct ModuleMetadata {
    pub contract: Option<Contract>,
    /// The C table of each C-bound root interface (`crate::c`).
    pub c_tables: Vec<crate::c::Table>,
    pub opt_level: hd_base::OptLevel,
}

/// Read metadata without decoding code bodies; the engine validates the Wasm.
/// Cost: one pass over section headers and custom names, borrowing payloads.
pub fn module_metadata(wasm: &[u8]) -> Result<ModuleMetadata, &'static str> {
    if wasm.get(..8) != Some(b"\0asm\x01\0\0\0") {
        return Err("not a core Wasm module");
    }
    let mut r = Reader { bytes: wasm, at: 8 };
    let mut contract = None;
    let mut c_tables = None;
    let mut opt_level = None;
    while r.at < wasm.len() {
        let kind = r.byte()?;
        let size = r.len()?;
        let bytes = r.take(size)?;
        if kind != 0 {
            continue;
        }
        let mut section = Reader { bytes, at: 0 };
        let name = section.string()?;
        if name == SECTION {
            if contract.is_some() {
                return Err("duplicate package host contract section");
            }
            contract = Some(Contract::decode(&bytes[section.at..])?);
        } else if name == crate::c::SECTION {
            if c_tables.is_some() {
                return Err("duplicate C table section");
            }
            c_tables = Some(crate::c::decode(&bytes[section.at..])?);
        } else if name == BUILD_SECTION {
            if opt_level.is_some() {
                return Err("duplicate build profile section");
            }
            opt_level = Some(match &bytes[section.at..] {
                [1, 0] => hd_base::OptLevel::Dev,
                [1, 1] => hd_base::OptLevel::Optimized,
                _ => return Err("invalid build profile section; rebuild the module"),
            });
        }
    }
    let c_tables = c_tables.unwrap_or_default();
    // Each table names an interface of the contract of its role, once.
    let interfaces: BTreeSet<(&str, bool)> = contract
        .iter()
        .flat_map(|c| &c.interfaces)
        .map(|i| (i.module.as_str(), i.handle))
        .collect();
    let mut named = BTreeSet::new();
    if c_tables.iter().any(|t| {
        !interfaces.contains(&(t.module.as_str(), t.handle)) || !named.insert(t.module.as_str())
    }) {
        return Err("a C table names no interface of the package host contract, or one twice");
    }
    Ok(ModuleMetadata {
        contract,
        c_tables,
        opt_level: opt_level.unwrap_or_default(),
    })
}

/// Read the package contract, preserving the existing metadata validation.
pub fn from_wasm(wasm: &[u8]) -> Result<Option<Contract>, &'static str> {
    module_metadata(wasm).map(|metadata| metadata.contract)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn identity_names_its_version_only_when_it_has_one() {
        let fetched = Identity {
            package: "example.org/sdk".into(),
            version: "1.2.3".into(),
            trait_path: "server.Server".into(),
        };
        assert_eq!(fetched.to_string(), "example.org/sdk@1.2.3/server.Server");
        let local = Identity {
            package: "local:7269fb96".into(),
            version: String::new(),
            trait_path: "main.Server".into(),
        };
        assert_eq!(local.to_string(), "local:7269fb96/main.Server");
    }

    fn params(values: Vec<Value>) -> Vec<Field> {
        values
            .into_iter()
            .enumerate()
            .map(|(n, value)| Field {
                name: format!("p{n}"),
                value,
            })
            .collect()
    }

    /// `enum Tree: Leaf | Node(kids: List[kid])`.
    fn tree(kid: Value) -> Value {
        Value::Enum(
            "Sample".into(),
            vec![
                Variant {
                    name: "Leaf".into(),
                    fields: vec![],
                },
                Variant {
                    name: "Node".into(),
                    fields: vec![Field {
                        name: "kids".into(),
                        value: Value::List(Box::new(kid)),
                    }],
                },
            ],
        )
    }

    #[test]
    fn recursive_types_are_bound_unshadowed_and_guarded() {
        let with = |v: Value| {
            let mut c = sample();
            c.interfaces[0].methods[0].result = v;
            c
        };
        // A recursive type nested in another, each with its own number.
        let nested = Value::Rec(
            0,
            Box::new(tree(Value::Rec(
                1,
                Box::new(tree(Value::Tuple(vec![Value::Ref(0), Value::Ref(1)]))),
            ))),
        );
        let c = with(nested);
        assert_eq!(Contract::decode(&c.encode()).unwrap(), c);
        let refused = [
            Value::Ref(0),
            Value::Rec(0, Box::new(tree(Value::Ref(1)))),
            Value::Rec(
                0,
                Box::new(tree(Value::Rec(0, Box::new(tree(Value::Ref(0)))))),
            ),
            Value::Rec(0, Box::new(Value::List(Box::new(Value::Ref(0))))),
            // A record or a one-variant enum straight back to itself has no
            // finite value.
            Value::Rec(
                0,
                Box::new(Value::Record(
                    "Sample".into(),
                    vec![Field {
                        name: "next".into(),
                        value: Value::Ref(0),
                    }],
                )),
            ),
            Value::Rec(
                0,
                Box::new(Value::Enum(
                    "Sample".into(),
                    vec![Variant {
                        name: "Only".into(),
                        fields: vec![Field {
                            name: "next".into(),
                            value: Value::Ref(0),
                        }],
                    }],
                )),
            ),
        ];
        for v in refused {
            let c = with(v.clone());
            assert!(c.validate().is_err(), "{v:?}");
            assert!(Contract::decode(&c.encode()).is_err(), "{v:?}");
        }
    }

    pub(crate) fn sample() -> Contract {
        Contract {
            interfaces: vec![
                Interface {
                    identity: Identity {
                        package: "example.org/ui".into(),
                        version: "1.2.3".into(),
                        trait_path: "screen.Surface".into(),
                    },
                    module: "hd:pkg:surface".into(),
                    selectors: vec!["pkg.screen.Surface".into()],
                    handle: false,
                    methods: vec![Method {
                        name: "draw".into(),
                        member: "draw".into(),
                        params: params(vec![
                            Value::Bool,
                            Value::Char,
                            Value::Int {
                                bits: 64,
                                signed: true,
                            },
                            Value::Int {
                                bits: 8,
                                signed: false,
                            },
                            Value::F32,
                            Value::F64,
                            Value::String,
                            Value::Bytes,
                            Value::List(Box::new(Value::String)),
                            Value::Option(Box::new(Value::Json)),
                            Value::Tuple(vec![
                                Value::Void,
                                Value::Int {
                                    bits: 32,
                                    signed: false,
                                },
                            ]),
                            Value::Record(
                                "Sample".into(),
                                vec![Field {
                                    name: "text".into(),
                                    value: Value::String,
                                }],
                            ),
                            Value::Enum(
                                "Sample".into(),
                                vec![Variant {
                                    name: "Click".into(),
                                    fields: vec![Field {
                                        name: "node".into(),
                                        value: Value::Int {
                                            bits: 64,
                                            signed: false,
                                        },
                                    }],
                                }],
                            ),
                            Value::Rec(0, Box::new(tree(Value::Ref(0)))),
                        ]),
                        result: Value::Result(
                            Box::new(Value::Handle("hd:pkg:events".into())),
                            Box::new(Value::String),
                        ),
                        suspends: true,
                    }],
                },
                Interface {
                    identity: Identity {
                        package: "example.org/ui".into(),
                        version: "1.2.3".into(),
                        trait_path: "screen.Events".into(),
                    },
                    module: "hd:pkg:events".into(),
                    selectors: Vec::new(),
                    handle: true,
                    methods: vec![Method {
                        name: "close".into(),
                        member: "close".into(),
                        params: vec![],
                        result: Value::Void,
                        suspends: false,
                    }],
                },
            ],
        }
    }

    #[test]
    fn contract_numbers_keep_their_wire_bytes_and_32_bit_errors() {
        for (value, bytes) in [
            (0, vec![0]),
            (127, vec![127]),
            (128, vec![128, 1]),
            (16_384, vec![128, 128, 1]),
            (u32::MAX, vec![255, 255, 255, 255, 15]),
        ] {
            let mut writer = super::Writer(Vec::new());
            writer.number(value);
            assert_eq!(writer.0, bytes);
            let mut reader = super::Reader {
                bytes: &bytes,
                at: 0,
            };
            assert_eq!(reader.number(), Ok(value));
            assert_eq!(reader.at, bytes.len());
        }
        for (bytes, error) in [
            (
                vec![128, 128, 128, 128, 16],
                "oversized package host contract length",
            ),
            (
                vec![128, 128, 128, 128, 128, 0],
                "oversized package host contract length",
            ),
            (vec![128, 128, 128, 128], "truncated package host contract"),
        ] {
            let mut reader = super::Reader {
                bytes: &bytes,
                at: 0,
            };
            assert_eq!(reader.number(), Err(error));
            assert_eq!(reader.at, bytes.len().min(5));
        }
        let mut reader = super::Reader {
            bytes: &[128, 0],
            at: 0,
        };
        assert_eq!(
            reader.number(),
            Ok(0),
            "the preexisting padded representation stays accepted"
        );
    }

    #[test]
    fn package_contract_round_trips_all_value_forms() {
        let c = sample();
        assert_eq!(Contract::decode(&c.encode()).unwrap(), c);
        assert_eq!(
            Contract::decode(&Contract::default().encode()).unwrap(),
            Contract::default()
        );
    }

    /// A lent reference (`module.host.package.native-references`) round
    /// trips as a whole parameter of a method that returns at once, and
    /// is refused anywhere else: in a result, inside another value, or on
    /// a suspending method.
    #[test]
    fn a_lent_reference_is_a_whole_parameter_of_a_method_that_returns_at_once() {
        use crate::c::{Num, Param};
        let lent = |param| Field {
            name: "column".into(),
            value: Value::Lent(param),
        };
        let mut c = sample();
        let m = &mut c.interfaces[0].methods[0];
        m.suspends = false;
        m.params = vec![
            lent(Param::List {
                num: Num::U32,
                mutable: false,
            }),
            lent(Param::Ref {
                num: Num::F64,
                mutable: true,
            }),
            Field {
                name: "tag".into(),
                value: Value::Int {
                    bits: 32,
                    signed: false,
                },
            },
        ];
        m.result = Value::Void;
        assert_eq!(Contract::decode(&c.encode()).unwrap(), c);
        let mut suspends = c.clone();
        suspends.interfaces[0].methods[0].suspends = true;
        assert!(suspends.validate().is_err());
        let mut nested = c.clone();
        nested.interfaces[0].methods[0].params[2].value =
            Value::List(Box::new(Value::Lent(Param::List {
                num: Num::U8,
                mutable: false,
            })));
        assert!(nested.validate().is_err());
        let mut result = c.clone();
        result.interfaces[0].methods[0].result = Value::Lent(Param::Ref {
            num: Num::U8,
            mutable: false,
        });
        assert!(result.validate().is_err());
        let mut scalar = c;
        scalar.interfaces[0].methods[0].params[0].value = Value::Lent(Param::Num(Num::U8));
        assert!(scalar.validate().is_err());
    }

    #[test]
    fn source_names_round_trip_and_cost_one_length_prefix_plus_utf8() {
        let mut c = sample();
        let m = &mut c.interfaces[0].methods[0];
        m.params = vec![Field {
            name: String::new(),
            value: Value::Record(String::new(), vec![]),
        }];
        m.result = Value::Enum(String::new(), vec![]);
        let unnamed = c.encode().len();
        c.interfaces[0].methods[0].params[0].name = "commands".into();
        c.interfaces[0].methods[0].params[0].value = Value::Record("Command".into(), vec![]);
        c.interfaces[0].methods[0].result = Value::Enum("UiEvent".into(), vec![]);
        let named = c.encode();
        // Compared with v1, each occurrence also adds the one-byte prefix
        // already present in `unnamed`: +9 for commands, +8 per type.
        assert_eq!(named.len() - unnamed, 8 + 7 + 7);
        assert_eq!(Contract::decode(&named).unwrap(), c);
        let long_name = "界".repeat(43); // 129 UTF-8 bytes: a two-byte ULEB length.
        c.interfaces[0].methods[0].params[0].name = long_name;
        assert_eq!(c.encode().len() - named.len(), 129 - 8 + 1);
        assert_eq!(Contract::decode(&c.encode()).unwrap(), c);
        assert!(Contract::decode(&[1, 0, 0, 0, 0]).is_err());
    }

    #[test]
    fn hostile_contract_bytes_never_partially_decode() {
        let bytes = sample().encode();
        for len in 0..bytes.len() {
            assert!(Contract::decode(&bytes[..len]).is_err(), "prefix {len}");
        }
        let mut bad = bytes.clone();
        bad[0] = 255;
        assert!(Contract::decode(&bad).is_err());
        let mut bad = bytes.clone();
        *bad.last_mut().unwrap() = 255;
        assert!(Contract::decode(&bad).is_err());
        let mut bad = bytes;
        bad.push(0);
        assert!(Contract::decode(&bad).is_err());
        let noncanonical = [2, 0, 0, 0, 128, 0];
        assert!(Contract::decode(&noncanonical).is_err());
        let huge = [2, 0, 0, 0, 255, 255, 255, 255, 15];
        assert!(Contract::decode(&huge).is_err());
    }

    #[test]
    fn identities_roles_namespaces_and_handle_references_are_checked() {
        let mut c = sample();
        c.interfaces.push(c.interfaces[0].clone());
        assert!(c.validate().is_err());
        let mut c = sample();
        c.interfaces[1].module = c.interfaces[0].module.clone();
        assert!(c.validate().is_err());
        let mut c = sample();
        c.interfaces.pop();
        assert!(c.validate().is_err());
        let mut c = sample();
        c.interfaces[0].methods[0].params = params(vec![Value::Int {
            bits: 7,
            signed: false,
        }]);
        assert!(Contract::decode(&c.encode()).is_err());
        let mut c = sample();
        let m = c.interfaces[0].methods[0].clone();
        c.interfaces[0].methods.push(m);
        assert!(c.validate().is_err());
    }

    #[test]
    fn boundary_depth_limit_is_the_same_for_parameters_and_results() {
        let mut v = Value::String;
        for _ in 0..MAX_DEPTH {
            v = Value::List(Box::new(v));
        }
        let mut c = sample();
        c.interfaces[0].methods[0].params = params(vec![v.clone()]);
        c.interfaces[0].methods[0].result = v.clone();
        assert_eq!(Contract::decode(&c.encode()).unwrap(), c);
        c.interfaces[0].methods[0].params = params(vec![Value::List(Box::new(v))]);
        assert!(c.validate().is_err());
        assert!(Contract::decode(&c.encode()).is_err());
    }

    #[test]
    fn nominal_versions_and_packages_do_not_collapse_to_the_final_name() {
        let mut c = sample();
        let mut other = c.interfaces[0].clone();
        other.selectors.clear();
        other.identity.version = "1.2.4".into();
        other.module = "hd:pkg:other-version".into();
        c.interfaces.push(other.clone());
        other.identity.package = "example.net/ui".into();
        other.module = "hd:pkg:other-package".into();
        c.interfaces.push(other);
        assert_eq!(Contract::decode(&c.encode()).unwrap(), c);
    }

    #[test]
    fn source_selectors_and_expanded_imports_cannot_alias() {
        let mut c = sample();
        c.interfaces[1].selectors = c.interfaces[0].selectors.clone();
        assert!(c.validate().is_err());
        let mut c = sample();
        c.interfaces[0].selectors = vec!["dep..Server".into()];
        assert!(c.validate().is_err());
        let mut c = sample();
        c.interfaces[1].methods[0].name = "$release".into();
        assert!(c.validate().is_err());
        let mut c = sample();
        let mut method = c.interfaces[0].methods[0].clone();
        method.name.push_str(".start");
        method.suspends = false;
        c.interfaces[0].methods.push(method);
        assert!(c.validate().is_err());
    }

    #[test]
    fn prebuilt_import_authorization_is_exact_and_includes_handle_release() {
        let c = sample();
        let imports = Imports::new(&c);
        let root = &c.interfaces[0];
        let method = &root.methods[0];
        assert!(imports.describes(&root.module, &format!("{}.start", method.name)));
        assert!(imports.describes(&root.module, &format!("{}.finish", method.name)));
        assert!(!imports.describes(&root.module, &method.name));
        assert!(!imports.describes(&root.module, "$release"));
        assert!(!imports.describes("hd:pkg:unknown", &format!("{}.start", method.name)));
        assert!(imports.describes(&c.interfaces[1].module, "$release"));
        assert!(!imports.describes(&c.interfaces[1].module, "$release.finish"));
        // A root's suspending method is its `.start` and `.finish` halves.
        assert_eq!(
            imports.call(&root.module, &format!("{}.start", method.name)),
            Some((0, 0, Part::Start))
        );
        assert_eq!(
            imports.call(&root.module, &format!("{}.finish", method.name)),
            Some((0, 0, Part::Finish))
        );
        assert_eq!(imports.call("hd:pkg:unknown", &method.name), None);
        let events = &c.interfaces[1].module;
        assert!(imports.describes(events, "close"));
        assert_eq!(
            imports.call(events, "close"),
            Some((1, 0, Part::Call)),
            "a handle's method"
        );
        assert_eq!(
            imports.call(events, "$release"),
            Some((1, 0, Part::Release))
        );
        let mut ready = c.clone();
        ready.interfaces[0].methods[0].suspends = false;
        let imports = Imports::new(&ready);
        assert_eq!(
            imports.call(&root.module, &method.name),
            Some((0, 0, Part::Call))
        );
    }

    #[test]
    fn wasm_contract_lookup_rejects_duplicate_sections_and_preserves_ordinary_modules() {
        let mut wasm = b"\0asm\x01\0\0\0".to_vec();
        assert_eq!(from_wasm(&wasm).unwrap(), None);
        let c = sample();
        let mut payload = Writer(Vec::new());
        payload.string(SECTION);
        payload.0.extend(c.encode());
        let mut section = Writer(vec![0]);
        section.len(payload.0.len());
        section.0.extend(payload.0);
        wasm.extend_from_slice(&section.0);
        assert_eq!(from_wasm(&wasm).unwrap(), Some(c));
        wasm.extend_from_slice(&section.0);
        assert!(from_wasm(&wasm).is_err());
    }
    #[test]
    fn wasm_build_profile_defaults_validates_and_rejects_duplicates() -> Result<(), &'static str> {
        use hd_base::OptLevel;
        let header = b"\0asm\x01\0\0\0";
        assert_eq!(module_metadata(header)?.opt_level, OptLevel::Dev);
        let encoded = |data: &[u8]| {
            let mut payload = Writer(Vec::new());
            payload.string(BUILD_SECTION);
            payload.0.extend_from_slice(data);
            let mut section = Writer(vec![0]);
            section.len(payload.0.len());
            section.0.extend(payload.0);
            let mut wasm = header.to_vec();
            wasm.extend_from_slice(&section.0);
            (wasm, section.0)
        };
        for (data, level) in [([1, 0], OptLevel::Dev), ([1, 1], OptLevel::Optimized)] {
            let (mut wasm, section) = encoded(&data);
            let metadata = module_metadata(&wasm)?;
            assert_eq!(metadata.opt_level, level);
            assert!(metadata.contract.is_none());
            wasm.extend_from_slice(&section);
            assert!(module_metadata(&wasm).is_err(), "duplicate build level");
        }
        for data in [&[][..], &[1], &[2, 1], &[1, 2], &[1, 1, 0]] {
            assert!(module_metadata(&encoded(data).0).is_err(), "{data:?}");
        }
        Ok(())
    }
}
