//! A program as hd's own link writes one (`selfhost/src/link/write.hd`), small enough to
//! write by hand.

use wasm_encoder::{CustomSection, ExportKind, ExportSection, Module};

/// The parts of a program, by their numbers in `selfhost/src/low/program.hd`.
pub type Parts = [Vec<u8>; 19];

pub fn words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// The parts of a program of one function that gives 7 and that is exported as `run`.
pub fn seven() -> Parts {
    let mut parts = Parts::default();
    // The result's type and the name.
    parts[10] = b"\x7Frun".to_vec();
    // That is the signature of the function 0, which the outside knows.
    parts[0] = words(&[0, 0, 0, 1]);
    parts[9] = words(&[1, 3, 0, 0]);
    parts[14] = words(&[0, 0, 1, 1]);
    parts[15] = words(&[0]);
    // It costs nothing, calls none, and names nothing.
    parts[18] = vec![0, 0, 0, 1, 0, 0, 1, 1, 9, 7, 76, 32, 1];
    parts[16] = words(&[0, 13, 0, 0]);
    parts
}

/// The program that `magic` says the kind of.
fn program(magic: &[u8; 4], parts: &Parts) -> Vec<u8> {
    let mut out = magic.to_vec();
    out.extend(u32::MAX.to_le_bytes());
    out.extend(1u32.to_le_bytes());
    for part in parts {
        let size = u32::try_from(part.len()).expect("a small part");
        out.extend(size.to_le_bytes());
    }
    for part in parts {
        out.extend(part);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

/// The file of a program.
pub fn module(magic: &[u8; 4], parts: &Parts) -> Vec<u8> {
    let mut exports = ExportSection::new();
    exports.export("run", ExportKind::Func, 0);
    let mut module = Module::new();
    module.section(&exports);
    module.section(&CustomSection {
        name: "hd.program".into(),
        data: program(magic, parts).into(),
    });
    module.finish()
}
