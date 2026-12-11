//! What a release walk reads of each inlined body, stored with it (#2826).
//!
//! [`Run::owned_bottom_up`] inlines each node to find what it calls and
//! to build its memory equation, then owns its component, from the
//! store while the component's recorded answers hold. A warm walk took
//! each inlined body from the store, decoded it, and scanned it again for
//! those two facts, though they are functions of the body and the
//! declarations its key holds. So the store keeps them beside the body
//! ([`Facts`]), and a warm walk keeps the body's stored bytes
//! ([`Form::Stored`]), decoding them only when the component's passes run.
//!
//! Precedent: rustc's incremental queries keep a query's result and its
//! dependency edges apart, and `try_mark_green` walks the edges without
//! loading the result, which it decodes only when a red query reads it.
//! Here the edges are the summarized callees, and the equation is the
//! one other fact the walk reads before the component's key decides.

use hd_base::DefId;
use hd_base::wire::{Reader, Writer};
use hd_tir::ir::{Body, Callee, ChoiceKind};
use hd_tir::own::memory_effects::{
    BodyEffects, CallEffect, HandleOrigin, Origin, Transfer, Writes,
};
use hd_types::TyList;
use hd_types::wire::{TableWriter, Tables};

use super::super::{CacheSection, Run, lock};
use super::Node;

/// A walked node's inlined body: made in this walk, or the store's bytes,
/// decoded when its component's passes run ([`Run::decoded`]).
pub(super) enum Form {
    Body(Box<Body>),
    Stored(CacheSection),
}

/// What the walk reads of an inlined body: the nodes it calls, in the
/// order [`super::Env::summarized_callees`] gives them, and in release its
/// memory equation ([`super::Env::conditional_equation`]).
pub(super) struct Facts {
    pub(super) callees: Vec<Node>,
    pub(super) equation: Option<BodyEffects>,
}

fn put_writes(w: &mut Writer, v: Writes) {
    w.u8(u8::from(v.external));
    w.u64(v.parameters);
    w.u64(v.handles);
    w.u64(v.shapes);
}

fn get_writes(r: &mut Reader<'_>) -> Writes {
    Writes {
        external: r.u8() != 0,
        parameters: r.u64(),
        handles: r.u64(),
        shapes: r.u64(),
    }
}

fn put_origin(w: &mut Writer, o: Origin) {
    match o {
        Origin::Private => w.u8(0),
        Origin::Parameter(k) => {
            w.u8(1);
            w.u32(k);
        }
        Origin::External => w.u8(2),
        Origin::Elements => w.u8(3),
    }
}

fn get_origin(r: &mut Reader<'_>) -> Option<Origin> {
    Some(match r.u8() {
        0 => Origin::Private,
        1 => Origin::Parameter(r.u32()),
        2 => Origin::External,
        3 => Origin::Elements,
        _ => return None,
    })
}

fn put_handle(w: &mut Writer, h: HandleOrigin) {
    match h {
        HandleOrigin::Trusted => w.u8(0),
        HandleOrigin::Parameter(k) => {
            w.u8(1);
            w.u32(k);
        }
        HandleOrigin::Unknown => w.u8(2),
    }
}

fn get_handle(r: &mut Reader<'_>) -> Option<HandleOrigin> {
    Some(match r.u8() {
        0 => HandleOrigin::Trusted,
        1 => HandleOrigin::Parameter(r.u32()),
        2 => HandleOrigin::Unknown,
        _ => return None,
    })
}

fn put_origins(w: &mut Writer, os: &[Origin]) {
    w.len_of(os);
    for &o in os {
        put_origin(w, o);
    }
}

fn get_origins(r: &mut Reader<'_>) -> Option<Vec<Origin>> {
    (0..r.count()).map(|_| get_origin(r)).collect()
}

fn put_transfer(w: &mut Writer, t: &Transfer) {
    match t {
        Transfer::Arguments(arguments) => {
            w.u8(0);
            put_origins(w, arguments);
        }
        Transfer::WithHandles {
            references,
            handles,
        } => {
            w.u8(1);
            put_origins(w, references);
            w.len_of(handles);
            for &h in handles {
                put_handle(w, h);
            }
        }
        Transfer::Any(writes) => {
            w.u8(2);
            put_writes(w, *writes);
        }
    }
}

fn get_transfer(r: &mut Reader<'_>) -> Option<Transfer> {
    Some(match r.u8() {
        0 => Transfer::Arguments(get_origins(r)?),
        1 => Transfer::WithHandles {
            references: get_origins(r)?,
            handles: (0..r.count())
                .map(|_| get_handle(r))
                .collect::<Option<_>>()?,
        },
        2 => Transfer::Any(get_writes(r)),
        _ => return None,
    })
}

/// A callee's words ([`Callee::words`]) with its IDs as rows of `t`.
fn put_callee(t: &mut TableWriter<'_>, w: &mut Writer, c: &Callee) -> Option<()> {
    match *c {
        Callee::Item { def, targs } => {
            w.u8(0);
            w.u32(t.def(def));
            w.u32(t.list(targs).ok()?);
        }
        Callee::TraitMethod {
            trait_,
            method,
            self_ty,
            targs,
            choice: (kind, value),
        } => {
            w.u8(1);
            w.u32(t.def(trait_));
            w.u32(t.def(method));
            w.u32(t.ty(self_ty).ok()?);
            w.u32(t.list(targs).ok()?);
            w.u32(kind as u32);
            // An impl choice and a trait-value choice name the item, as
            // the body's wire form writes them.
            w.u32(if names_item(kind) {
                t.def(DefId::from_raw(value))
            } else {
                value
            });
        }
    }
    Some(())
}

fn names_item(kind: ChoiceKind) -> bool {
    matches!(kind, ChoiceKind::Impl | ChoiceKind::TraitValue)
}

fn get_callee(t: &Tables, r: &mut Reader<'_>) -> Option<Callee> {
    Some(match r.u8() {
        0 => Callee::Item {
            def: t.def(r.u32())?,
            targs: t.list(r.u32())?,
        },
        1 => {
            let (trait_, method) = (t.def(r.u32())?, t.def(r.u32())?);
            let (self_ty, targs) = (t.ty(r.u32())?, t.list(r.u32())?);
            let kind = ChoiceKind::from_u32(r.u32())?;
            let value = r.u32();
            let value = if names_item(kind) {
                t.def(value)?.raw()
            } else {
                value
            };
            Callee::TraitMethod {
                trait_,
                method,
                self_ty,
                targs,
                choice: (kind, value),
            }
        }
        _ => return None,
    })
}

impl Run<'_> {
    /// `facts`' stored form: the tables of the IDs it names, then the
    /// callees and the equation by row. `None` when a type has no wire form.
    pub(super) fn write_facts(&self, facts: &Facts) -> Option<Vec<u8>> {
        let mut t = TableWriter::new(&self.pool, &self.paths, &self.syms);
        let mut w = Writer::default();
        w.len_of(&facts.callees);
        for &(def, args) in &facts.callees {
            w.u32(t.def(def));
            w.u32(t.list(args).ok()?);
        }
        w.u8(u8::from(facts.equation.is_some()));
        if let Some(e) = &facts.equation {
            put_writes(&mut w, e.direct);
            w.len_of(&e.calls);
            for call in &e.calls {
                w.u32(call.instruction);
                put_callee(&mut t, &mut w, &call.callee)?;
                put_transfer(&mut w, &call.transfer);
            }
        }
        let mut out = Writer::default();
        t.write(&mut out);
        out.bytes.extend_from_slice(&w.bytes);
        Some(out.bytes)
    }

    /// The [`Facts`] [`Run::write_facts`] stored as `bytes`, or `None`
    /// when they do not read back.
    pub(super) fn read_facts(&self, bytes: &[u8]) -> Option<Facts> {
        let r = &mut Reader::new(bytes);
        let t = Tables::read(r, &self.pool, &self.paths, &self.syms)?;
        let callees = (0..r.count())
            .map(|_| Some((t.def(r.u32())?, t.list(r.u32())?)))
            .collect::<Option<Vec<(DefId, TyList)>>>()?;
        let equation = if r.u8() != 0 {
            let direct = get_writes(r);
            let calls = (0..r.count())
                .map(|_| {
                    Some(CallEffect {
                        instruction: r.u32(),
                        callee: get_callee(&t, r)?,
                        transfer: get_transfer(r)?,
                    })
                })
                .collect::<Option<_>>()?;
            Some(BodyEffects { direct, calls })
        } else {
            None
        };
        (r.ok() && r.at_end()).then_some(Facts { callees, equation })
    }

    /// Node `n`'s inlined body from its stored bytes `wire`, counted
    /// ([`crate::report::Counters::inlined_decoded`]).
    pub(super) fn decoded(&self, n: Node, wire: &CacheSection) -> Option<Body> {
        lock(&self.counters)
            .inlined_decoded
            .push(self.names().path(n.0));
        hd_tir::wire::read_body_named(wire, &self.pool, &self.paths, &self.syms).map(|(b, _)| b)
    }
}

#[cfg(test)]
mod shape_wire_tests {
    use super::*;

    #[test]
    fn cached_equations_preserve_independent_shape_bits() {
        for writes in [
            Writes::default(),
            Writes::parameter(0),
            Writes::parameter(0).elements(),
            Writes {
                shapes: 1 << 63,
                ..Writes::default()
            },
            Writes::handle(3),
            Writes::EXTERNAL,
            Writes {
                shapes: 0,
                ..Writes::EXTERNAL
            },
        ] {
            let mut encoded = Writer::default();
            put_writes(&mut encoded, writes);
            let mut reader = Reader::new(&encoded.bytes);
            assert_eq!(get_writes(&mut reader), writes);
            assert!(reader.ok() && reader.at_end());
        }
    }

    #[test]
    fn conditional_loans_keep_their_shape_effect_on_the_wire() -> Result<(), String> {
        let writes = Writes {
            shapes: 4,
            ..Writes::parameter(1).elements()
        };
        let mut encoded = Writer::default();
        put_transfer(&mut encoded, &Transfer::Any(writes));
        let mut reader = Reader::new(&encoded.bytes);
        let Some(Transfer::Any(decoded)) = get_transfer(&mut reader) else {
            return Err("a conditional loan must round-trip".to_owned());
        };
        assert_eq!(decoded, writes);
        assert!(reader.ok() && reader.at_end());
        Ok(())
    }

    #[test]
    fn element_loan_origins_round_trip() -> Result<(), String> {
        let mut encoded = Writer::default();
        put_transfer(&mut encoded, &Transfer::Arguments(vec![Origin::Elements]));
        let mut reader = Reader::new(&encoded.bytes);
        let Some(Transfer::Arguments(arguments)) = get_transfer(&mut reader) else {
            return Err("an element loan must round-trip".to_owned());
        };
        assert_eq!(arguments, [Origin::Elements]);
        assert!(reader.ok() && reader.at_end());
        Ok(())
    }
}
