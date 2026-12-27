//! The owned bodies of a run, and what the link reads of one beside its code.

use std::sync::OnceLock;

use crate::tir::{Body, BodyKind};
use hd_base::Hash128;
use hd_types::TyList;

use super::super::{CacheSection, ProgramTables, Run, lock};

/// An owned body that the run keeps: one its passes made, or the bytes that
/// the store has of one, which are read when something first asks for the
/// body. After an edit almost nothing does, since the link takes the units of
/// an unchanged body and collection the scans of it, so a build reads no body
/// that it does not work on. rustc's on-disk cache loads the MIR of a green
/// query so.
pub(crate) struct KeptBody {
    /// `None` inside for bytes that do not read.
    body: OnceLock<Option<Body>>,
    stored: Option<CacheSection>,
    /// Of its stored bytes, where the store has them or was given them.
    pub(crate) named: Option<Named>,
    pub(crate) kind: BodyKind,
    /// How many instructions it has.
    pub(crate) len: usize,
}

/// What the bytes of an owned form say to the key of its unit.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Named {
    /// Their hash (`crate::tir::body::tir_hash`).
    pub(crate) hash: Hash128,
    /// The declarations that they name, with their ancestors.
    pub(crate) paths: Box<[Hash128]>,
    /// The types that the key of the entry supplies: the instance's arguments
    /// in a dev build. Reach and unit keys hold the instance's identity.
    pub(crate) known: TyList,
}

impl Named {
    /// Of the bytes `wire`; `None` when their tables do not read.
    pub(crate) fn of(wire: &[u8], known: TyList) -> Option<Self> {
        Some(Self {
            hash: crate::tir::body::tir_hash(wire),
            paths: crate::tir::body::path_hashes(wire)?.into(),
            known,
        })
    }
}

impl From<Body> for KeptBody {
    fn from(body: Body) -> Self {
        Self::made(body, None)
    }
}

impl KeptBody {
    pub(super) fn made(body: Body, named: Option<Named>) -> Self {
        Self {
            kind: body.kind,
            len: body.len(),
            body: OnceLock::from(Some(body)),
            stored: None,
            named,
        }
    }

    /// The body that the store has the bytes of; `None` when their head does
    /// not read, which their entry's reader takes for a miss. Cost: one hash
    /// of the bytes and one of each path that they name.
    pub(super) fn stored(wire: &CacheSection, known: TyList) -> Option<Self> {
        let (kind, len) = crate::tir::body::outline(wire)?;
        Some(Self {
            body: OnceLock::new(),
            stored: Some(wire.clone()),
            named: Some(Named::of(wire, known)?),
            kind,
            len,
        })
    }

    /// The body where nothing has to be read for it.
    pub(crate) fn ready(&self) -> Option<&Body> {
        self.body.get()?.as_ref()
    }
}

impl Run<'_> {
    /// The body of `kept`, whose bytes are read on the first ask. The store
    /// checksums them, so bytes that do not read are a fault of the compiler,
    /// and `Collect` fails with it.
    pub(crate) fn kept_body<'b>(&self, p: &ProgramTables, kept: &'b KeptBody) -> Option<&'b Body> {
        let read = || {
            let (wire, named) = (kept.stored.as_ref()?, kept.named.as_ref()?);
            let known = self.pool.list_items(named.known);
            let Some((body, _)) = Body::read(wire, self.tables(), known) else {
                lock(&p.bodies.own_error)
                    .get_or_insert_with(|| "a stored owned body does not read".to_owned());
                return None;
            };
            #[cfg(feature = "testing")]
            super::test_hooks::verify_wire(self, &body, named.known, wire);
            let path = self.names().path(body.item);
            lock(&self.counters).owned_decoded.push(path);
            Some(body)
        };
        kept.body.get_or_init(read).as_ref()
    }
}
