//! The test programs of `hd test` that the program `hd` handed over to run
//! (`docs/compiler/engines-and-test-runner.md` §19). It plans the cases, builds
//! the programs, and keeps what names the frames of a panic.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use hd_base::wire::Reader;

use crate::asked::{self, flag, whole};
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
    pub(crate) wasm: Option<Vec<u8>>,
    /// The image that the program `hd` made of it.
    pub(crate) native: Option<hd_run::artifact::Native>,
    /// Whether it holds integration tests or a doc test, which run with the
    /// package directory as their working directory and a closed standard
    /// input (`cli.test.env.cwd`, `cli.test.env.stdin`).
    pub(crate) here: bool,
    /// The integration test file or doc test path; empty for unit tests.
    pub(crate) file: String,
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
            let form = r.u8();
            Ok(Built {
                wasm: (form == 1).then(|| r.blob().to_vec()),
                native: (form == 2).then(|| asked::build::image(r)).transpose()?,
                here: flag(r),
                file: r.str().to_owned(),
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
