//! The images that the program `hd` hands over to run (`hd run`). One stays here, by its number, until the
//! command ends.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use hd_base::wire::{Reader, Writer};
use hd_run::artifact::Native;

use super::{number, whole};
use crate::engine::{self, EngineKind};

/// The modules that the program `hd` handed over, by the numbers that it gave them.
pub(crate) struct Kept {
    modules: Vec<Option<Native>>,
}

pub(crate) fn kept() -> MutexGuard<'static, Kept> {
    static KEPT: Mutex<Kept> = Mutex::new(Kept {
        modules: Vec::new(),
    });
    crate::lock(&KEPT)
}

impl Kept {
    /// Keeps `module` under the number `at`, which the program `hd` gave it.
    fn put(&mut self, at: usize, module: Native) -> Result<(), String> {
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
    pub(crate) fn take(&mut self, at: usize) -> Result<Native, String> {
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

/// A module that the program `hd` has for the engine: the image that it made of it
/// (`selfhost/src/unified/images.hd`).
///
/// cost: its bytes once.
pub(super) fn module(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let at = number(r);
    let native = image(r)?;
    whole(r)?;
    kept().put(at, native)?;
    Ok(Vec::new())
}

/// The image that the program `hd` made of a module, as the bytes of a `.native` file.
/// Before it is what a trace says of that, as of the engine's own compiles: the threads that
/// it had, and how many functions it compiled, reused and translated.
pub(crate) fn image(r: &mut Reader<'_>) -> Result<Native, String> {
    let jobs = r.u32();
    let [compiled, reused, translated] = [r.u32(), r.u32(), r.u32()];
    let tell = |what: String| drop(hd_base::trace::span("phase", || what));
    if compiled == 0 && translated == 0 {
        tell("native load image".to_owned());
    } else {
        tell(format!("native compile jobs={jobs}"));
    }
    tell(format!(
        "native: compiled {compiled}, reused {reused}, translated {translated}"
    ));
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
            kept().put(at, image)?;
        }
        Err(why) => out.str(&why),
    }
    Ok(out.bytes)
}

/// What an image says of its module, which a durable run keeps.
///
/// cost: one copy of it.
pub(super) fn bytes(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let module = number(r);
    whole(r)?;
    let kept = kept();
    let module = kept.modules.get(module).and_then(Option::as_ref);
    let module = module.ok_or("there is no such module")?;
    module.full_metadata()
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
