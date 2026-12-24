//! A recorder of the layouts one link computed, with what it read of the
//! program to compute them: the self-hosted layout's equivalence check
//! (#3384, the `layout` view of the `emit` stage in
//! `crates/hd_driver/tests/selfhost.rs`).
//!
//! With [`record_links`] on, a link's end ([`link_done`], which
//! `hd_wasm` calls inside its layout cache) takes every type the link's
//! cache answered for, and every type those are made of. For each it
//! records the answers the layout reads from the program
//! (`ProgramEnv`): the type its newtypes strip to, an enum's variant
//! payloads, a struct's substituted fields, its std kind, its `std.simd`
//! vector kind, its `Drop` hook, whether it is an A1 class reference.
//! It also records the link's own answers, as the view text below.
//! The driver writes them with the program's type tables
//! ([`Link::encode`]), and [`take_recorded`] hands the links out in the
//! order they ended.
//!
//! The self-hosted layout (`selfhost/src/emit/layout.hd`) reads the
//! tables into a fresh pool, computes each type's layout from the
//! recorded answers alone, and prints the same text. The Rust side's text
//! is the link's, so the two layouts agree type by type, on the types a
//! real program lays out. rustc's `-Zprint-type-sizes` prints the same
//! facts for a comparison across compilers.
//!
//! The hook is compiled only with the `testing` feature. There, a link
//! with recording off pays one relaxed load; a recording link pays one
//! visit per type it holds, after its emission.
//!
//! View text, one block per laid-out type, the type by its table row;
//! its values and an enum's flat layout only where the link asked
//! ([`shown`]):
//!
//! ```text
//! t7 mem 8 4 [0:i32:4u 4:i32:4u] niche=0:4:4/1..=4294967295 uninhabited=0
//! t7 layout 8 4 scalars=2 repr=scalars contains=0 fields=[0,4] niche=0:4:4/1..=4294967295 uninhabited=0
//! t9 flat cell(0:i32:1u #0 direct) positions=[[[1]],[[1,2]]] offsets=[[4],[4,8]] 12 4 [..] niche=.. uninhabited=0
//! t7 facts tracked=1 counted=1 local=0 thin=0 drop=0
//! t7 refs 0:c:[]
//! ```

use hd_types::InternPool;

#[cfg(feature = "testing")]
pub use recorder::*;

/// Whether a link ending now records its layouts: `false` without the
/// `testing` feature.
#[must_use]
pub fn recording() -> bool {
    #[cfg(feature = "testing")]
    {
        recorder::on::ON.load(std::sync::atomic::Ordering::Relaxed)
    }
    #[cfg(not(feature = "testing"))]
    {
        false
    }
}

/// The end of a link, inside its layout cache ([`crate::cached`]): with
/// recording on, records what the cache laid out. One relaxed load
/// otherwise.
#[inline]
pub fn link_done(pool: &InternPool, env: &dyn hd_mono::ProgramEnv) {
    #[cfg(feature = "testing")]
    if recording() {
        recorder::record(pool, env);
    }
    #[cfg(not(feature = "testing"))]
    let _ = (pool, env);
}

#[cfg(feature = "testing")]
mod recorder {
    use std::fmt::Write as _;

    use hd_types::{InternPool, Ty};

    use crate::{Disc, Enc, Leaf, Mem, Niche, Val};

    pub(crate) use on::record;

    /// What the program answered about one type ([`Link`]): the layout's
    /// inputs.
    #[derive(Clone, Debug)]
    pub struct Row {
        pub ty: Ty,
        pub strip: Ty,
        /// [`flags`] bits.
        pub flags: u8,
        pub variants: Vec<Vec<Ty>>,
        pub fields: Vec<Ty>,
    }

    /// The bits of [`Row::flags`].
    pub mod flags {
        /// A declared type whose std kind is `Suspend`.
        pub const SUSPEND: u8 = 1;
        /// A `std.simd` `Simd`.
        pub const SIMD: u8 = 2;
        /// A `std.simd` `Mask`.
        pub const MASK: u8 = 4;
        /// A declared type that implements `std.rt.Drop`.
        pub const DROP: u8 = 8;
        /// The A1 class reference (`hd_mono::is_class_ref`).
        pub const CLASS_REF: u8 = 16;
        /// An enum or a sum: [`super::Row::variants`] holds its payloads.
        pub const ENUM: u8 = 32;
        /// Reached only as a reference's target: its strip is its one answer.
        pub const SHALLOW: u8 = 64;
    }

    /// One link's recording: its target, the inputs of every type it holds,
    /// and the view text of each type it laid out.
    #[derive(Clone, Debug)]
    pub struct Link {
        pub wasm64: bool,
        pub rows: Vec<Row>,
        /// The laid-out types, each with its view text.
        pub laid: Vec<(Ty, u8, String)>,
    }

    impl Link {
        /// The recording's bytes: the target, the tables of every type it
        /// names, then the input rows, then each laid-out type with its
        /// text. `None` when a type cannot be written. Cost: one visit per
        /// distinct type, one word per row entry.
        #[must_use]
        pub fn encode(&self, mut tw: hd_types::wire::TableWriter<'_>) -> Option<Vec<u8>> {
            let mut body = hd_base::wire::Writer::default();
            let ty =
                |tw: &mut hd_types::wire::TableWriter<'_>, w: &mut hd_base::wire::Writer, t| {
                    w.u32(tw.ty(t).ok()?);
                    Some(())
                };
            body.len_of(&self.rows);
            for r in &self.rows {
                ty(&mut tw, &mut body, r.ty)?;
                ty(&mut tw, &mut body, r.strip)?;
                body.u8(r.flags);
                body.len_of(&r.variants);
                for v in &r.variants {
                    body.len_of(v);
                    for &f in v {
                        ty(&mut tw, &mut body, f)?;
                    }
                }
                body.len_of(&r.fields);
                for &f in &r.fields {
                    ty(&mut tw, &mut body, f)?;
                }
            }
            body.len_of(&self.laid);
            for (t, shown, text) in &self.laid {
                ty(&mut tw, &mut body, *t)?;
                body.u8(*shown);
                body.str(text);
            }
            let mut w = hd_base::wire::Writer::default();
            w.u8(u8::from(self.wasm64));
            tw.write(&mut w);
            w.bytes.extend_from_slice(&body.bytes);
            Some(w.bytes)
        }
    }

    /// The Rust layout's view text of one recording ([`Link::encode`]): each
    /// laid-out type's block, the type named by its table row. `None` when
    /// the bytes are malformed.
    #[must_use]
    pub fn view(bytes: &[u8]) -> Option<String> {
        let mut r = hd_base::wire::Reader::new(bytes);
        let _target = r.u8();
        skip_tables(&mut r)?;
        for _ in 0..r.count() {
            r.u32();
            r.u32();
            r.u8();
            for _ in 0..r.count() {
                for _ in 0..r.count() {
                    r.u32();
                }
            }
            for _ in 0..r.count() {
                r.u32();
            }
        }
        let mut out = String::new();
        for _ in 0..r.count() {
            let row = r.u32();
            let _shown = r.u8();
            let text = r.str();
            for line in text.lines() {
                let _ = writeln!(out, "t{row} {line}");
            }
        }
        r.ok().then_some(out)
    }

    /// Reads past the type tables of `hd_types::wire` without interning
    /// them: paths, symbols and rows.
    fn skip_tables(r: &mut hd_base::wire::Reader<'_>) -> Option<()> {
        for _ in 0..r.count() {
            r.u32();
            r.u8();
            r.str();
        }
        for _ in 0..r.count() {
            r.str();
        }
        for _ in 0..r.count() {
            r.u8();
            for _ in 0..r.count() {
                r.u32();
            }
        }
        r.ok().then_some(())
    }

    fn val(v: Val) -> &'static str {
        match v {
            Val::I32 => "i32",
            Val::I64 => "i64",
            Val::F32 => "f32",
            Val::F64 => "f64",
            Val::V128 => "v128",
        }
    }

    fn leaf(l: Leaf) -> String {
        format!(
            "{}:{}:{}{}",
            l.offset,
            val(l.val),
            l.bytes,
            if l.signed { "s" } else { "u" }
        )
    }

    fn niche(n: Option<Niche>) -> String {
        n.map_or_else(
            || "niche=-".to_owned(),
            |n| {
                format!(
                    "niche={}:{}:{}/{}..={}",
                    n.offset, n.bytes, n.size, n.start, n.end
                )
            },
        )
    }

    fn mem_text(m: &Mem) -> String {
        let leaves: Vec<String> = m.leaves.iter().copied().map(leaf).collect();
        format!(
            "{} {} [{}] {} uninhabited={}",
            m.size,
            m.align,
            leaves.join(" "),
            niche(m.niche),
            u8::from(m.uninhabited)
        )
    }

    fn enc(e: Enc) -> String {
        match e {
            Enc::Direct => "direct".to_owned(),
            Enc::Niche {
                untagged,
                first,
                last,
                start,
                bytes,
            } => format!("niche({untagged},{first},{last},{start},{bytes})"),
        }
    }

    fn discr(d: &crate::Discr) -> String {
        format!("{} #{} {}", leaf(d.leaf), d.value, enc(d.enc))
    }

    fn nested<T>(items: &[T], one: impl Fn(&T) -> String) -> String {
        let inner: Vec<String> = items.iter().map(one).collect();
        format!("[{}]", inner.join(","))
    }

    /// What a laid-out type's view shows beside its [`crate::Layout`]
    /// and its facts: its values ([`crate::mem`]) with the references
    /// among them ([`crate::ref_leaves`]), and an enum's
    /// [`crate::Flat`], each only when the link asked for it, as a type
    /// past [`crate::INDIRECT`] values has a layout but never its leaves,
    /// which can number its bytes.
    pub mod shown {
        pub const MEM: u8 = 1;
        pub const FLAT: u8 = 2;
    }

    /// The view text of type `t` as the link in place lays it out, with
    /// the parts [`shown`] names.
    fn text(pool: &InternPool, env: &dyn hd_mono::ProgramEnv, t: Ty, shown: u8) -> String {
        let mut out = String::new();
        if shown & shown::MEM != 0 {
            match crate::mem(pool, env, t) {
                Ok(m) => {
                    let _ = writeln!(out, "mem {}", mem_text(&m));
                }
                Err(_) => {
                    let _ = writeln!(out, "mem error");
                }
            }
        }
        match crate::layout(pool, env, t) {
            Ok(l) => {
                let repr = match &l.repr {
                    crate::Repr::Scalars(_) => "scalars".to_owned(),
                    crate::Repr::Memory => "memory".to_owned(),
                    crate::Repr::Vector(s) => {
                        format!("vector({:?},{},{})", s.lane, s.lanes, u8::from(s.mask))
                    }
                };
                let fields = match &l.fields {
                    crate::Fields::Primitive => "primitive".to_owned(),
                    crate::Fields::Record { offsets } => nested(offsets, u32::to_string),
                };
                let _ = writeln!(
                    out,
                    "layout {} {} scalars={} repr={repr} contains={} fields={fields} {} uninhabited={}",
                    l.size,
                    l.align,
                    l.scalars,
                    u8::from(l.contains_memory),
                    niche(l.niche),
                    u8::from(l.uninhabited)
                );
            }
            Err(_) => {
                let _ = writeln!(out, "layout error");
            }
        }
        let flat = if shown & shown::FLAT == 0 {
            Ok(None)
        } else {
            crate::flat(pool, env, t)
        };
        match flat {
            Ok(Some(f)) => {
                let disc = match f.disc {
                    Disc::One(k) => format!("one({k})"),
                    Disc::Cell(d) => format!("cell({})", discr(&d)),
                };
                let positions =
                    nested(&f.positions, |v| nested(v, |fs| nested(fs, u32::to_string)));
                let offsets = nested(&f.offsets, |v| nested(v, u32::to_string));
                let _ = writeln!(
                    out,
                    "flat {disc} positions={positions} offsets={offsets} {}",
                    mem_text(&f.mem)
                );
            }
            Ok(None) => {}
            Err(_) => {
                let _ = writeln!(out, "flat error");
            }
        }
        let _ = writeln!(
            out,
            "facts tracked={} counted={} local={} thin={} drop={}",
            u8::from(crate::tracked(pool, env, t)),
            u8::from(crate::counted(pool, env, t)),
            u8::from(crate::holds_local_ref(pool, env, t)),
            u8::from(crate::holds_thin_ref(pool, env, t)),
            u8::from(crate::holds_drop(pool, env, t)),
        );
        if shown & shown::MEM != 0 {
            let refs: Vec<String> = crate::ref_leaves(pool, env, t)
                .iter()
                .map(|r| {
                    let guards = nested(&r.guards, |(d, v, n)| format!("{}={v}/{n}", discr(d)));
                    format!("{}:{}:{guards}", r.value, if r.counted { "c" } else { "l" })
                })
                .collect();
            let _ = writeln!(out, "refs {}", refs.join(" "));
        }
        out
    }

    pub(crate) mod on {
        use std::sync::Mutex;
        use std::sync::atomic::AtomicBool;

        use hd_base::SliceSort as _;
        use hd_mono::ProgramEnv;
        use hd_mono::layout::StdKind;
        use hd_types::{AdtId, InternPool, Ty, TyData};

        use super::{Link, Row, flags};

        pub(crate) static ON: AtomicBool = AtomicBool::new(false);
        pub(crate) static PENDING: Mutex<Vec<Link>> = Mutex::new(Vec::new());
        pub(crate) static RECORDED: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());

        /// The types the link's cache answered for, by raw id: what it laid
        /// out, and what it asked a fact of.
        fn laid() -> Vec<(Ty, u8)> {
            crate::SCOPE.with(|s| {
                let s = s.borrow();
                let Some(s) = s.as_ref() else {
                    return Vec::new();
                };
                let mut all: Vec<Ty> = (s.mems.keys())
                    .chain(s.tracks.keys())
                    .chain(s.counts.keys())
                    .chain(s.drops.keys())
                    .chain(s.thin_refs.keys())
                    .chain(s.local_refs.keys())
                    .chain(s.flats.keys())
                    .chain(s.variants.keys())
                    .chain(s.members.keys())
                    .copied()
                    .collect();
                all.extend(s.layouts.typed_keys());
                all.sort_stable_by_key(|t| t.0);
                all.dedup();
                all.into_iter()
                    .map(|t| {
                        let mem = if s.mems.contains_key(&t) {
                            super::shown::MEM
                        } else {
                            0
                        };
                        let flat = if s.flats.contains_key(&t) {
                            super::shown::FLAT
                        } else {
                            0
                        };
                        (t, mem | flat)
                    })
                    .collect()
            })
        }

        /// One type's answers, and the types they name that the layout reads
        /// next: what it holds by value, and a reference's target, which it
        /// only strips (`shallow`).
        fn row(
            pool: &InternPool,
            env: &dyn ProgramEnv,
            t: Ty,
            shallow: bool,
        ) -> (Row, Vec<(Ty, bool)>) {
            let strip = crate::strip_newtype(pool, env, t);
            let mut next = vec![(strip, shallow)];
            let mut row = Row {
                ty: t,
                strip,
                flags: if shallow { flags::SHALLOW } else { 0 },
                variants: Vec::new(),
                fields: Vec::new(),
            };
            if hd_mono::is_class_ref(pool, t) {
                row.flags |= flags::CLASS_REF;
            }
            if shallow {
                return (row, next);
            }
            // A reference's target is only stripped; a primitive, function,
            // trait value or parameter asks the program nothing more.
            if let TyData::Ref { inner, .. } = pool.get(t) {
                next.push((inner, true));
            }
            if let TyData::Adt(id, args) = pool.get(t) {
                if let AdtId::Declared(def) = id {
                    if env.std_kind(def) == StdKind::Suspend {
                        row.flags |= flags::SUSPEND;
                    }
                    match env.vector(def) {
                        Some(hd_mono::layout::Vector::Simd) => row.flags |= flags::SIMD,
                        Some(hd_mono::layout::Vector::Mask) => row.flags |= flags::MASK,
                        None => {}
                    }
                    if env.has_drop(def) {
                        row.flags |= flags::DROP;
                    }
                }
                // A std kind's or a vector's parts are not laid out.
                let plain = id
                    .get()
                    .is_none_or(|d| env.std_kind(d) == StdKind::Other && env.vector(d).is_none());
                if plain {
                    if let Some(vs) = hd_mono::layout::enum_variants(pool, env, id, args) {
                        row.flags |= flags::ENUM;
                        row.variants = vs;
                    } else {
                        row.fields = hd_mono::layout::product_fields(pool, env, id, args);
                    }
                }
                next.extend(row.variants.iter().flatten().map(|&f| (f, false)));
                next.extend(row.fields.iter().map(|&f| (f, false)));
            }
            (row, next)
        }

        /// Records the link in place on this thread ([`super::link_done`]).
        /// Cost: one row per type the link holds, each type's answers once.
        pub(crate) fn record(pool: &InternPool, env: &dyn ProgramEnv) {
            let laid = laid();
            let mut rows = Vec::new();
            // A type is visited deep once; shallow once at most before that.
            let mut seen: hd_base::HashMap<Ty, bool> = hd_base::HashMap::default();
            let mut work: Vec<(Ty, bool)> = laid.iter().rev().map(|&(t, _)| (t, false)).collect();
            while let Some((t, shallow)) = work.pop() {
                // Seen deep, or seen shallow and asked shallow again.
                if seen
                    .get(&t)
                    .is_some_and(|&was_shallow| !was_shallow || shallow)
                {
                    continue;
                }
                seen.insert(t, shallow);
                let (r, next) = row(pool, env, t, shallow);
                rows.push(r);
                work.extend(next.into_iter().rev());
            }
            let laid = laid
                .into_iter()
                .map(|(t, shown)| (t, shown, super::text(pool, env, t, shown)))
                .collect();
            PENDING
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(Link {
                    wasm64: pool.target() == hd_base::WasmTarget::Wasm64,
                    rows,
                    laid,
                });
        }
    }

    /// Turns link recording on or off for the links that end from now on.
    pub fn record_links(on: bool) {
        on::ON.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    /// The links recorded since the last call, in the order they ended, not
    /// written yet: the driver writes each with its tables ([`Link::encode`])
    /// and hands the bytes to [`submit`].
    pub fn take_pending() -> Vec<Link> {
        std::mem::take(
            &mut *on::PENDING
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    /// Adds one link's written recording.
    pub fn submit(bytes: Vec<u8>) {
        on::RECORDED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(bytes);
    }

    /// Hands out the links written so far, in the order they ended.
    pub fn take_recorded() -> Vec<Vec<u8>> {
        std::mem::take(
            &mut *on::RECORDED
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }
}
