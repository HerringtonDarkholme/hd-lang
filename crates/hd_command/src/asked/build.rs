//! The modules and images that the program `hd` hands over to run or to write
//! (`hd build`, `hd run`, `hd install`). One stays here, by its number, until the
//! command ends.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};
use hd_run::artifact::Image;
use hd_run::artifact::{Native, Source};

use super::{flag, number, text, whole};
use crate::engine::{self, EngineKind};

/// A module, or a native image with its metadata.
pub(crate) struct Module {
    /// The module's Wasm bytes, or empty when [`Self::native`] holds an open
    /// native image.
    pub(crate) wasm: Vec<u8>,
    /// Whether hd linked it, in this command.
    pub(crate) linked: bool,
    pub(crate) native: Option<Native>,
    /// The key that its native image gets.
    key: Hash128,
    /// What names the program over its edits: where its sources or its file
    /// are. None for one that a durable run or another process handed over.
    pub(crate) program: Option<Hash128>,
}

impl Module {
    pub(crate) fn wasm(wasm: Vec<u8>) -> Module {
        Module {
            wasm,
            linked: false,
            native: None,
            key: Hash128(0),
            program: None,
        }
    }

    pub(crate) fn native(native: Native) -> Module {
        Module {
            wasm: Vec::new(),
            linked: false,
            key: native.key,
            native: Some(native),
            program: None,
        }
    }

    /// What an engine runs of it.
    pub(crate) fn image(&self) -> Image<'_> {
        match &self.native {
            Some(native) => Image::Native(native),
            None if self.linked => Image::Linked(&self.wasm),
            None => Image::Wasm(&self.wasm),
        }
    }

    /// Complete Wasm bytes or full native metadata projection (including cold
    /// panic-position sections).
    pub(crate) fn full_metadata(&self) -> Result<Cow<'_, [u8]>, String> {
        match &self.native {
            Some(native) => native.full_metadata().map(Cow::Owned),
            None => Ok(Cow::Borrowed(&self.wasm)),
        }
    }
}

/// The modules that the program `hd` handed over, by the numbers that it gave them.
pub(crate) struct Kept {
    modules: Vec<Option<Module>>,
}

pub(crate) fn kept() -> MutexGuard<'static, Kept> {
    static KEPT: Mutex<Kept> = Mutex::new(Kept {
        modules: Vec::new(),
    });
    crate::lock(&KEPT)
}

impl Kept {
    /// Keeps `module` under the number `at`, which the program `hd` gave it.
    fn put(&mut self, at: usize, module: Module) -> Result<(), String> {
        // The program counts its modules from 0, and has none to spare.
        if at > self.modules.len() + 65_536 {
            return Err(format!("there is no module {at}"));
        }
        if at >= self.modules.len() {
            self.modules.resize_with(at + 1, || None);
        }
        self.modules[at] = Some(module);
        Ok(())
    }

    /// Takes the module `at`, whose number then names nothing.
    pub(crate) fn take(&mut self, at: usize) -> Result<Module, String> {
        let module = self.modules.get_mut(at).and_then(Option::take);
        module.ok_or_else(|| format!("there is no module {at}"))
    }
}

/// Whether `hd build` writes `NAME.wat` beside each module (`HD_WAT`): its
/// text, every function by hd's own name, runtime helpers included
/// (`call $rt:retain`), one instruction per line, so `scripts/ir-audit.py DIR`
/// reads the bench programs as it reads the stage baselines (#1973).
pub(crate) fn writes_text() -> bool {
    std::env::var_os("HD_WAT").is_some()
}

/// The engine that `put_engine` of `selfhost/src/command/compile.hd` writes.
pub(crate) fn engine(r: &mut Reader<'_>) -> Result<EngineKind, String> {
    match r.u8() {
        0 => Ok(EngineKind::Node),
        1 => Ok(EngineKind::Native),
        _ => Err("a malformed engine".to_owned()),
    }
}

/// A module that the program `hd` has for an engine: the image that it made of it
/// (`selfhost/src/unified/images.hd`), or its Wasm.
///
/// cost: its bytes once.
pub(super) fn module(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let at = number(r);
    if flag(r) {
        let native = image(r)?;
        whole(r)?;
        kept().put(at, Module::native(native))?;
        return Ok(Vec::new());
    }
    let linked = flag(r);
    let key = r.hash();
    let program = flag(r).then(|| r.hash());
    let wasm = r.blob().to_vec();
    whole(r)?;
    let module = Module {
        wasm,
        linked,
        native: None,
        key,
        program,
    };
    kept().put(at, module)?;
    Ok(Vec::new())
}

/// The image that the program `hd` made of a module, as the bytes of a `.native` file.
/// Before it is what a trace says of that, as of the engine's own compiles: whether a
/// build writes the image, the threads that it had, and how many functions it compiled,
/// reused and translated.
pub(crate) fn image(r: &mut Reader<'_>) -> Result<Native, String> {
    let (writes, jobs) = (flag(r), r.u32());
    let [compiled, reused, translated] = [r.u32(), r.u32(), r.u32()];
    let tell = |what: String| drop(hd_base::trace::span("phase", || what));
    if writes {
        tell(format!("native precompile jobs={jobs}"));
        tell(format!(
            "native precompile: compiled {compiled}, reused {reused}"
        ));
    } else if compiled == 0 && translated == 0 {
        tell("native load image".to_owned());
    } else {
        tell(format!("native compile jobs={jobs}"));
    }
    if !writes {
        tell(format!(
            "native: compiled {compiled}, reused {reused}, translated {translated}"
        ));
    }
    Native::from_bytes(r.blob().to_vec())
}

/// Opens the native image at a path, or the one in an executable there, under a
/// number: what it was made from, what it says of itself, and for an executable
/// the keys of its configuration and of its stub. Or why there is none.
pub(super) fn open_image(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (at, path, executable) = (number(r), PathBuf::from(r.str()), r.u8());
    whole(r)?;
    let found = match executable {
        0 => Native::open(&path).map(|image| (image, None)),
        1 => Native::open(&path)
            .or_else(|_| engine::in_process::open_standalone(&path))
            .map(|image| (image, None)),
        _ => engine::in_process::open_standalone_keys(&path)
            .map(|(image, config, stub)| (image, Some((config, stub)))),
    };
    let mut out = Writer::default();
    out.u8(found.is_ok().into());
    match found {
        Ok((image, baked)) => {
            out.hash(image.key);
            out.blob(&image.metadata);
            out.u8(baked.is_some().into());
            if let Some((config, stub)) = baked {
                out.hash(config);
                out.hash(stub);
            }
            kept().put(at, Module::native(image))?;
        }
        Err(why) => out.str(&why),
    }
    Ok(out.bytes)
}

/// The keys of the code that this engine makes, and of an executable's stub.
pub(super) fn image_keys(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (epochs, executable) = (flag(r), flag(r));
    whole(r)?;
    let mut out = Writer::default();
    out.hash(engine::in_process::native_key(epochs)?);
    if executable {
        out.hash(engine::in_process::standalone_key()?);
    }
    Ok(out.bytes)
}

/// The bytes of a module, which a durable run keeps.
///
/// cost: one copy of it.
pub(super) fn bytes(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let module = number(r);
    whole(r)?;
    let kept = kept();
    let module = kept.modules.get(module).and_then(Option::as_ref);
    let module = module.ok_or("there is no such module")?;
    module.full_metadata().map(std::borrow::Cow::into_owned)
}

/// The `.native` file of `module`: the image that the program `hd` made, or else one
/// that the engine makes.
pub(crate) fn image_bytes(
    module: Module,
    artifact: &Path,
    epochs: bool,
) -> Result<Vec<u8>, String> {
    if let Some(native) = module.native {
        return match native.into_source() {
            Source::Memory(bytes) => Ok(bytes),
            Source::File(_) => Err("internal: the module is an image of a file".to_owned()),
        };
    }
    engine::in_process::precompile_reusing(&module.wasm, artifact, epochs, module.linked)
        .and_then(|bytes| hd_run::artifact::encode(bytes, &module.wasm, module.key))
}

/// Compiles a module to a native image at a path, with the machine code of
/// the image that is there where it still fits; the module's number then
/// names the image.
pub(super) fn native(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (at, epochs) = (number(r), flag(r));
    let path = PathBuf::from(r.str());
    whole(r)?;
    let module = kept().take(at)?;
    // The pack of this output's last build, wherever it was run from.
    let real = path.parent().zip(path.file_name());
    let real = real.and_then(|(dir, name)| Some(hd_run::canonicalize(dir).ok()?.join(name)));
    let artifact = real.as_deref().unwrap_or(&path);
    let bytes = image_bytes(module, artifact, epochs)?;
    crate::publish(&path, &bytes)?;
    let native = Native::open(&path)?;
    if let Some(slot) = kept().modules.get_mut(at) {
        *slot = Some(Module::native(native));
    }
    Ok(Vec::new())
}

/// Compiles a module to a standalone native executable at `path`, embedding
/// the prebuilt `hd-runtime` stub, baked grants, C-provider libraries,
/// precomputed `cli.cap.total.refuse` message, and lazy panic line-table stage
/// (`frames`). The module's number then names the embedded image.
pub(super) fn executable(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (at, epochs) = (number(r), flag(r));
    let path = PathBuf::from(r.str());
    let program = r.str().to_owned();
    let config_key = r.hash();
    let grants = super::run::grants(r);
    let denied_message = text(r).map(str::to_owned);
    let c = super::run::libraries(r);
    whole(r)?;
    let module = kept().take(at)?;
    let real = path.parent().zip(path.file_name());
    let real = real.and_then(|(dir, name)| Some(hd_run::canonicalize(dir).ok()?.join(name)));
    let artifact = real.as_deref().unwrap_or(&path);
    let native_bytes = image_bytes(module, artifact, epochs)?;
    let exe_bytes = engine::in_process::package_standalone(
        &native_bytes,
        program,
        grants,
        config_key,
        denied_message,
        &c,
    )?;
    hd_program::publish_executable(&path, &exe_bytes)?;
    let native = engine::in_process::open_standalone(&path)?;
    if let Some(slot) = kept().modules.get_mut(at) {
        *slot = Some(Module::native(native));
    }
    Ok(Vec::new())
}

/// The real path of each path, as far as it exists
/// (`cli.cap.scope.path.resolved`).
///
/// cost: one resolution for each path.
pub(super) fn paths(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let paths: Vec<_> = (0..r.count()).map(|_| Path::new(r.str())).collect();
    whole(r)?;
    let mut out = Writer::default();
    out.len_of(&paths);
    for path in paths {
        out.str(&hd_run::resolve_path(path).to_string_lossy());
    }
    Ok(out.bytes)
}
