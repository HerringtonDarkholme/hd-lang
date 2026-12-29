//! The instances of a run, by the names that the stages give them
//! (`pkg.program.instances`). A message names one after its row, where its
//! reader was not told of that: the item's path, and the type arguments with
//! their tables. The driver keeps the rows by name, for other stages and the
//! store, and reads of one the item alone.
//!
//! Cost: one map entry per instance, and a lookup for each name read.

use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use crate::paths::PathKind;
use crate::tables::{Tables, Told};
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, HashMap, HashSet, PathId, StableHasher};

use super::super::{Run, lock};

/// An instance as collection keys it (`pkg.program.build.Build.node`): its
/// name across builds, which is all that two are compared by. A non-generic
/// item's, and a generic item's own body's, has no type arguments.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Node {
    pub(crate) id: Hash128,
    pub(crate) def: DefId,
    /// Whether it has type arguments.
    pub(crate) generic: bool,
}

impl PartialEq for Node {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Node {}

impl Hash for Node {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

struct Row {
    node: Node,
    item: Box<[u8]>,
    /// Empty for no type arguments.
    args: Box<[u8]>,
}

#[derive(Default)]
pub(crate) struct Nodes(Mutex<HashMap<Hash128, Arc<Row>>>);

impl Run<'_> {
    /// The instance of `def` with no type arguments, named as
    /// `pkg.mono.keys.Canons.instance_key` does.
    pub(crate) fn plain_node(&self, def: DefId) -> Node {
        let path = PathId::from_raw(def.raw());
        let mut name = StableHasher::new("inst");
        name.hash(self.paths.hash(path));
        name.u8(0);
        name.u16(0);
        name.len(0);
        let id = name.finish();
        let node = Node {
            id,
            def,
            generic: false,
        };
        lock(&self.nodes.0).entry(id).or_insert_with(|| {
            let named = |at: PathId| at.get().is_some().then_some(at);
            let up = |&at: &PathId| named(self.paths.parent(at));
            let mut above: Vec<_> = std::iter::successors(named(path), up).collect();
            above.reverse();
            let mut item = Writer::default();
            for at in above {
                item.u8(self.paths.kind(at) as u8);
                item.str(self.paths.segment(at));
            }
            Arc::new(Row {
                node,
                item: item.bytes.into(),
                args: Box::default(),
            })
        });
        node
    }

    /// The instances that a message or an entry names, after the rows that come
    /// with them, whose writer has them from then on. `None` when they do not
    /// read, or name a deep type whose row the store dropped.
    pub(crate) fn learn_nodes(&self, r: &mut Reader<'_>, told: &mut Told) -> Option<Vec<Node>> {
        self.learn_deep(r, told)?;
        for _ in 0..r.count() {
            let (id, item, args) = (r.hash(), r.blob(), r.blob());
            told.nodes.insert(id);
            if lock(&self.nodes.0).contains_key(&id) {
                continue;
            }
            if !args.is_empty() && !self.has_deep_rows(args) {
                return None;
            }
            let mut path = PathId::NONE;
            let segments = &mut Reader::new(item);
            while segments.ok() && !segments.at_end() {
                let kind = PathKind::from_u8(segments.u8())?;
                path = self.paths.intern(path, kind, segments.str());
            }
            if !segments.ok() || path == PathId::NONE {
                return None;
            }
            let node = Node {
                id,
                def: DefId::from_raw(path.raw()),
                generic: !args.is_empty(),
            };
            let (item, args) = (item.into(), args.into());
            lock(&self.nodes.0).insert(id, Arc::new(Row { node, item, args }));
        }
        self.named_nodes(r)
    }

    /// The instances that a message names, whose rows this run has.
    pub(crate) fn named_nodes(&self, r: &mut Reader<'_>) -> Option<Vec<Node>> {
        let known = lock(&self.nodes.0);
        let named = (0..r.count()).map(|_| Some(known.get(&r.hash())?.node));
        named.collect::<Option<_>>().filter(|_| r.ok())
    }

    /// The one instance that a message names.
    pub(crate) fn learn_node(&self, r: &mut Reader<'_>, told: &mut Told) -> Option<Node> {
        let [node] = self.learn_nodes(r, told)?[..] else {
            return None;
        };
        Some(node)
    }

    /// Names `nodes`, after the rows of them and of their deep types that
    /// `told`'s reader lacks, which then has them.
    pub(crate) fn tell_nodes(&self, nodes: &[Node], told: &mut Told, w: &mut Writer) {
        let rows = self.rows_of(nodes, &mut told.nodes);
        let tables = rows.iter().map(|row| &*row.args);
        self.tell_deep(tables.filter(|args| !args.is_empty()), &mut told.deep, w);
        write_nodes(nodes, &rows, w);
    }

    /// Names `nodes` for an entry, with all their rows. Those of deep types
    /// have entries of their own.
    pub(crate) fn store_nodes(&self, nodes: &[Node], w: &mut Writer) {
        w.u32(0);
        write_nodes(nodes, &self.rows_of(nodes, &mut HashSet::default()), w);
    }

    /// The rows of `nodes` that are not in `had`, which then has them.
    fn rows_of(&self, nodes: &[Node], had: &mut HashSet<Hash128>) -> Vec<Arc<Row>> {
        let known = lock(&self.nodes.0);
        let new = nodes.iter().filter(|node| had.insert(node.id));
        new.filter_map(|node| known.get(&node.id).cloned())
            .collect()
    }

    /// The path of each declaration that the type arguments of `nodes` name at
    /// any depth, with its ancestors, by hash.
    pub(super) fn argument_paths(&self, nodes: &[Node]) -> Option<Vec<Hash128>> {
        let mut out = Vec::new();
        for row in self.rows_of(nodes, &mut HashSet::default()) {
            if row.node.generic {
                out.extend(Tables::read_path_hashes(&mut Reader::new(&row.args))?);
            }
        }
        Some(out)
    }
}

fn write_nodes(nodes: &[Node], rows: &[Arc<Row>], w: &mut Writer) {
    w.len_of(rows);
    for row in rows {
        w.hash(row.node.id);
        w.blob(&row.item);
        w.blob(&row.args);
    }
    write_names(nodes, w);
}

/// Names `nodes` for a reader that needs no row of them.
pub(super) fn write_names(nodes: &[Node], w: &mut Writer) {
    w.len_of(nodes);
    for node in nodes {
        w.hash(node.id);
    }
}

/// What the walk reads of an inlined body (`Effects.tell_walk`): the nodes it
/// names and the length-prefixed lists + memory equation bytes.
pub(crate) struct Facts(Vec<Node>, Vec<u8>);

impl Facts {
    /// The nodes whose bodies its calls run and what its glue reaches (first two lists).
    pub(super) fn near(&self) -> &[Node] {
        let r = &mut Reader::new(&self.1);
        let count = r.u32() as usize + r.u32() as usize;
        self.0.get(..count).unwrap_or(&self.0)
    }

    /// Writes it for the walk, by the nodes' names.
    pub(super) fn tell(&self, w: &mut Writer) {
        write_names(&self.0, w);
        w.bytes.extend_from_slice(&self.1);
    }
}

impl Run<'_> {
    pub(crate) fn learn_facts(&self, r: &mut Reader<'_>, told: &mut Told) -> Option<Facts> {
        Some(Facts(self.learn_nodes(r, told)?, r.blob().to_vec()))
    }

    pub(super) fn write_facts(&self, facts: &Facts) -> Vec<u8> {
        let mut w = Writer::default();
        self.store_nodes(&facts.0, &mut w);
        w.blob(&facts.1);
        w.bytes
    }

    pub(super) fn read_facts(&self, bytes: &[u8]) -> Option<Facts> {
        let r = &mut Reader::new(bytes);
        let facts = self.learn_facts(r, &mut Told::default())?;
        (r.ok() && r.at_end()).then_some(facts)
    }
}
