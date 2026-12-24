//! The constant-initialized bindings of a type made of several values
//! (`module.init.constant`, [`crate::module::Facts::init_values`]): the
//! start of their module cycle's first init stores each one's values,
//! which are constants and static addresses. A binding no code writes
//! then folds into its reads, as a scalar's does
//! ([`crate::module::Module::fold_init_constants`]), and its static data
//! is placed only if a read is left ([`crate::module::Module::binding_literal`]).
//!
//! A list's values are a room in static data whose count word is 0, as a
//! static object's is, so `free_room` leaves it alone and a push past it
//! moves the values to the heap. A boxed constant is an object in static
//! data whose count word is 0: no count changes it and nothing frees it,
//! as no count changes a static string. A written list's room is its own
//! data, which its code writes in place, as Rust's `.data` holds a
//! `static mut` array; in a program whose inits run again, a test
//! program, its start copies the values back from a pristine copy.

use hd_base::StageResult;
use hd_tir::ir::const_value::{BOX, FIELDS, LIST, SCALAR};
use hd_types::{Ty, TyData};

use super::Em;
use crate::layout::{LeafOps as _, mem as mem_of};
use crate::module::{DataAddr, Global, HEAP, Val};

/// One value of a constant: bits, a static address, or a binding
/// literal's address, which the link places only if a function still
/// pushes it.
#[derive(Clone, Copy)]
enum Part {
    Bits(u64),
    Addr(DataAddr),
    Pending(DataAddr),
}

/// The bytes before a room's or a static object's values: a count word of
/// 0, which marks static data, and a descriptor word.
const HEADER: u32 = 8;

fn bug(what: &str) -> hd_base::NotImplemented {
    hd_base::NotImplemented::bug(hd_base::Stage::Emit, what)
}

/// The next `n` words of `words`.
fn take<'w>(words: &mut &'w [u32], n: usize) -> StageResult<&'w [u32]> {
    let Some((head, rest)) = words.split_at_checked(n) else {
        return Err(bug("a constant value's words end early"));
    };
    *words = rest;
    Ok(head)
}

/// The next two words of `words` as one value's bits, low word first.
fn bits(words: &mut &[u32]) -> StageResult<u64> {
    let w = take(words, 2)?;
    Ok(u64::from(w[0]) | u64::from(w[1]) << 32)
}

impl Em<'_, '_, '_> {
    /// Stores, at the start of init instance `key`, the value of each
    /// constant-initialized binding of several values that it starts
    /// ([`crate::module::Facts::init_values`]): into its Wasm globals, or
    /// into its static slot when a reference refers to it.
    pub(super) fn init_values(&mut self, key: hd_base::Hash128) -> StageResult<()> {
        let Some(values) = self.m.init_values.get(&key).cloned() else {
            return Ok(());
        };
        for v in values {
            let mut words = v.words.as_slice();
            let mut copies = Vec::new();
            let parts = self.const_parts(v.ty, &mut words, v.written, v.reruns, &mut copies)?;
            // Values written in place start again from a pristine copy.
            for (room, pristine, len) in copies {
                self.f.static_addr(room);
                self.f.static_addr(pristine);
                self.f.addr_const(u64::from(len));
                self.f.push(crate::bulk::copy(HEAP, HEAP));
            }
            // A checked build's teardown releases what a written binding
            // then holds, as it does a stored binding's: a list grown off
            // its static values holds a room on the heap. An unwritten
            // one holds only static values, which no count changes, so
            // its teardown reads nothing and its data stays out when no
            // code reads it.
            if let Some(at) = self.m.addressed.get(&v.binding).copied() {
                let m = mem_of(self.pool(), self.env(), v.ty)?;
                for (leaf, &part) in m.leaves.iter().zip(&parts) {
                    self.f.address(at);
                    self.push_part(part, leaf.val);
                    self.f.op(leaf.store(0));
                }
                if v.written {
                    self.note_stored(v.binding, v.ty, Some((at, m.leaves)))?;
                }
            } else {
                if v.written {
                    self.note_stored(v.binding, v.ty, None)?;
                }
                let vals = self.vals(v.ty)?;
                for (k, (&val, &part)) in (0..=u32::MAX).zip(vals.iter().zip(&parts)) {
                    self.push_part(part, val);
                    self.f.global_set(Global::Storage(v.binding, k, val));
                }
            }
        }
        Ok(())
    }

    fn push_part(&mut self, part: Part, val: Val) {
        match part {
            Part::Bits(bits) if val == Val::I64 => {
                self.f.op(crate::op::Op::I64Const(bits.cast_signed()));
            }
            Part::Bits(bits) => self.f.i32(super::low_u32(bits).cast_signed()),
            Part::Addr(at) => self.f.static_addr(at),
            Part::Pending(at) => self.f.binding_static(at),
        }
    }

    /// The values of constant `words` of type `ty`, in the order of
    /// `ty`'s values ([`crate::layout::vals`]), which is its fields'
    /// declaration order. A list's room is a binding literal when
    /// `written` is false, else static data of its own, which `copies`
    /// gets with a pristine copy when the init `reruns`. Inside a boxed
    /// constant, whose record holds placed addresses only, `written` is
    /// `None`.
    fn const_parts(
        &mut self,
        ty: Ty,
        words: &mut &[u32],
        written: impl Into<Option<bool>>,
        reruns: bool,
        copies: &mut Vec<(DataAddr, DataAddr, u32)>,
    ) -> StageResult<Vec<Part>> {
        let written = written.into();
        let tag = take(words, 1)?[0];
        let input = self.input;
        let (pool, env) = (input.pool, input.env);
        Ok(match tag {
            SCALAR => vec![Part::Bits(bits(words)?)],
            LIST => {
                let n = take(words, 1)?[0];
                let Some((_, args)) = pool.adt(ty) else {
                    return Err(bug("a constant list of a type that is no List"));
                };
                let Some(&elem) = pool.list_items(args).first() else {
                    return Err(bug("a constant list without its item type"));
                };
                let em = mem_of(pool, env, elem)?;
                let room = if n == 0 {
                    // As `room` gives a zero-byte buffer: its alignment.
                    Part::Bits(u64::from(em.align))
                } else {
                    let [leaf] = em.leaves.as_slice() else {
                        return Err(bug("a constant list of values of several leaves"));
                    };
                    let mut bytes = vec![0; HEADER as usize];
                    for _ in 0..n {
                        let b = bits(words)?.to_le_bytes();
                        bytes.extend_from_slice(&b[..usize::from(leaf.bytes)]);
                        bytes.resize(bytes.len() + (em.size - u32::from(leaf.bytes)) as usize, 0);
                    }
                    match written {
                        Some(false) => Part::Pending(self.m.binding_literal(&bytes, HEADER)),
                        None => Part::Addr(self.m.static_bytes(&bytes, HEADER) + HEADER),
                        Some(true) => {
                            let at = self.m.static_room(&bytes, HEADER) + HEADER;
                            if reruns {
                                let values = &bytes[HEADER as usize..];
                                let pristine = self.m.static_bytes(values, em.align);
                                let len = u32::try_from(values.len())
                                    .map_err(|_| bug("a constant list past the heap"))?;
                                copies.push((at, pristine, len));
                            }
                            Part::Addr(at)
                        }
                    }
                };
                let len = Part::Bits(u64::from(n));
                let paths = crate::layout::value_paths(pool, env, ty);
                let mut parts = Vec::with_capacity(paths.len());
                for p in &paths {
                    parts.push(match p.as_str() {
                        "buffer.ptr" => room,
                        "buffer.capacity" | "len" => len,
                        _ => return Err(bug("a constant list of a List of other fields")),
                    });
                }
                parts
            }
            BOX => {
                let TyData::Ref { inner, .. } = pool.get(ty) else {
                    return Err(bug("a constant box of a type that is no reference"));
                };
                let pending = written.is_some();
                let parts = self.const_parts(inner, words, None, reruns, copies)?;
                let m = mem_of(pool, env, inner)?;
                let mut bytes = vec![0; (HEADER + m.size) as usize];
                let mut pointers = Vec::new();
                for (leaf, part) in m.leaves.iter().zip(parts) {
                    let at = HEADER + leaf.offset;
                    match part {
                        Part::Bits(b) => {
                            let n = usize::from(leaf.bytes);
                            bytes[at as usize..at as usize + n]
                                .copy_from_slice(&b.to_le_bytes()[..n]);
                        }
                        Part::Addr(a) => pointers.push((at, a)),
                        Part::Pending(_) => {
                            return Err(bug("a binding literal inside a static object"));
                        }
                    }
                }
                let align = m.align.max(HEADER);
                vec![if pending && pointers.is_empty() {
                    Part::Pending(self.m.binding_literal(&bytes, HEADER))
                } else {
                    Part::Addr(self.m.static_record(&bytes, align, &pointers) + HEADER)
                }]
            }
            FIELDS => {
                let n = take(words, 1)?[0];
                let mut parts = Vec::new();
                for f in 0..n {
                    let Some(ft) = crate::layout::field_ty(pool, env, ty, f) else {
                        return Err(bug("a constant struct of fewer fields"));
                    };
                    parts.extend(self.const_parts(ft, words, written, reruns, copies)?);
                }
                parts
            }
            _ => return Err(bug("a constant value of no known form")),
        })
    }
}
