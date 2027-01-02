//! The test programs of `hd test` that the program `hd` handed over to run
//! (`docs/compiler/engines-and-test-runner.md` §19). It plans the cases, builds
//! the programs, and keeps what names the frames of a panic.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use hd_base::wire::Reader;

use crate::asked::build::{Module, image};
use crate::asked::{flag, whole};
use crate::lock;

/// The package whose cases run.
static PACKAGE: Mutex<Option<Arc<Package>>> = Mutex::new(None);

/// A package with its test programs.
pub(crate) struct Package {
    root: PathBuf,
    pub(crate) built: Vec<Built>,
}

/// One built test module (`docs/compiler/engines-and-test-runner.md` §19.1):
/// the unit-test program (or a chunk of it), an integration test file, or a
/// doc test.
pub(crate) struct Built {
    /// None if none of the cases is its.
    pub(crate) module: Option<Module>,
    /// Whether it holds integration tests or a doc test, which run with the
    /// package directory as their working directory and a closed standard
    /// input (`cli.test.env.cwd`, `cli.test.env.stdin`).
    pub(crate) here: bool,
    /// Its frame classes (`Positions::classes`), which a property failure's
    /// origin reads (`std-testing.prop.origin`).
    pub(crate) classes: Arc<str>,
}

impl Package {
    pub(crate) fn root(&self) -> &std::path::Path {
        &self.root
    }
}

/// `test package`: the package whose cases run.
pub(crate) fn handed(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let root = PathBuf::from(r.str());
    let built = (0..r.count())
        .map(|_| {
            let module = match r.u8() {
                0 => None,
                1 => Some(Module::Wasm(r.blob().to_vec())),
                _ => Some(Module::Native(image(r)?)),
            };
            Ok(Built {
                module,
                here: flag(r),
                classes: r.str().into(),
            })
        })
        .collect::<Result<_, String>>()?;
    whole(r)?;
    *lock(&PACKAGE) = Some(Arc::new(Package { root, built }));
    Ok(Vec::new())
}

/// The package whose cases run.
pub(crate) fn package() -> Result<Arc<Package>, String> {
    lock(&PACKAGE)
        .clone()
        .ok_or_else(|| "internal: no package is built".to_owned())
}
