//! What the store calls the instances of a build (`pkg.program.stored`): the
//! stage names them, and the run keeps each name.

use hd_base::wire::Writer;
use hd_base::{DefId, Hash128, HashMap, StableHasher, StageResult};

use super::super::opt_answers::flags;
use super::super::opt_stage::NAMES;
use super::super::{ProgramTables, Run, lock};
use super::{Env, Node};

/// The most instances one job names. A name costs a few hashes, and a job a
/// round trip and the types that its instance of the stage was not told yet.
const AT_ONCE: usize = 256;

/// An instance's name across builds, and its key where a build may store its
/// forms.
#[derive(Clone, Copy, Default)]
pub(crate) struct Name {
    pub(super) id: Hash128,
    pub(super) key: Option<Hash128>,
}

/// Of each instance that a walk reached, or that was named alone.
pub(crate) type NameMap = HashMap<Node, Name>;

impl Run<'_> {
    /// Names those of `nodes` that have no name yet.
    pub(super) fn name_all(&self, p: &ProgramTables, nodes: &[Node]) {
        let new: Vec<Node> = {
            let known = lock(&self.instance_names);
            (nodes.iter().copied())
                .filter(|n| !known.contains_key(n))
                .collect()
        };
        let parts: Vec<&[Node]> = new.chunks(AT_ONCE).collect();
        let name = |part: &&[Node]| self.with_env(p, |env| env.name_part(part));
        if let [part] = &parts[..] {
            name(part);
        } else {
            hd_sched::par_map(&parts, name);
        }
    }

    /// The settings that key a body which the program says, and those of a
    /// std body, which every program shares. The second is `None` where std is
    /// the root package: it is not the toolchain's, and may hold the
    /// implementations of its tests.
    fn name_settings(&self, w: &mut Writer) {
        let mut program = StableHasher::new("stored-settings-v1");
        self.hash_run_settings(&mut program);
        w.hash(program.finish());
        w.u8(u8::from(self.package != "std"));
        if self.package != "std" {
            let mut shared = StableHasher::new("stored-toolchain-v1");
            shared.hash(self.toolchain);
            shared.hash(self.gates.key());
            w.hash(shared.finish());
        }
    }
}

impl Env<'_> {
    /// Instance `node`'s name. One that no walk reached is named alone: an
    /// answer to a stage may read what the passes left of it, which is
    /// nothing.
    pub(super) fn name(&self, node: Node) -> Name {
        if let Some(&name) = lock(&self.run.instance_names).get(&node) {
            return name;
        }
        self.name_part(&[node]);
        let known = lock(&self.run.instance_names);
        known.get(&node).copied().unwrap_or_default()
    }

    /// Names `part` in one job. A stage that fails leaves them with no key,
    /// and fails the build.
    fn name_part(&self, part: &[Node]) {
        let made = self.named_in_stage(part).unwrap_or_else(|e| {
            lock(&self.p.bodies.own_error).get_or_insert_with(|| e.to_string());
            vec![Name::default(); part.len()]
        });
        if let Some(all) = &self.run.summaries {
            lock(&all.nodes).extend(made.iter().zip(part).map(|(name, &n)| (name.id, n)));
        }
        lock(&self.run.instance_names).extend(part.iter().copied().zip(made));
    }

    /// The names of `part`, whose job asks of a generated family's
    /// declarations at most. So an answer to a body's job may name an
    /// instance.
    fn named_in_stage(&self, part: &[Node]) -> StageResult<Vec<Name>> {
        let ask = |w: &mut super::super::opt_stage::Message<'_>| {
            w.u8(NAMES);
            self.run.name_settings(w);
            let told = self.rows(w, |rows| {
                rows.count(part.len());
                (part.iter()).try_for_each(|&(def, args)| {
                    rows.def(def);
                    rows.list(args)?;
                    self.write_source(def, &mut rows.words);
                    Some(())
                })
            });
            told.ok_or_else(|| "an instance has no wire form".to_owned())
        };
        self.nested_job("the names of instances", ask, |r| {
            (0..part.len())
                .map(|_| {
                    Some(Name {
                        id: r.hash(),
                        key: (r.u8() != 0).then(|| r.hash()),
                    })
                })
                .collect()
        })
    }

    /// Where item `def`'s checked body is from
    /// (`pkg.program.stored.read_source`): a hash and a few flags, or that
    /// it has none an earlier build could have. A name is a part of a key, so
    /// it says no reads.
    fn write_source(&self, def: DefId, w: &mut Writer) {
        let run = self.run;
        let body = run.lazy_body(self.p, def);
        let body = body.filter(|_| !self.collection_writes(def));
        let source = body.and_then(|b| Some((b.wire.as_ref()?, b.tir_hash()?)));
        let Some(((module, entry, at), hash)) = source else {
            w.u8(0);
            return;
        };
        let package = usize::from(run.table.modules[*module].package);
        // The views show the owned form's node indices, which the body's own
        // hash leaves out. Emission reads only whether one is present, so in
        // any other build a body moved in its file keeps its entry.
        let views = !run.host.render_tir.is_empty();
        let std = package + 1 == run.table.packages.len();
        let bits = [true, std, self.entry_root(def), run.fetched[package], views];
        w.u8(u8::try_from(flags(&bits)).unwrap_or_default());
        w.hash(hash);
        if views {
            let mut shown = StableHasher::new("shown-body");
            shown.bytes(entry.get(at.clone()).unwrap_or_default());
            w.hash(shown.finish());
        }
    }
}
