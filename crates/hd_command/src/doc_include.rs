//! The files that documentation includes, which a kept result was made of. The
//! program `hd` reads them (`selfhost/src/disk/includes.hd`) and says what each
//! held (`Read` of `selfhost/src/command/doc_tests.hd`).

use std::path::Path;

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};

/// The files that a kept result read beside its program's own: for each path of
/// an include line, the file's real path and the hash of its text.
#[derive(Default)]
pub(crate) struct Trace(Vec<(String, String, Hash128)>);

impl Trace {
    /// Whether each file is where it was, with the text that it had.
    ///
    /// cost: one read of each file.
    pub(crate) fn holds(&self, program: &crate::disk::Program) -> bool {
        let root = program.sources.directory();
        self.0.iter().all(|(path, file, hash)| {
            hd_run::canonicalize(&root.join(path)).is_ok_and(|now| now == Path::new(file))
                && crate::disk::read_regular(Path::new(file))
                    .is_some_and(|text| hd_project::content_stamp(&text) == *hash)
        })
    }

    pub(crate) fn write(&self, w: &mut Writer) {
        w.len_of(&self.0);
        for (path, file, hash) in &self.0 {
            w.str(path);
            w.str(file);
            w.hash(*hash);
        }
    }

    pub(crate) fn read(r: &mut Reader<'_>) -> Trace {
        let row = |r: &mut Reader<'_>| (r.str().to_owned(), r.str().to_owned(), r.hash());
        Trace((0..r.count()).map(|_| row(r)).collect())
    }
}
