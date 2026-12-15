//! The count statements of a body, by kind, for a checked build's test that
//! a pass after ownership only removes them (#3148): ownership decides
//! every `Retain`, `Release` and `Drop`, and a later pass may delete one
//! or move it, never add one.
//!
//! A statement's key is what it counts, not where it is: its tag, the type
//! it counts, where it runs (`count::At`) and, for a `Drop`, the field path
//! from its place's root. A pass renumbers instructions and locals but
//! keeps those, so a pass that adds a statement raises its key's number.
//! A pass that deletes one statement and adds another of the same key
//! moves a count, which this test does not see.
//! Cost: O(instructions + place steps), one hash insert per statement.

use crate::Tag;
use crate::ir::count::Info;
use crate::ir::{Body, Root};
use hd_types::Ty;

/// What one count statement counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Key {
    tag: u32,
    ty: Ty,
    at: u32,
    path: u64,
}

/// How many count statements of each [`Key`] a body holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Census(hd_base::HashMap<Key, u32>);

impl Census {
    /// `b`'s count statements.
    #[must_use]
    pub fn of(b: &Body) -> Self {
        let mut keys = hd_base::HashMap::default();
        for i in 0..b.len() {
            let Some(key) = key(b, i) else {
                continue;
            };
            *keys.entry(key).or_insert(0) += 1;
        }
        Self(keys)
    }

    /// Each kind of statement `later` holds more of than this census, as
    /// `tag type at: before -> after`, sorted: what a pass between the two
    /// added.
    #[must_use]
    pub fn added(&self, later: &Self) -> Vec<String> {
        let mut grown: Vec<_> = later
            .0
            .iter()
            .filter_map(|(k, &n)| {
                let was = self.0.get(k).copied().unwrap_or(0);
                (n > was).then_some((*k, was, n))
            })
            .collect();
        hd_base::SliceSort::sort_stable_by_key(&mut grown[..], |&(k, _, _)| {
            (k.tag, k.ty.0, k.at, k.path)
        });
        grown
            .into_iter()
            .map(|(k, was, n)| {
                let tag = Tag::from_u32(k.tag).map_or("?", Tag::name);
                format!("{tag} of {:?} at {}: {was} -> {n}", k.ty, k.at)
            })
            .collect()
    }
}

/// Instruction `i`'s key, when it is a count statement.
fn key(b: &Body, i: usize) -> Option<Key> {
    let tag = b.tags[i];
    match tag {
        Tag::Retain | Tag::Release => {
            let target = b.data[i][0] as usize;
            let at = Info::read(b, i).map_or(u32::MAX, |c| c.at as u32);
            Some(Key {
                tag: tag as u32,
                ty: b.ty.get(target).copied().unwrap_or(Ty::VOID),
                at,
                path: 0,
            })
        }
        Tag::Drop => {
            let view = b.view(b.data[i][0]);
            let ty = match view.root {
                Root::Local(l) => b.local_ty.get(l as usize).copied(),
                Root::Value(v) | Root::Ptr(v) => b.ty.get(v as usize).copied(),
                Root::Global(_, t) => Some(t),
                Root::Const(_) | Root::Other => None,
            }
            .unwrap_or(Ty::VOID);
            let steps = &b.extra[view.from as usize..view.to as usize];
            Some(Key {
                tag: tag as u32,
                ty,
                at: u32::MAX,
                path: std::hash::BuildHasher::hash_one(&hd_base::FixedState::default(), steps),
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BodyKind, Callee, Providers, ReadMode, TirBuilder, Topology, local_flags};
    use crate::own::{OwnScratch, splice};
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_types::TyList;

    /// A string parameter read twice into a call that takes it: ownership
    /// places a `Retain` for the first read.
    fn owned() -> Body {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let syn = NodeIdx::from_raw(1);
        let block = b.open_block();
        let local = b.local(Ty::STRING, Symbol::from_raw(0), local_flags::PARAM, syn);
        for _ in 0..2 {
            let read = b.get(local, ReadMode::Copy, Ty::STRING, syn);
            let takes = Callee::Item {
                def: DefId::from_raw(9),
                targs: TyList::EMPTY,
            };
            b.call(&takes, &[read], Providers::None, Ty::VOID, syn);
        }
        let root = b.close_block(block, None, Ty::VOID, syn);
        let mut body = b.finish(root, &[]).expect("TIR");
        crate::own::test_cx::run(
            &mut body,
            &crate::own::tests::Cx,
            &mut OwnScratch::default(),
        )
        .expect("passes");
        body
    }

    #[test]
    fn a_second_copy_of_a_count_is_an_addition_and_a_deletion_is_not() {
        let body = owned();
        let decided = Census::of(&body);
        assert!(decided.added(&decided).is_empty());
        let i = (0..body.len())
            .find(|&i| matches!(body.tags[i], Tag::Retain | Tag::Release | Tag::Drop))
            .expect("a count statement");
        let topo = Topology::new(&body);
        let mut more = body.clone();
        let again = splice::BatchInsert {
            block: topo.blk[i],
            pos: topo.pos[i] + 1,
            tag: body.tags[i],
            data: body.data[i],
            ty: body.ty[i],
            syn: body.syn[i],
        };
        splice::insert_batch(&mut more, &topo, &[again]).expect("splice");
        let added = decided.added(&Census::of(&more));
        assert_eq!(added.len(), 1, "{added:?}");
        assert!(added[0].starts_with(body.tags[i].name()), "{added:?}");
        assert!(
            Census::of(&more).added(&decided).is_empty(),
            "a deletion adds nothing"
        );
    }
}
