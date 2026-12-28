//! What the driver keeps of a collected program (#3384): its file, which later
//! jobs read what they need of (`selfhost/src/mono/file.hd`), its instances
//! and the bodies they run, whose numbers `selfhost/src/mono/order.hd` gives.
//!
//! Cost: the output's size.

use std::sync::Arc;

use crate::tables::{Tables, Told};
use crate::tir::SourceAt;
use hd_base::wire::Reader;
use hd_base::{DefId, Hash128, NodeIdx};

use super::own::kept::KeptBody;
use super::{Env, ProgramTables, Run};

pub(super) struct Instance {
    pub(super) item: DefId,
    /// The first requesting user instruction on the instantiation path, or
    /// the declaration of a root. Std and generated edges inherit it.
    pub(super) origin: SourceAt,
    /// Which of the bodies it runs, or `NONE` for an adapter that forwards
    /// its call.
    pub(super) body: u32,
}

/// A body that instances run.
struct Runs {
    /// The row of the first of them in the order of the module.
    first: usize,
    /// `None` for its item's own.
    body: Option<Arc<KeptBody>>,
}

/// What provides the packages' host traits that a program's entry needs, by
/// which its engine is chosen (`selfhost/src/mono/starts.hd`).
#[derive(Clone, Copy, Default)]
pub(super) enum Providers {
    /// It needs none.
    #[default]
    None,
    /// A C library does, each.
    Libraries,
    /// Another does, one at least.
    Other,
}

/// The output of collection, as the driver reads it.
#[derive(Default)]
pub(super) struct Collected {
    /// The program as the stages read it (`pkg.mono.file`).
    pub(super) file: Vec<u8>,
    pub(super) instances: Vec<Instance>,
    bodies: Vec<Runs>,
    /// The init bodies' instances, in initialization order.
    pub(super) inits: Vec<Hash128>,
    /// What provides the packages' traits among the values that the host gives
    /// the functions it runs.
    pub(super) providers: Providers,
    /// For a test program that may be split, the first case of each chunk
    /// after the first (`selfhost/src/mono/chunks.hd`).
    pub(super) cuts: Vec<u32>,
    /// Whether the instances' origins are those of an earlier build, whose code
    /// may have moved since (`recollect.rs`).
    pub(super) moved: bool,
}

impl Collected {
    /// The distinct bodies that the instances run, by number; `None` where an item has none.
    pub(super) fn bodies<'a>(
        &'a self,
        run: &'a Run<'_>,
        p: &'a ProgramTables,
    ) -> Option<Vec<&'a KeptBody>> {
        let one = |of: &'a Runs| match &of.body {
            Some(body) => Some(&**body),
            None => run.body_of(p, self.instances[of.first].item),
        };
        self.bodies.iter().map(one).collect()
    }

    /// The item whose own body instance `row` runs.
    pub(super) fn own_body(&self, row: u32) -> Option<DefId> {
        let of = self.instances.get(row as usize)?;
        let body = self.bodies.get(of.body as usize)?;
        body.body.is_none().then_some(of.item)
    }
}

/// What a result says of a body before it (`pkg.mono.told`).
const OF_ITEM: u8 = 0;
const MADE: u8 = 1;
const HELD: u8 = 2;

impl Env<'_> {
    /// The program `r` holds, whose bodies the driver gave are `held`'s by
    /// number, and how many bodies collection made and owned itself; `None`
    /// when the words do not read.
    pub(super) fn read_collected(
        &self,
        r: &mut Reader<'_>,
        told: &mut Told,
        held: &[Arc<KeptBody>],
    ) -> Option<(Collected, usize)> {
        let file = r.blob().to_vec();
        let t = self.run.tables(r)?;
        let instance = |r: &mut Reader<'_>| {
            Some(Instance {
                item: t.def(r.u32())?,
                origin: source(r, &t)?,
                body: r.u32(),
            })
        };
        let instances: Vec<_> = (0..r.count()).map(|_| instance(r)).collect::<Option<_>>()?;
        let inits = (0..r.count()).map(|_| r.hash()).collect();
        let providers = match r.u8() {
            0 => Providers::None,
            1 => Providers::Libraries,
            _ => Providers::Other,
        };
        let mut made = Vec::new();
        let mut bodies = Vec::new();
        for k in 0..r.count() {
            let first = r.u32() as usize;
            instances.get(first)?;
            let body = match r.u8() {
                OF_ITEM => None,
                MADE => {
                    made.push(k);
                    None
                }
                HELD => Some(held.get(r.u32() as usize)?.clone()),
                _ => return None,
            };
            bodies.push(Runs { first, body });
        }
        // The bodies made there come last, in their order.
        for &k in &made {
            bodies[k].body = Some(Arc::new(
                (self
                    .run
                    .told_body(instances[bodies[k].first].item, r, told)?)
                .into(),
            ));
        }
        let out = Collected {
            file,
            instances,
            bodies,
            inits,
            providers,
            cuts: Vec::new(),
            moved: false,
        };
        Some((out, made.len()))
    }
}

fn source(r: &mut Reader<'_>, t: &Tables) -> Option<SourceAt> {
    Some(SourceAt {
        item: t.def_or_none(r.u32())?,
        derived: r.u8() != 0,
        node: NodeIdx::from_raw(r.u32()),
    })
}
