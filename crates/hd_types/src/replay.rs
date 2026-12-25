//! A recorder of one body's inference-table calls and their answers, and
//! their replay: the self-hosted unifier's equivalence check (#3384, the
//! `unify` view of `crates/hd_driver/tests/selfhost.rs`).
//!
//! With [`record_bodies`] on, each body's [`InferTable`] records every
//! outermost call the checker and the solver make on it (`fresh`, `unify`,
//! `unify_batch`, `unify_join`, `snapshot`, `rollback`, `trial_mark`,
//! `rollback_trial`, `rebind`, `alias`, `mark_signed`, `resolve`,
//! `resolve_row`, `shallow`, `shallow_or_closed`, `kind_of`, `class_of`,
//! `may_hold`, `open_literals_since`), with its arguments and answer; a
//! call the table makes on itself is part of the outer one. When the body
//! ends, its recording is written with the entry-local tables
//! ([`TableWriter::with_variables`]), so it names its types by content,
//! inference variables included, and [`take_recorded`] hands the bodies
//! out in the order they ended.
//!
//! [`replay`] reads a recording into a fresh pool and runs the calls on a
//! fresh table, in order, with the recorded arguments: a rollback or a
//! trial goes to the recorded mark, so each call meets the state the
//! checker's did. It prints each answer that differs from the recorded
//! one. The self-hosted stage replays the same bytes against its own pool
//! and table and prints the same text, so the two unifiers agree answer
//! by answer, and the Rust replay's own text says where the Rust table's
//! answers depend on its run (an id order) rather than on the calls.
//! rustc checks its trait solver the same way: the new solver's proof
//! trees (`-Znext-solver` with `dump-solver-proof-tree`) record each goal
//! and its answer for a later comparison.
//!
//! The hook is compiled only with the `testing` feature. There, a table
//! with no recorder pays one branch per call and allocates nothing
//! (`tests/replay_off.rs` counts allocations); a recording table pays one
//! event per outermost call, and the body's end writes each distinct type
//! once.

use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use hd_base::InferVar;
use hd_base::wire::{Reader, Writer};
use hd_intern::{PathTable, ShardedInterner};

use crate::pool::{InternPool, LocalPool, RowId, Ty, Types};
use crate::unify::{InferTable, Snapshot, TrialMark, UnifyError, VarKind};
use crate::wire::{TableWriter, Tables};

static ON: AtomicBool = AtomicBool::new(false);
static RECORDED: Mutex<Vec<Recorded>> = Mutex::new(Vec::new());

/// One body's recordings: its inference table's calls ([`Recorder`]), its
/// solver goals ([`crate::solve_replay`]) and the wire form of its checked
/// TIR, empty for a body that stopped before it had one, with what the
/// checker's last steps made it from.
#[derive(Clone, Debug)]
pub struct Recorded {
    pub name: String,
    pub unify: Vec<u8>,
    pub solve: Vec<u8>,
    pub tir: Vec<u8>,
    pub finish: Vec<u8>,
}

/// What the checker's own run says of a recorded body: whether another
/// checker's body of the same function is compared with it. The last byte
/// of [`Recorded::finish`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Ending {
    /// It is finished: another checker gives the same body, or none.
    Clean = 0,
    /// It reported something, so no other checker may give a body.
    Reported = 1,
    /// It reported nothing, and its run-time loans were left out, as an
    /// earlier body of the module reported an error and no code is made of
    /// the module. It is no reference for another checker's.
    Unfinished = 2,
}

/// Turns body recording on or off for the bodies checked from now on.
pub fn record_bodies(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// Whether a body checked now records its table's calls: one relaxed
/// load per body.
#[must_use]
pub fn recording() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Hands out the bodies recorded so far, in the order they ended.
pub fn take_recorded() -> Vec<Recorded> {
    std::mem::take(
        &mut *RECORDED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    )
}

/// Adds one body's recordings.
pub fn submit(body: Recorded) {
    RECORDED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(body);
}

/// One recorded call and its answer.
#[derive(Clone, Debug)]
pub enum Event {
    Fresh(VarKind, Ty),
    Unify(bool, Ty, Ty, Result<(), UnifyError>),
    Batch(Vec<(InferVar, Ty)>, Result<(), UnifyError>),
    Snapshot(usize),
    Rollback(usize),
    TrialMark(usize, usize),
    RollbackTrial(usize, usize),
    Rebind(Ty, Ty),
    Alias(InferVar, Ty),
    MarkSigned(Ty),
    Resolve(Ty, Ty),
    ResolveRow(RowId, RowId),
    Shallow(Ty, Ty),
    ShallowOrClosed(Ty, Ty),
    KindOf(Ty, Option<VarKind>),
    ClassOf(Ty, Option<u32>),
    MayHold(Ty, u8, bool),
    OpenLiterals(usize, Vec<(Ty, VarKind)>),
}

/// The event tags of a recording.
mod tag {
    pub const FRESH: u8 = 0;
    pub const UNIFY: u8 = 1;
    pub const BATCH: u8 = 2;
    pub const SNAPSHOT: u8 = 3;
    pub const ROLLBACK: u8 = 4;
    pub const TRIAL_MARK: u8 = 5;
    pub const ROLLBACK_TRIAL: u8 = 6;
    pub const REBIND: u8 = 7;
    pub const ALIAS: u8 = 8;
    pub const MARK_SIGNED: u8 = 9;
    pub const RESOLVE: u8 = 10;
    pub const RESOLVE_ROW: u8 = 11;
    pub const SHALLOW: u8 = 12;
    pub const SHALLOW_OR_CLOSED: u8 = 13;
    pub const KIND_OF: u8 = 14;
    pub const CLASS_OF: u8 = 15;
    pub const MAY_HOLD: u8 = 16;
    pub const OPEN_LITERALS: u8 = 17;
}

/// One body's recorded calls. `busy` marks an outermost call in progress,
/// so the calls it makes on its own table are not recorded again.
#[derive(Clone, Debug, Default)]
pub struct Recorder {
    events: RefCell<Vec<Event>>,
    busy: Cell<bool>,
}

impl Recorder {
    /// Whether a call starting now is outermost: then it is recorded when
    /// it ends ([`Recorder::done`]).
    pub(crate) fn enter(&self) -> bool {
        !self.busy.replace(true)
    }

    /// Ends the outermost call with its event.
    pub(crate) fn done(&self, e: Event) {
        self.events.borrow_mut().push(e);
        self.busy.set(false);
    }

    /// The recording's bytes: the tables of every type it names
    /// ([`TableWriter::with_variables`]), then the event count and each
    /// event, its types by row. `None` when a type cannot be written.
    /// Cost: one visit per distinct type, one row per event word.
    pub fn encode(
        &self,
        types: Types<'_>,
        paths: &PathTable,
        syms: &ShardedInterner,
    ) -> Option<Vec<u8>> {
        let mut tw = TableWriter::with_variables(types, paths, syms);
        let mut ev = Writer::default();
        let events = self.events.borrow();
        for e in events.iter() {
            encode_event(&mut tw, &mut ev, e)?;
        }
        let mut w = Writer::default();
        tw.write(&mut w);
        w.len_of(&events);
        w.bytes.extend_from_slice(&ev.bytes);
        Some(w.bytes)
    }
}

fn kind_word(k: VarKind) -> u8 {
    match k {
        VarKind::General => 0,
        VarKind::IntLit => 1,
        VarKind::SignedIntLit => 2,
        VarKind::FloatLit => 3,
    }
}

fn kind_of_word(w: u8) -> Option<VarKind> {
    Some(match w {
        0 => VarKind::General,
        1 => VarKind::IntLit,
        2 => VarKind::SignedIntLit,
        3 => VarKind::FloatLit,
        _ => return None,
    })
}

fn word(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

const NONE: u32 = u32::MAX;

fn encode_event(tw: &mut TableWriter<'_>, w: &mut Writer, e: &Event) -> Option<()> {
    let ty = |tw: &mut TableWriter<'_>, w: &mut Writer, t: Ty| -> Option<()> {
        w.u32(tw.ty(t).ok()?);
        Some(())
    };
    match e {
        Event::Fresh(k, t) => {
            w.u8(tag::FRESH);
            w.u8(kind_word(*k));
            ty(tw, w, *t)?;
        }
        Event::Unify(join, a, b, answer) => {
            w.u8(tag::UNIFY);
            w.u8(u8::from(*join));
            ty(tw, w, *a)?;
            ty(tw, w, *b)?;
            encode_answer(tw, w, answer)?;
        }
        Event::Batch(eqs, answer) => {
            w.u8(tag::BATCH);
            w.len_of(eqs);
            for (v, t) in eqs {
                w.u32(v.raw());
                ty(tw, w, *t)?;
            }
            encode_answer(tw, w, answer)?;
        }
        Event::Snapshot(s) => {
            w.u8(tag::SNAPSHOT);
            w.u32(word(*s));
        }
        Event::Rollback(s) => {
            w.u8(tag::ROLLBACK);
            w.u32(word(*s));
        }
        Event::TrialMark(t, v) | Event::RollbackTrial(t, v) => {
            w.u8(if matches!(e, Event::TrialMark(..)) {
                tag::TRIAL_MARK
            } else {
                tag::ROLLBACK_TRIAL
            });
            w.u32(word(*t));
            w.u32(word(*v));
        }
        Event::Rebind(var, t) => {
            w.u8(tag::REBIND);
            ty(tw, w, *var)?;
            ty(tw, w, *t)?;
        }
        Event::Alias(v, t) => {
            w.u8(tag::ALIAS);
            w.u32(v.raw());
            ty(tw, w, *t)?;
        }
        Event::MarkSigned(t) => {
            w.u8(tag::MARK_SIGNED);
            ty(tw, w, *t)?;
        }
        Event::Resolve(t, r) | Event::Shallow(t, r) | Event::ShallowOrClosed(t, r) => {
            w.u8(match e {
                Event::Resolve(..) => tag::RESOLVE,
                Event::Shallow(..) => tag::SHALLOW,
                _ => tag::SHALLOW_OR_CLOSED,
            });
            ty(tw, w, *t)?;
            ty(tw, w, *r)?;
        }
        Event::ResolveRow(r, out) => {
            w.u8(tag::RESOLVE_ROW);
            w.u32(tw.row_id(*r).ok()?);
            w.u32(tw.row_id(*out).ok()?);
        }
        Event::KindOf(t, k) => {
            w.u8(tag::KIND_OF);
            ty(tw, w, *t)?;
            w.u8(k.map_or(u8::MAX, kind_word));
        }
        Event::ClassOf(t, c) => {
            w.u8(tag::CLASS_OF);
            ty(tw, w, *t)?;
            w.u32(c.unwrap_or(NONE));
        }
        Event::MayHold(t, mask, answer) => {
            w.u8(tag::MAY_HOLD);
            ty(tw, w, *t)?;
            w.u8(*mask);
            w.u8(u8::from(*answer));
        }
        Event::OpenLiterals(start, open) => {
            w.u8(tag::OPEN_LITERALS);
            w.u32(word(*start));
            w.len_of(open);
            for (t, k) in open {
                ty(tw, w, *t)?;
                w.u8(kind_word(*k));
            }
        }
    }
    Some(())
}

fn encode_answer(
    tw: &mut TableWriter<'_>,
    w: &mut Writer,
    a: &Result<(), UnifyError>,
) -> Option<()> {
    match a {
        Ok(()) => w.u8(0),
        Err(UnifyError::Mismatch { expected, found }) => {
            w.u8(1);
            w.u32(tw.ty(*expected).ok()?);
            w.u32(tw.ty(*found).ok()?);
        }
        Err(UnifyError::Occurs { var, ty }) => {
            w.u8(2);
            w.u32(var.raw());
            w.u32(tw.ty(*ty).ok()?);
        }
        Err(UnifyError::Kind { var, ty }) => {
            w.u8(3);
            w.u32(var.raw());
            w.u32(tw.ty(*ty).ok()?);
        }
    }
    Some(())
}

/// Replays one recording ([`Recorder::encode`]) on a fresh pool and table,
/// and prints each answer that differs from the recorded one: a line
/// `EVENT CALL want WANT got GOT`, with types by their recorded row
/// (`#ROW`, or `new` for one the recording does not hold). `None` when the
/// bytes are malformed. `selfhost/src/types/replay.hd` prints the same
/// text from the same bytes. Cost: one intern per table row, then each
/// call's own cost.
#[must_use]
pub fn replay(bytes: &[u8]) -> Option<String> {
    let global = InternPool::new();
    let local = LocalPool::new();
    let pool = Types::with_local(&global, &local);
    let paths = PathTable::new();
    let syms = paths.symbols();
    let mut r = Reader::new(bytes);
    let t = Tables::read_variables(&mut r, pool, &paths, &syms)?;
    // Each item's first row: a type's among the type rows, a row's among
    // the `ROW` rows, as their numbers are apart.
    let mut ty_row: hd_base::HashMap<u32, usize> = hd_base::HashMap::default();
    let mut row_row: hd_base::HashMap<u32, usize> = hd_base::HashMap::default();
    for (k, (&id, &tg)) in t.rows.iter().zip(&t.tags).enumerate() {
        let index = match tg {
            crate::wire::tag::LIST => continue,
            crate::wire::tag::ROW => &mut row_row,
            _ => &mut ty_row,
        };
        index.entry(id).or_insert(k);
    }
    let named = |index: &hd_base::HashMap<u32, usize>, id: u32| {
        index
            .get(&id)
            .map_or_else(|| "new".to_owned(), |k| format!("#{k}"))
    };
    let shown = |id: u32| named(&ty_row, id);
    let ty = |r: &mut Reader<'_>| -> Option<Ty> { t.ty(r.u32()) };
    let var = |r: &mut Reader<'_>| InferVar::from_raw(r.u32());
    let mut table = InferTable::default();
    let mut out = String::new();
    let n = r.count();
    let mut diverge = |k: usize, call: &str, want: String, got: String| {
        if want != got {
            let _ = writeln!(out, "{k} {call} want {want} got {got}");
        }
    };
    let answer = |a: &Result<(), UnifyError>| match a {
        Ok(()) => "ok".to_owned(),
        Err(UnifyError::Mismatch { expected, found }) => {
            format!("mismatch {} {}", shown(expected.0), shown(found.0))
        }
        Err(UnifyError::Occurs { var, ty }) => format!("occurs ?{} {}", var.raw(), shown(ty.0)),
        Err(UnifyError::Kind { var, ty }) => format!("kind ?{} {}", var.raw(), shown(ty.0)),
    };
    // A recorded type row, shown as an answer is: by its item's first row.
    let at = |r: &mut Reader<'_>| -> Option<String> { Some(shown(*t.rows.get(r.u32() as usize)?)) };
    let read_answer = |r: &mut Reader<'_>| -> Option<String> {
        Some(match r.u8() {
            0 => "ok".to_owned(),
            1 => {
                let a = at(r)?;
                format!("mismatch {a} {}", at(r)?)
            }
            2 => {
                let v = r.u32();
                format!("occurs ?{v} {}", at(r)?)
            }
            3 => {
                let v = r.u32();
                format!("kind ?{v} {}", at(r)?)
            }
            _ => return None,
        })
    };
    let kind_text =
        |k: Option<VarKind>| k.map_or_else(|| "-".to_owned(), |k| kind_word(k).to_string());
    for k in 0..n {
        let tg = r.u8();
        match tg {
            tag::FRESH => {
                let kind = kind_of_word(r.u8())?;
                let want = at(&mut r)?;
                let got = table.fresh(pool, kind);
                diverge(k, "fresh", want, shown(got.0));
            }
            tag::UNIFY => {
                let join = r.u8() != 0;
                let (a, b) = (ty(&mut r)?, ty(&mut r)?);
                let want = read_answer(&mut r)?;
                let got = if join {
                    table.unify_join(pool, a, b)
                } else {
                    table.unify(pool, a, b)
                };
                diverge(k, "unify", want, answer(&got));
            }
            tag::BATCH => {
                let mut eqs = Vec::new();
                for _ in 0..r.count() {
                    let v = var(&mut r);
                    eqs.push((v, ty(&mut r)?));
                }
                let want = read_answer(&mut r)?;
                let got = table.unify_batch(pool, &eqs);
                diverge(k, "batch", want, answer(&got));
            }
            tag::SNAPSHOT => {
                let want = r.u32();
                let got = table.snapshot().len();
                diverge(k, "snapshot", want.to_string(), got.to_string());
            }
            tag::ROLLBACK => table.rollback(Snapshot::at(r.u32() as usize)),
            tag::TRIAL_MARK => {
                let (want_t, want_v) = (r.u32(), r.u32());
                let got = table.trial_mark();
                diverge(
                    k,
                    "mark",
                    format!("{want_t} {want_v}"),
                    format!("{} {}", got.trail(), got.vars()),
                );
            }
            tag::ROLLBACK_TRIAL => {
                let (t, v) = (r.u32() as usize, r.u32() as usize);
                table.rollback_trial(TrialMark::at(t, v));
            }
            tag::REBIND => {
                let (v, t) = (ty(&mut r)?, ty(&mut r)?);
                table.rebind(pool, v, t);
            }
            tag::ALIAS => {
                let v = var(&mut r);
                table.alias(pool, v, ty(&mut r)?);
            }
            tag::MARK_SIGNED => table.mark_signed(pool, ty(&mut r)?),
            tag::RESOLVE | tag::SHALLOW | tag::SHALLOW_OR_CLOSED => {
                let t = ty(&mut r)?;
                let want = at(&mut r)?;
                let (call, got) = match tg {
                    tag::RESOLVE => ("resolve", table.resolve(pool, t)),
                    tag::SHALLOW => ("shallow", table.shallow(pool, t)),
                    _ => ("closed", table.shallow_or_closed(pool, t)),
                };
                diverge(k, call, want, shown(got.0));
            }
            tag::RESOLVE_ROW => {
                let row = RowId(t.rows.get(r.u32() as usize).copied()?);
                let want = named(&row_row, *t.rows.get(r.u32() as usize)?);
                let got = table.resolve_row(pool, row);
                diverge(k, "row", want, named(&row_row, got.0));
            }
            tag::KIND_OF => {
                let t = ty(&mut r)?;
                let want = r.u8();
                let want = if want == u8::MAX {
                    "-".to_owned()
                } else {
                    want.to_string()
                };
                diverge(k, "kind", want, kind_text(table.kind_of(pool, t)));
            }
            tag::CLASS_OF => {
                let t = ty(&mut r)?;
                let want = r.u32();
                let want = if want == NONE {
                    "-".to_owned()
                } else {
                    want.to_string()
                };
                let got = table
                    .class_of(pool, t)
                    .map_or_else(|| "-".to_owned(), |c| c.to_string());
                diverge(k, "class", want, got);
            }
            tag::MAY_HOLD => {
                let t = ty(&mut r)?;
                let mask = r.u8();
                let want = r.u8() != 0;
                let got = table.may_hold(pool, t, mask);
                diverge(k, "hold", want.to_string(), got.to_string());
            }
            tag::OPEN_LITERALS => {
                let start = r.u32() as usize;
                let mut want = Vec::new();
                for _ in 0..r.count() {
                    let t = at(&mut r)?;
                    want.push(format!("{t}:{}", r.u8()));
                }
                let got: Vec<String> = (table.open_literals_since(pool, start).into_iter())
                    .map(|(t, kind)| format!("{}:{}", shown(t.0), kind_word(kind)))
                    .collect();
                diverge(k, "literals", want.join(" "), got.join(" "));
            }
            _ => return None,
        }
    }
    r.ok().then_some(out)
}

#[cfg(test)]
mod tests {
    use super::replay;
    use crate::pool::{InternPool, LocalPool, Ty, Types};
    use crate::unify::{InferTable, VarKind};
    use hd_intern::PathTable;

    /// A recording replays to the answers it holds, and a replay that
    /// meets a different answer prints it: here a unification recorded
    /// as a success replays after the recording's `fresh` is dropped.
    #[test]
    fn a_replay_gives_the_recorded_answers_and_prints_a_difference() {
        let (global, local, paths) = (InternPool::new(), LocalPool::new(), PathTable::new());
        let syms = paths.symbols();
        let pool = Types::with_local(&global, &local);
        let mut table = InferTable::recording();
        let a = table.fresh(pool, VarKind::General);
        let b = table.fresh(pool, VarKind::IntLit);
        let pair = pool.product(pool.list(&[a, b]), None);
        let m = table.trial_mark();
        table.unify(pool, a, Ty::BOOL).expect("a takes bool");
        assert!(table.unify(pool, b, Ty::BOOL).is_err());
        table.rollback_trial(m);
        table.unify(pool, a, b).expect("two variables unify");
        let _ = table.resolve(pool, pair);
        let _ = table.kind_of(pool, a);
        let rec = table.recorder().expect("a recording table");
        let bytes = rec.encode(pool, &paths, &syms).expect("written");
        assert_eq!(replay(&bytes).as_deref(), Some(""));
        // Each event of this recording is 9 bytes or more, and the last is
        // `kind_of`: its recorded answer is its last byte.
        let mut changed = bytes.clone();
        *changed.last_mut().expect("an event") = 0;
        assert_eq!(replay(&changed).as_deref(), Some("8 kind want 0 got 1\n"));
        assert_eq!(replay(&bytes[..bytes.len() - 1]), None, "a cut recording");
    }
}
