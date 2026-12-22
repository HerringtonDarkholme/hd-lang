//! Identical-code folding at link (`crates/hd_mono/DESIGN.md` §13.7), as
//! a linker's safe ICF (lld's `--icf=safe`): two functions whose bodies
//! would encode to the same bytes once their callees are numbered become
//! one, and every reference to the other names the representative. As
//! lld compares a section's bytes and relocations, this compares each
//! function's [`Object`]: its code, encoded once, and its relocations.

use super::object::{Kind, Object};
use super::wire::{Out, Wire};
use super::{Func, SymId};
use hd_base::{Hash128, HashMap, StableHasher};

/// Each function of `defined` that folds, with the function it folds
/// into: the member of its class link numbers first, so the
/// representative keeps its place and its name.
///
/// A function's fold key hashes its signature, raw bytes, its object's
/// bytes (locals, label lists and instructions) and relocations, with each
/// direct callee in `defined` hashed as
/// its own key, so twins fold once their callees have, bottom up, in one
/// post-order walk of the call graph. A call to itself hashes as a self
/// call, so recursive twins fold. A call into a cycle the walk is still
/// inside, or to an import, hashes as its symbol, so it only matches the
/// same callee: mutually recursive copies stay apart, the pessimistic
/// side. Table slots, descriptors and globals hash as their symbols too.
/// A body with a call anchor also hashes its name and inlined frames: a
/// panic's location reads the function's item and the anchor, and that
/// location is program output.
///
/// cost: one hash of every object's bytes, one step per relocation, and
/// one map entry per function. `objects` holds each function's object by
/// its symbol.
pub(super) fn folds(defined: &[(SymId, &Func)], objects: &[Option<Object>]) -> Vec<(SymId, SymId)> {
    let empty = Object::default();
    let object = |k: usize| {
        objects
            .get(defined[k].0.idx())
            .and_then(Option::as_ref)
            .unwrap_or(&empty)
    };
    let at: HashMap<SymId, usize> = defined
        .iter()
        .enumerate()
        .map(|(k, (s, _))| (*s, k))
        .collect();
    let mut keys: Vec<Option<Hash128>> = vec![None; defined.len()];
    let mut open = vec![false; defined.len()];
    // The walk's frames: a function and the body position to resume at.
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for root in 0..defined.len() {
        if keys[root].is_some() {
            continue;
        }
        open[root] = true;
        stack.push((root, 0));
        while let Some(&(k, from)) = stack.last() {
            let relocs = &object(k).relocs;
            let next = relocs[from..]
                .iter()
                .enumerate()
                .find_map(|(d, r)| match r.kind {
                    Kind::Call {
                        to, count: false, ..
                    } => at
                        .get(&to)
                        .filter(|&&c| keys[c].is_none() && !open[c])
                        .map(|&c| (from + d + 1, c)),
                    _ => None,
                });
            if let Some((resume, callee)) = next {
                if let Some(top) = stack.last_mut() {
                    top.1 = resume;
                }
                open[callee] = true;
                stack.push((callee, 0));
                continue;
            }
            stack.pop();
            open[k] = false;
            keys[k] = Some(key(k, defined, object(k), &at, &keys));
        }
    }
    let mut first: HashMap<Hash128, SymId> = HashMap::default();
    for ((s, _), key) in defined.iter().zip(&keys) {
        let Some(key) = key else { continue };
        first.entry(*key).or_insert(*s);
    }
    defined
        .iter()
        .zip(&keys)
        .filter_map(|((s, _), key)| {
            let rep = first[key.as_ref()?];
            (rep != *s).then_some((*s, rep))
        })
        .collect()
}

/// Function `k`'s fold key, its callees' keys known except for those in
/// a cycle the walk is still inside.
fn key(
    k: usize,
    defined: &[(SymId, &Func)],
    object: &Object,
    at: &HashMap<SymId, usize>,
    keys: &[Option<Hash128>],
) -> Hash128 {
    let f = defined[k].1;
    let mut o = Out::default();
    f.params.put(&mut o);
    f.results.put(&mut o);
    f.raw.put(&mut o);
    let mut anchored = false;
    for r in &object.relocs {
        r.at.put(&mut o);
        match r.kind {
            Kind::Call { to, count, site } => {
                anchored |= site.at.is_some();
                match at.get(&to) {
                    _ if count => {
                        3u8.put(&mut o);
                        to.put(&mut o);
                    }
                    Some(&c) if c == k => 0u8.put(&mut o),
                    Some(&c) if let Some(h) = keys[c] => {
                        1u8.put(&mut o);
                        h.put(&mut o);
                    }
                    _ => {
                        2u8.put(&mut o);
                        to.put(&mut o);
                    }
                }
                site.put(&mut o);
            }
            Kind::GlobalGet(g) => {
                4u8.put(&mut o);
                g.put(&mut o);
            }
            Kind::GlobalSet(g) => {
                5u8.put(&mut o);
                g.put(&mut o);
            }
            Kind::Glue { to, plus } => {
                6u8.put(&mut o);
                to.put(&mut o);
                plus.put(&mut o);
            }
            Kind::TableSlot { to, plus } => {
                7u8.put(&mut o);
                to.put(&mut o);
                plus.put(&mut o);
            }
            Kind::Descriptor { to, key, plus } => {
                8u8.put(&mut o);
                to.put(&mut o);
                key.put(&mut o);
                plus.put(&mut o);
            }
            Kind::Static(a) => {
                9u8.put(&mut o);
                a.put(&mut o);
            }
            Kind::Static64(words) => {
                10u8.put(&mut o);
                words.put(&mut o);
            }
            Kind::Indirect { sig, site } => {
                anchored |= site.at.is_some();
                11u8.put(&mut o);
                sig.put(&mut o);
                site.put(&mut o);
            }
            Kind::VTable(v) => {
                12u8.put(&mut o);
                v.put(&mut o);
            }
        }
    }
    if anchored {
        f.name.put(&mut o);
        for (path, inst, parent) in &f.inlined {
            path.put(&mut o);
            inst.put(&mut o);
            parent.put(&mut o);
        }
    }
    let mut h = StableHasher::new("fold");
    h.bytes(&object.bytes);
    h.bytes(o.bytes());
    h.finish()
}
