//! One entry per program, as in the dev link's object pack. The outer
//! key is only a locality hint. Each list has its own content key and
//! records even negative guard answers. A competing writer costs misses.
//! Cost: one index pass over the previous pack, one lookup per instance,
//! and linear work in the reads and requests kept by this collection.

use super::{CacheSection, Env, Owed, lock};
use hd_base::{
    DefId, Hash128, HashMap, NotImplemented, StableHasher, Stage, StageResult,
    wire::{Reader, Writer},
};
use hd_cache::EntryKind;
use hd_mono::{
    ProgramEnv,
    effects::{Effects, Scan, Store},
};
use std::ops::Range;

pub(super) struct Pack<'a> {
    env: &'a Env<'a>,
    key: Hash128,
    _claim: Option<Owed<'a>>,
    old: Option<CacheSection>,
    index: HashMap<Hash128, Range<usize>>,
    next: Writer,
    scanned: usize,
    reused: usize,
    verified: usize,
}

impl<'a> Pack<'a> {
    pub(super) fn new(env: &'a Env<'a>, root: DefId) -> Self {
        let mut h = StableHasher::new("reach-pack-v1");
        h.hash(env.run.program_identity);
        h.hash(env.path_hash(root));
        h.u8(u8::from(env.run.checked()));
        let key = h.finish();
        let (old, claim) = match env.run.lookup_owed(EntryKind::Unit, key) {
            Ok(mut sections) => (sections.pop(), None),
            Err(owed) => (None, Some(owed)),
        };
        let mut index = HashMap::default();
        if let Some(bytes) = &old {
            let mut r = Reader::new(bytes);
            while r.ok() && !r.at_end() {
                let id = r.hash();
                let size = r.blob().len();
                let end = r.pos();
                index.insert(id, end - size..end);
            }
            if !r.ok() {
                index.clear();
            }
        }
        Self {
            env,
            key,
            _claim: claim,
            old,
            index,
            next: Writer::default(),
            scanned: 0,
            reused: 0,
            verified: 0,
        }
    }

    fn key(&self, input: Scan<'_>) -> Option<Hash128> {
        let run = self.env.run;
        let at = std::ptr::from_ref(input.body).addr();
        let wired = self.env.p.wires.read(at as u64).get(&at).map(|w| w.named.0);
        let body = if let Some(hash) = wired {
            hash
        } else {
            // Generated bodies can lack an owned entry. Their reach
            // keys still pin the instance arguments.
            let (bytes, _) = hd_tir::wire::write_body_knowing(
                input.body,
                &run.pool,
                &run.paths,
                &run.syms,
                run.pool.list_items(run.fingerprint_args(input.args)),
            )
            .ok()?;
            hd_tir::wire::content_hash(&bytes)
        };
        let mut h = StableHasher::new("reach-instance-v1");
        h.hash(input.instance);
        h.hash(body);
        // A late thread start can request a second list in the same walk.
        h.u8(u8::from(input.threads));
        Some(h.finish())
    }
}

impl Store for Pack<'_> {
    fn effects(&mut self, input: Scan<'_>) -> StageResult<Effects> {
        let env = self.env;
        let guard = |d| {
            #[cfg(feature = "testing")]
            if super::own::test_hooks::hide_guards(env.run) {
                return false;
            }
            env.intrinsic(d).as_deref() == Some("threads_reachable")
        };
        let unchanged = |d, then| {
            #[cfg(feature = "testing")]
            if super::own::test_hooks::forgets(env.run, super::testing::ReadKind::ThreadGuard) {
                return true;
            }
            guard(d) == then
        };
        let Some(key) = self.key(input) else {
            self.scanned += 1;
            return Ok(input.recorded(|| Some(env.tables()), guard));
        };
        self.next.hash(key);
        if let Some(bytes) = self
            .old
            .as_ref()
            .zip(self.index.get(&key))
            .map(|(old, range)| &old[range.clone()])
            && let Some(hit) = Effects::read(bytes, input.body, unchanged)
        {
            if env.run.verifies_cache_hits() {
                self.verified += 1;
                if input.run(guard) != hit {
                    return Err(NotImplemented::bug(
                        Stage::Collect,
                        "stored reachability effects differ from a fresh scan",
                    ));
                }
            }
            self.reused += 1;
            self.next.blob(bytes);
            return Ok(hit);
        }
        self.scanned += 1;
        let effects = input.run(guard);
        // Reserve the blob length to write directly into the next pack.
        let pos = self.next.bytes.len();
        self.next.u32(0);
        effects.write(&mut self.next);
        let size = hd_tir::ir::u32_of(self.next.bytes.len() - pos - 4);
        self.next.bytes[pos..pos + 4].copy_from_slice(&size.to_le_bytes());
        Ok(effects)
    }

    fn finish(self: Box<Self>) {
        let run = self.env.run;
        if self.scanned != 0 || self.index.len() != self.reused {
            run.put(EntryKind::Unit, self.key, &[&self.next.bytes]);
        }
        let mut c = lock(&run.counters);
        c.effects_bytes_read += self.old.as_ref().map_or(0, |bytes| bytes.len());
        c.effects_bytes_built += self.next.bytes.len();
        c.effects_scanned += self.scanned;
        c.effects_reused += self.reused;
        c.effects_verified += self.verified;
    }
}
