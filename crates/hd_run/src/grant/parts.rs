//! Paths as the rules in hd see them (`selfhost/src/run/paths.hd`): a number
//! for each part, by std's own reading of a path of this system, so what is a
//! part, and when two are equal, is decided in one place, for a name that is no
//! UTF-8 too.

use std::path::{Component, Path, PathBuf};

use hd_base::HashMap;
use hd_base::path::canonicalize;
use hd_base::wire::{Reader, Writer};

/// The numbers of `.`, `..` and the root's separator, and what a drive's or a
/// share's number has more than a name's.
const HERE: u32 = 0;
const UP: u32 = 1;
const ROOT: u32 = 2;
const PREFIX: u32 = 0x8000_0000;

/// The names of one job's paths, each numbered as it is first seen.
///
/// cost: one hash of each part.
#[derive(Default)]
pub(super) struct Parts {
    numbers: HashMap<PathBuf, u32>,
    names: Vec<PathBuf>,
}

impl Parts {
    fn number(&mut self, part: &Path) -> u32 {
        if let Some(number) = self.numbers.get(part) {
            return *number;
        }
        self.names.push(part.to_owned());
        let number = ROOT + u32::try_from(self.names.len()).expect("a path below 4 GiB");
        self.numbers.insert(part.to_owned(), number);
        number
    }

    /// Writes `path`: how many parts it has, then their numbers.
    pub(super) fn put(&mut self, w: &mut Writer, path: &Path) {
        let start = w.bytes.len();
        w.u32(0);
        let mut count = 0u32;
        for part in path.components() {
            let number = match part {
                Component::Prefix(prefix) => PREFIX + self.number(Path::new(prefix.as_os_str())),
                Component::RootDir => ROOT,
                Component::CurDir => HERE,
                Component::ParentDir => UP,
                Component::Normal(name) => self.number(Path::new(name)),
            };
            w.u32(number);
            count += 1;
        }
        w.bytes[start..start + 4].copy_from_slice(&count.to_le_bytes());
    }

    /// The next path of an answer or a question.
    pub(super) fn read(&self, r: &mut Reader<'_>) -> PathBuf {
        let mut path = PathBuf::new();
        for _ in 0..r.count() {
            match r.u32() {
                HERE => path.push(Component::CurDir),
                UP => path.push(Component::ParentDir),
                ROOT => path.push(Component::RootDir),
                number => path.push(&self.names[(number % PREFIX - ROOT) as usize - 1]),
            }
        }
        path
    }

    /// The answer to what a job asks of the disk: `r` and a path for its real
    /// path, or `l` and a path for the target of the symbolic link there.
    ///
    /// cost: one call of the system.
    pub(super) fn disk(&mut self, question: &[u8]) -> Vec<u8> {
        let r = &mut Reader::new(question);
        let real = r.u8() == b'r';
        let path = self.read(r);
        let found = if real {
            canonicalize(path)
        } else {
            std::fs::read_link(path)
        };
        let mut answer = Writer::default();
        answer.u8(u8::from(found.is_ok()));
        if let Ok(found) = found {
            self.put(&mut answer, &found);
        }
        answer.bytes
    }
}
