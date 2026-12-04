//! Identical-code folding at link (`crates/hd_mono/DESIGN.md` §13.7), as
//! a linker's safe ICF (lld's `--icf=safe`): two functions whose bodies
//! would encode to the same bytes once their callees are numbered become
//! one, and every reference to the other names the representative.

use super::wire::{Out, Wire};
use super::{Func, Ins, SymId};
use hd_base::{Hash128, HashMap, StableHasher};

/// Each function of `defined` that folds, with the function it folds
/// into: the member of its class link numbers first, so the
/// representative keeps its place and its name.
///
/// A function's fold key hashes its signature, locals, label lists, raw
/// bytes and instructions, with each direct callee in `defined` hashed as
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
/// cost: one walk of every body, a key's bytes in one buffer each, and
/// one map entry per function.
pub(super) fn folds(defined: &[(SymId, &Func)]) -> Vec<(SymId, SymId)> {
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
            let body = &defined[k].1.body;
            let next = body[from..]
                .iter()
                .enumerate()
                .find_map(|(d, ins)| match *ins {
                    Ins::Call(t, _) => at
                        .get(&t)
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
            keys[k] = Some(key(k, defined, &at, &keys));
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
    at: &HashMap<SymId, usize>,
    keys: &[Option<Hash128>],
) -> Hash128 {
    let f = defined[k].1;
    let mut o = Out::default();
    f.params.put(&mut o);
    f.results.put(&mut o);
    f.locals.put(&mut o);
    f.labels.put(&mut o);
    f.raw.put(&mut o);
    let mut anchored = false;
    for ins in &f.body {
        anchored |= ins.call_anchor().is_some();
        let Ins::Call(t, anchor) = *ins else {
            ins.put(&mut o);
            continue;
        };
        match at.get(&t) {
            Some(&c) if c == k => 0u8.put(&mut o),
            Some(&c) if let Some(h) = keys[c] => {
                1u8.put(&mut o);
                h.put(&mut o);
            }
            _ => {
                2u8.put(&mut o);
                t.put(&mut o);
            }
        }
        anchor.put(&mut o);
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
    h.bytes(o.bytes());
    h.finish()
}
