//! Shared local-aggregate storage census, analogous to LLVM SCCP's
//! per-element struct lattice (`SCCPSolver::visitInsertValueInst`).
//! One whole initializer establishes the aggregate's fields. A sibling
//! store does not invalidate another field. Unknown overlap or escaping
//! whole storage invalidates every field. No execution is simulated.
//!
//! Cost: O(rows + distinct place words), expected hash lookup per event.
//! Projection classification reads at most two steps of each distinct place.

use hd_base::{HashMap, HashSet};
use hd_tir::ir::{Body, NONE, Proj, ReadMode, Root, Tag, local_flags, u32_of};

#[derive(Clone, Copy, Default)]
struct RootInfo {
    count: u8,
    row: u32,
    value: u32,
    escaped: bool,
    changed: bool,
}

/// Immutable body index; rebuild after any TIR rewrite.
pub struct Fields {
    roots: Vec<RootInfo>,
    stores: HashMap<(u32, u32), Vec<(u32, u32)>>,
    escaped: HashSet<(u32, u32)>,
    reads: HashMap<usize, (u32, u32)>,
}

impl Fields {
    /// The callback counts instruction and distinct-place visits.
    pub fn with_work(body: &Body, visit: &mut impl FnMut()) -> Self {
        let mut out = Self {
            roots: vec![RootInfo::default(); body.local_ty.len()],
            stores: HashMap::default(),
            escaped: HashSet::default(),
            reads: HashMap::default(),
        };
        for (l, root) in out.roots.iter_mut().enumerate() {
            visit();
            root.escaped = body.local_flags[l]
                & (local_flags::PARAM | local_flags::CAPTURED | local_flags::CAPTURED_ASSIGNED)
                != 0;
        }
        for &(_, local, _) in &body.storage {
            visit();
            if let Some(root) = out.roots.get_mut(local.idx()) {
                root.escaped = true;
            }
        }
        let mut places = HashMap::default();
        for i in 0..body.len() {
            visit();
            let tag = body.tags[i];
            if !matches!(tag, Tag::Read | Tag::Store | Tag::Ref | Tag::Drop) {
                continue;
            }
            let word = body.data[i][0];
            let (local, field, exact, whole) = *places.entry(word).or_insert_with(|| {
                visit();
                let p = body.view(word);
                let Root::Local(l) = p.root else {
                    return (None, None, false, false);
                };
                let mut steps = p.steps(body);
                match (steps.next(), steps.next()) {
                    (None, _) => (Some(l), None, false, true),
                    (Some(Proj::Field(k)), None) => (Some(l), Some(k), true, false),
                    (Some(Proj::Field(k)), Some(_)) => (Some(l), Some(k), false, false),
                    _ => (Some(l), None, false, false),
                }
            });
            let Some(local) = local else {
                continue;
            };
            let root = &mut out.roots[local as usize];
            let escapes = tag == Tag::Ref
                || tag == Tag::Drop
                || tag == Tag::Read && body.data[i][1] != ReadMode::Copy as u32;
            if whole && tag == Tag::Store {
                root.count = root.count.saturating_add(1).min(2);
                root.row = u32_of(i);
                root.value = body.data[i][1];
            } else if let Some(field) = field {
                let key = (local, field);
                if tag == Tag::Store {
                    root.changed = true;
                    out.stores
                        .entry(key)
                        .or_default()
                        .push((u32_of(i), body.data[i][1]));
                }
                if escapes || !exact && tag == Tag::Store {
                    out.escaped.insert(key);
                    root.changed = true;
                }
                if exact && tag == Tag::Read && body.data[i][1] == ReadMode::Copy as u32 {
                    out.reads.insert(i, key);
                }
            } else if escapes || tag == Tag::Store {
                root.escaped = true;
            }
        }
        out
    }

    /// The sole whole-local initialization row and its source value.
    #[must_use]
    pub fn initializer(&self, local: usize) -> Option<(u32, u32)> {
        let r = self.roots.get(local)?;
        (r.count == 1 && !r.escaped && r.value != NONE).then_some((r.row, r.value))
    }
    /// Writes rooted at this member, in instruction order.
    #[must_use]
    pub fn stores(&self, local: u32, field: u32) -> &[(u32, u32)] {
        self.stores.get(&(local, field)).map_or(&[], Vec::as_slice)
    }
    /// Whether an address, move, or overlapping access precludes tracking the member.
    #[must_use]
    pub fn escaped(&self, local: u32, field: u32) -> bool {
        self.roots.get(local as usize).is_none_or(|r| r.escaped)
            || self.escaped.contains(&(local, field))
    }
    /// The local and member of an exact field copy read.
    #[must_use]
    pub fn field(&self, read: usize) -> Option<(u32, u32)> {
        self.reads.get(&read).copied()
    }
    /// The initializer operand of an unmodified field in an aggregate
    /// whose constructor is known on every incoming path.
    pub(super) fn initial_field(
        &self,
        body: &Body,
        constructors: &[u32],
        local: u32,
        field: u32,
    ) -> Option<u32> {
        self.untouched(local, field).then_some(())?;
        let (_, value) = self.initializer(local as usize)?;
        let made = *constructors.get(hd_tir::ir::Ref(value).as_inst()?.0 as usize)?;
        let &[_, record] = body.data.get(made as usize)?;
        body.record(record).get(field as usize).copied()
    }

    /// Whether the member retains its value from construction.
    #[must_use]
    pub fn untouched(&self, local: u32, field: u32) -> bool {
        !self.escaped(local, field) && self.stores(local, field).is_empty()
    }
    /// A whole copy can retain its constructor origin only when no member
    /// changed. Otherwise copying a mutated member would resurrect its initializer.
    #[must_use]
    pub fn whole_unchanged(&self, local: usize) -> bool {
        self.roots
            .get(local)
            .is_some_and(|r| !r.changed && !r.escaped)
    }
}
