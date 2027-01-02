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
        self.call(module, name).is_some()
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

    /// Reads what [`Contract::encode`] writes, and refuses unknown versions and
    /// tags, truncation, trailing bytes and too deep a type. What the contract
    /// says is for the compiler to check, which makes it and looks at that of a
    /// prebuilt module before it runs (`selfhost/src/host_abi/schema.hd`).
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
        if contract.encode() != bytes {
            return Err("noncanonical package host contract");
        }
        Ok(contract)
    }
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
                    // ruled out: hd's check of a contract (`selfhost/src/host_abi/schema.hd`)
                    // admits only these two rows.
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

/// The package contract, its C tables and its pipeline, read in one
/// section walk.
pub struct ModuleMetadata {
    pub contract: Option<Contract>,
    /// The C table of each C-bound root interface (`crate::c`).
    pub c_tables: Vec<crate::c::Table>,
    /// Whether the optimized pipeline made it.
    pub optimized: bool,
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
    let mut optimized = None;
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
            if optimized.is_some() {
                return Err("duplicate build profile section");
            }
            optimized = Some(match &bytes[section.at..] {
                [1, 0] => false,
                [1, 1] => true,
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
        optimized: optimized.unwrap_or_default(),
    })
}

/// Read the package contract, preserving the existing metadata validation.
pub fn from_wasm(wasm: &[u8]) -> Result<Option<Contract>, &'static str> {
    module_metadata(wasm).map(|metadata| metadata.contract)
}

#[cfg(test)]
#[path = "../tests/support/sample.rs"]
mod sample;

#[cfg(test)]
mod tests {
    use super::sample::sample;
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
    /// trips as a whole parameter.
    #[test]
    fn a_lent_reference_round_trips() {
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
        let header = b"\0asm\x01\0\0\0";
        assert!(!module_metadata(header)?.optimized);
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
        for (data, optimized) in [([1, 0], false), ([1, 1], true)] {
            let (mut wasm, section) = encoded(&data);
            let metadata = module_metadata(&wasm)?;
            assert_eq!(metadata.optimized, optimized);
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
