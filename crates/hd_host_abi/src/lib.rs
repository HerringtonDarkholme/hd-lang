#![forbid(unsafe_code)]
//! `hd_host_abi`: the one host ABI description (`crates/hd_run_wasmtime/DESIGN.md` §16.4,
//! §17.1, §17.2): capability traits, methods, codecs and wait flags; the
//! import names they produce; and operation handles.
//!
//! The table is `selfhost/src/host_abi/table.hd`, and mirrors std's
//! capability traits in `lib/std`; [`table`] is the copy the Rust crates
//! read. `hd_wasm` generates the hd-side provider stubs of the default
//! profile from it. `tests/abi_model.rs` runs the hd program that writes
//! every file of the ABI model: every method with the std types it crosses
//! and the std declarations they reach, checked in as `host/gen/abi.json`,
//! and from the model both hosts' codecs and method descriptors: the JS
//! host's `host/gen/abi.ts`, the Rust codecs' `src/wire/types.rs` (feature
//! `wire`) and the wasmtime host's `hd_run_wasmtime/src/abi.rs`.
//!
//! The generators of a package's JavaScript glue, Rust companion and C
//! header are hd too (`selfhost/src/host_abi`), and `hd_stages::host_abi`
//! asks them.

pub mod c;
pub mod messages;
pub mod schema;
#[rustfmt::skip]
mod table;
#[cfg(feature = "wire")]
pub mod wire;

pub use table::{
    HANDLES, PRIMITIVES, PROVIDER_BRIDGES, RUNNERS, RUNTIME_ABI_REVISION, RUNTIME_IMPORTS,
    RUNTIME_MODULES, TABLE,
};

/// Scalar Wasm types at the boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scalar {
    I32,
    I64,
    F64,
}

/// How a value crosses the boundary (§17.2, §17.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    Void,
    Scalar(Scalar),
    /// A structured value in the exchange buffer, named by its std type.
    Buffer(&'static str),
}

/// Whether a method may wait: start-and-poll, or one call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    Never,
    May,
}

/// Which argument a grant checks (§17.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceArg {
    Path,
    Host,
    Addr,
    EnvName,
    Program,
    SysName,
}

#[derive(Debug)]
pub struct HostMethod {
    pub name: &'static str,
    pub params: &'static [Codec],
    pub result: Codec,
    pub wait: Wait,
    pub resource: Option<ResourceArg>,
}

#[derive(Debug)]
pub struct HostTrait {
    pub key: &'static str,
    pub std_path: &'static str,
    pub methods: &'static [HostMethod],
}

/// A public HD capability whose default provider is ordinary library code
/// over a separate host wire trait. The adapter is generic over the wire
/// trait value so both root providers and returned handles use one factory.
pub struct ProviderBridge {
    pub public_path: &'static str,
    pub wire_path: &'static str,
    pub adapter: &'static str,
}

#[must_use]
pub fn provider_bridge(public_path: &str) -> Option<&'static ProviderBridge> {
    PROVIDER_BRIDGES
        .iter()
        .find(|bridge| bridge.public_path == public_path)
}

/// Grants and default requirement rows name the public library capability.
#[must_use]
pub fn public_provider_path(host: &HostTrait) -> &'static str {
    PROVIDER_BRIDGES
        .iter()
        .find(|bridge| bridge.wire_path == host.std_path)
        .map_or(host.std_path, |bridge| bridge.public_path)
}

/// The host trait, capability or runner, whose std path is `std_path`.
#[must_use]
pub fn host_trait(std_path: &str) -> Option<&'static HostTrait> {
    TABLE.iter().chain(RUNNERS).find(|t| t.std_path == std_path)
}

/// The host handle trait whose std path is `std_path` (`HANDLES`).
#[must_use]
pub fn handle_trait(std_path: &str) -> Option<&'static HostTrait> {
    HANDLES.iter().find(|t| t.std_path == std_path)
}

/// A Wasm import: module and name fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    pub module: String,
    pub name: String,
}

/// The imports one method produces (§17.2): one function, or a
/// `.start`/`.finish` pair when it may wait.
#[must_use]
pub fn imports_of(t: &HostTrait, method: &HostMethod) -> Vec<Import> {
    let module = format!("hd:{}", t.key);
    match method.wait {
        Wait::Never => vec![Import {
            module,
            name: method.name.to_owned(),
        }],
        Wait::May => vec![
            Import {
                module: module.clone(),
                name: format!("{}.start", method.name),
            },
            Import {
                module,
                name: format!("{}.finish", method.name),
            },
        ],
    }
}

/// `hd FILE.wasm`'s check (§16.4): is this import in the ABI table?
#[must_use]
pub fn is_known_import(module: &str, name: &str) -> bool {
    (module == "hd:rt" && RUNTIME_IMPORTS.contains(&name))
        || (module == "hd:prim" && PRIMITIVES.contains(&name))
        || (RUNTIME_MODULES.contains(&module) && module != "hd:rt")
        || TABLE.iter().chain(HANDLES).any(|t| {
            t.methods.iter().any(|m| {
                imports_of(t, m)
                    .iter()
                    .any(|i| i.module == module && i.name == name)
            })
        })
}

/// An operation handle (§17.2): 20 bits of slot, 11 of generation; never negative.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Handle(pub u32);

impl Handle {
    pub const SLOT_BITS: u32 = 20;
    pub const GEN_BITS: u32 = 11;
    #[must_use]
    pub fn new(slot: u32, generation: u32) -> Handle {
        assert!(slot < (1 << Self::SLOT_BITS), "slot over 20 bits");
        Handle(((generation & ((1 << Self::GEN_BITS) - 1)) << Self::SLOT_BITS) | slot)
    }
    #[must_use]
    pub fn slot(self) -> u32 {
        self.0 & ((1 << Self::SLOT_BITS) - 1)
    }
    #[must_use]
    pub fn generation(self) -> u32 {
        self.0 >> Self::SLOT_BITS
    }
}

#[cfg(test)]
mod tests {
    use super::{Codec, Handle, Scalar, TABLE, imports_of, is_known_import};

    #[test]
    fn waiting_methods_import_a_start_finish_pair() {
        let fs = TABLE.iter().find(|t| t.key == "FsRead").expect("FsRead");
        let i = imports_of(fs, &fs.methods[1]);
        assert_eq!(i.len(), 2);
        assert_eq!(
            (i[0].module.as_str(), i[0].name.as_str()),
            ("hd:FsRead", "read_text.start")
        );
        assert!(is_known_import("hd:Clock", "now"));
        assert!(is_known_import("hd:rt", "block"));
        assert!(is_known_import("hd:rt", "path_is_windows"));
        assert!(!is_known_import("hd:rt", "path_is_windows.start"));
        assert!(!is_known_import("hd:Clock", "now.start"));
        assert!(!is_known_import("env", "x"));
    }

    #[test]
    fn server_bridge_returns_providers_with_their_root_wire_shapes() -> Result<(), String> {
        let bridge = super::provider_bridge("std.http.HttpServer")
            .ok_or("server provider bridge is registered")?;
        assert_eq!(bridge.wire_path, "std.http.WireServer");
        assert_eq!(bridge.adapter, "std.http.server_provider");
        let server = TABLE
            .iter()
            .find(|t| t.key == "HttpServer")
            .ok_or("server root is registered")?;
        assert_eq!(super::public_provider_path(server), bridge.public_path);
        assert_eq!(server.methods.len(), 10);
        for (name, public, root) in [
            ("client", "std.http.Http", "Http"),
            ("clock", "std.time.Clock", "Clock"),
            ("console", "std.console.Console", "Console"),
        ] {
            assert!(
                server
                    .methods
                    .iter()
                    .any(|m| m.name == name && m.result == Codec::Buffer(root))
            );
            let handle = super::handle_trait(public)
                .ok_or_else(|| format!("returned {public} has a handle ABI"))?;
            assert_eq!(handle.key, "HttpServer");
            let provider = TABLE
                .iter()
                .find(|t| t.key == root)
                .ok_or_else(|| format!("root {root} is registered"))?;
            assert_eq!(handle.methods.len(), provider.methods.len());
            for (returned, ordinary) in handle.methods.iter().zip(provider.methods) {
                assert_eq!(returned.name, format!("{root}.{}", ordinary.name));
                assert_eq!(returned.params.first(), Some(&Codec::Scalar(Scalar::I32)));
                assert_eq!(&returned.params[1..], ordinary.params);
                assert_eq!(returned.result, ordinary.result);
                assert_eq!(returned.wait, ordinary.wait);
                assert_eq!(returned.resource, ordinary.resource);
                assert!(
                    imports_of(handle, returned)
                        .iter()
                        .all(|i| i.module == "hd:HttpServer")
                );
            }
        }
        Ok(())
    }

    #[test]
    fn handles_pack_slot_and_generation() {
        let h = Handle::new(0xF_FFFF, 0x7FF);
        assert_eq!(h.slot(), 0xF_FFFF);
        assert_eq!(h.generation(), 0x7FF);
        assert!(i32::try_from(h.0).is_ok(), "never negative");
    }
}
