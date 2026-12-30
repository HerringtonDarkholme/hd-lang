//! What the checker tells of a module's bodies beside them, which its `check`
//! entry holds after the module's flow (`selfhost/src/check/kept.hd`).

use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, HashMap, HashSet, SliceSort};

use crate::own::{child_path_hash, read_path_hashes, skip_syms_and_tys};
use crate::tir::NONE;

/// What the checker tells of a module's bodies, by path hash, so that no
/// pass and no later build decodes them to answer (`pkg.check.passed`).
#[derive(Default)]
pub(crate) struct BodyFacts {
    /// The bindings that only their statement stores (by path hash), and the
    /// set's digest, which a fold's recorded reads compare across builds.
    pub(crate) constants: (HashSet<Hash128>, Hash128),
    /// The place of the parameter that every return of a body forwards.
    pub(crate) returned: HashMap<Hash128, u32>,
    /// The bodies that hand on a loan they hold.
    pub(crate) guards: HashSet<Hash128>,
    /// The one caller of each private function that has one, in a loop:
    /// `(caller_path_hash, encoded_item_path_bytes)`.
    pub(crate) callers: HashMap<Hash128, (Hash128, Box<[u8]>)>,
    /// The initializations that await.
    pub(crate) awaits: HashSet<Hash128>,
}

impl BodyFacts {
    /// Reads them from a module's flow ([`crate::CheckOut::FLOW`]), `bytes`;
    /// none for one that does not read.
    ///
    /// cost: linear in what they tell; hashes paths without a `PathTable`.
    pub(crate) fn read(bytes: &[u8]) -> BodyFacts {
        let mut out = Self::rows(bytes).unwrap_or_default();
        let mut paths: Vec<Hash128> = out.constants.0.iter().copied().collect();
        paths.sort_stable_by_key(|h| h.0);
        let mut h = hd_base::StableHasher::new("module-constants");
        h.len(paths.len());
        for p in paths {
            h.hash(p);
        }
        out.constants.1 = h.finish();
        out
    }

    fn rows(bytes: &[u8]) -> Option<BodyFacts> {
        let mut out = BodyFacts::default();
        if bytes.is_empty() {
            return Some(out);
        }
        let mut r = Reader::new(bytes);
        // The places of its statements and its crossing closures, and its flow.
        let places = r.count() + r.count();
        for _ in 0..places * 4 {
            r.u32();
        }
        r.blob();
        let const_hashes = read_path_hashes(&mut r)?;
        skip_syms_and_tys(&mut r)?;
        for _ in 0..r.count() {
            out.constants.0.insert(*const_hashes.get(r.u32() as usize)?);
        }
        let mut r = Reader::new(r.blob());
        if r.at_end() {
            return Some(out);
        }
        let (hashes, parents) = read_path_rows(&mut r)?;
        skip_syms_and_tys(&mut r)?;
        for _ in 0..r.count() {
            let (def, param) = (*hashes.get(r.u32() as usize)?, r.u32());
            out.returned.insert(def, param);
        }
        for _ in 0..r.count() {
            out.guards.insert(*hashes.get(r.u32() as usize)?);
        }
        for _ in 0..r.count() {
            let def = *hashes.get(r.u32() as usize)?;
            let caller_row = r.u32() as usize;
            let caller_hash = *hashes.get(caller_row)?;
            let caller_bytes = encode_path_row(&parents, caller_row)?;
            out.callers.insert(def, (caller_hash, caller_bytes));
        }
        for _ in 0..r.count() {
            out.awaits.insert(*hashes.get(r.u32() as usize)?);
        }
        (r.ok() && r.at_end()).then_some(out)
    }
}

type PathRows<'a> = (Vec<Hash128>, Vec<(u32, u8, &'a str)>);

fn read_path_rows<'a>(r: &mut Reader<'a>) -> Option<PathRows<'a>> {
    let count = r.count();
    let mut hashes = Vec::with_capacity(count);
    let mut rows = Vec::with_capacity(count);
    for _ in 0..count {
        let parent = r.u32();
        let kind = r.u8();
        if kind >= 8 {
            return None;
        }
        let seg = r.str();
        let parent_hash = if parent == NONE {
            Hash128(0)
        } else {
            *hashes.get(parent as usize)?
        };
        hashes.push(child_path_hash(parent_hash, kind, seg));
        rows.push((parent, kind, seg));
    }
    r.ok().then_some((hashes, rows))
}

fn encode_path_row(rows: &[(u32, u8, &str)], mut row: usize) -> Option<Box<[u8]>> {
    let mut chain = Vec::new();
    loop {
        let &(parent, kind, seg) = rows.get(row)?;
        chain.push((kind, seg));
        if parent == NONE {
            break;
        }
        row = parent as usize;
    }
    let mut w = Writer::default();
    for &(kind, seg) in chain.iter().rev() {
        w.u8(kind);
        w.str(seg);
    }
    Some(w.bytes.into_boxed_slice())
}
