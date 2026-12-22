//! A function's code encoded once, with the numbers only the link knows
//! left out: a Wasm object file's code with its relocations
//! (tool-conventions `Linking.md`), which wasm-ld copies and patches.
//!
//! The link encodes each body into an [`Object`] once. Identical-code
//! folding then compares objects, as lld's ICF compares a section's bytes
//! and its relocations, not the instructions again; and the code section
//! is each object's bytes with every relocation written at its place
//! ([`link`]). A relocation stands for a whole instruction, its opcode
//! included, since a session's static address is three instructions.

use super::{DataAddr, DescriptorKey, Func, GlobalId, Ins, SigId, Site, Sym, SymId, WasmVal as _};
use crate::op::Op as Instruction;
use crate::rt::Helper;
use hd_base::{NotImplemented, Stage, StageResult};

/// What the link writes at a relocation: the instruction whose immediate
/// is a function, global, type or table number, or a static address.
#[derive(Clone, Copy, Debug)]
pub(super) enum Kind {
    /// `call` or `return_call`, of a call or a lowered count.
    Call {
        to: SymId,
        count: bool,
        site: Site,
    },
    GlobalGet(GlobalId),
    GlobalSet(GlobalId),
    /// `i32.const` of a release glue's slot, plus the constant added to it.
    Glue {
        to: SymId,
        plus: u32,
    },
    /// `i32.const` of a function's slot, plus the constant added to it.
    TableSlot {
        to: SymId,
        plus: u32,
    },
    /// `i32.const` of a descriptor alias's slot, plus the constant added.
    Descriptor {
        to: SymId,
        key: DescriptorKey,
        plus: u32,
    },
    Static(DataAddr),
    Static64([DataAddr; 2]),
    /// `call_indirect` or `return_call_indirect` at its signature's type.
    Indirect {
        sig: SigId,
        site: Site,
    },
    VTable(usize),
}

/// A relocation: the instruction [`Kind`] says, at byte `at` of the
/// object's bytes.
#[derive(Clone, Copy, Debug)]
pub(super) struct Reloc {
    pub(super) at: u32,
    pub(super) kind: Kind,
}

/// One function's code: the locals and the instructions but the
/// relocated ones and the final `end`, as bytes, and where each
/// relocation goes; positions are offsets in `bytes`. What it records
/// at an instruction also holds how many relocations precede it: an
/// instruction right after a relocated one starts at that one's position.
#[derive(Default)]
pub(super) struct Object {
    pub(super) bytes: Vec<u8>,
    pub(super) relocs: Vec<Reloc>,
    /// Each call anchor that starts a row of the line table, as the body
    /// holds it, at its call's position.
    pub(super) rows: Vec<(Pos, u32)>,
    /// With origins tracked, each instruction's position and origin.
    pub(super) mapped: Vec<(Pos, Option<u32>)>,
    /// With origins tracked, each count operation, at its position, and
    /// the relocations before it.
    pub(super) counts: Vec<(u32, crate::views::CountOperation)>,
    /// The release glues the body's drain markers name; they write no
    /// code.
    pub(super) drains: Vec<SymId>,
}

/// A position in an object's bytes, and how many relocations precede it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Pos {
    pub(super) at: u32,
    pub(super) relocs: u32,
}

/// What encoding a body reads of the link besides the body: whether it
/// tracks origins, and for count operations the symbols and the runtimes.
pub(super) struct Cx<'a> {
    pub(super) track_origins: bool,
    pub(super) symbols: &'a super::Symbols,
    pub(super) runtime: &'a crate::Runtime,
    pub(super) original_runtime: &'a crate::Runtime,
}

/// Function `s`'s body `f` as an [`Object`]. Cost: one pass over the
/// body, each plain instruction encoded once.
pub(super) fn encode(s: SymId, f: &Func, cx: &Cx<'_>) -> StageResult<Object> {
    let mut o = Object::default();
    if f.raw.is_some() {
        return Ok(o);
    }
    let mut body = wasm_encoder::Function::new_with_locals_types(f.locals.iter().map(|v| v.wasm()));
    // A release helper delegates its caller's already-counted operation.
    // So do the drain and the collector's trace, which run a release
    // glue's work: its glue, or a mask's addresses in its place (§23.43).
    // Explicit internal ownership sites and other actions stay visible.
    let release_wrapper = cx.track_origins
        && match &*cx.symbols.get(s) {
            Sym::Helper(Helper::ReleaseDrain | Helper::CycleTrace) => true,
            h @ Sym::Helper(_) => {
                crate::views::helper_count_action(h) == Some(crate::views::CountAction::Release)
            }
            _ => false,
        };
    let mut count_sites = hd_base::HashSet::default();
    // Instructions already folded into an earlier one's constant.
    let mut folded = 0;
    for (position, i) in f.body.iter().enumerate() {
        if folded > 0 {
            folded -= 1;
            continue;
        }
        // ruled out: V8 and wasmtime refuse a module over 1 GiB, so an
        // offset in one of its bodies fits a `u32`.
        let at = u32::try_from(body.byte_len()).expect("offset");
        let pos = Pos {
            at,
            // ruled out: more relocations than bytes, which fit a `u32`.
            relocs: u32::try_from(o.relocs.len()).expect("relocations"),
        };
        if cx.track_origins {
            let origin = f.origins.as_ref().and_then(|o| o[position]);
            if !matches!(i, Ins::DrainGlue(_)) {
                o.mapped.push((pos, f.source_origin(origin)));
            }
            count(
                cx,
                f,
                *i,
                origin,
                pos,
                release_wrapper,
                &mut count_sites,
                &mut o,
            );
        }
        // A call at a new anchor starts a row.
        if let Some(a) = i.call_anchor()
            && o.rows.last().is_none_or(|&(_, last)| last != a)
        {
            o.rows.push((pos, a));
        }
        // A constant added to a slot, a descriptor's flags, folds into
        // the slot's constant.
        let mut plus = || match (f.body.get(position + 1), f.body.get(position + 2)) {
            (Some(Ins::Op(Instruction::I32Const(c))), Some(Ins::Op(Instruction::I32Add))) => {
                folded = 2;
                c.cast_unsigned()
            }
            _ => 0,
        };
        let kind = match *i {
            Ins::Op(op) => {
                match op.simd_bytes() {
                    Some(bytes) => body.raw(bytes),
                    None => body.instruction(&op.to_wasm(&f.labels)),
                };
                continue;
            }
            Ins::DrainGlue(g) => {
                o.drains.push(g);
                continue;
            }
            Ins::Static(a) => Kind::Static(a),
            Ins::Static64(words) => Kind::Static64(words),
            Ins::Call(to, site) => Kind::Call {
                to,
                count: false,
                site,
            },
            Ins::Count(c, site) => Kind::Call {
                to: c.to,
                count: true,
                site,
            },
            Ins::GlobalGet(g) => Kind::GlobalGet(g),
            Ins::GlobalSet(g) => Kind::GlobalSet(g),
            Ins::Glue(to) => Kind::Glue { to, plus: plus() },
            Ins::TableSlot(to) => Kind::TableSlot { to, plus: plus() },
            Ins::Descriptor(to, key) => Kind::Descriptor {
                to,
                key,
                plus: plus(),
            },
            Ins::CallIndirect(sig, site) => Kind::Indirect { sig, site },
            Ins::VTable(k) => Kind::VTable(k),
            Ins::LoadAll | Ins::SpillBase => {
                return Err(NotImplemented::bug(
                    Stage::Link,
                    "a frame save or load that its body did not expand",
                ));
            }
        };
        o.relocs.push(Reloc { at, kind });
    }
    crate::work::encoded(f.body.len());
    o.bytes = body.into_raw_body();
    Ok(o)
}

/// The count operation instruction `i` stands for, if any, at `at`.
#[allow(clippy::too_many_arguments)]
fn count(
    cx: &Cx<'_>,
    f: &Func,
    i: Ins,
    origin: Option<u32>,
    pos: Pos,
    release_wrapper: bool,
    sites: &mut hd_base::HashSet<u32>,
    o: &mut Object,
) {
    let note = origin.and_then(|o| f.count_origin(o));
    let action = match i {
        Ins::Call(s, _) => crate::views::count_action(&cx.symbols.get(s), cx.runtime)
            .or_else(|| crate::views::count_action(&cx.symbols.get(s), cx.original_runtime)),
        // A Wasmtime count fast path expands into a header store plus a
        // slow-path call: one source operation, of one count site, which
        // its store stands for.
        Ins::Op(_) if note.is_some_and(|n| n.inlined) => note.map(|n| n.action),
        _ => None,
    };
    let Some(action) = action else { return };
    if (release_wrapper && action == crate::views::CountAction::Release && note.is_none())
        || !note.is_none_or(|n| sites.insert(n.site))
    {
        return;
    }
    o.counts.push((
        pos.relocs,
        crate::views::CountOperation {
            offset: pos.at,
            origin: f.source_origin(origin),
            action,
            // No note: a call the source itself makes (`std.rt`'s own `free`).
            reason: note.map_or(hd_tir::own::Reason::Conservative("source call"), |n| {
                n.reason
            }),
            subject: note.map_or_else(
                || {
                    if action == crate::views::CountAction::Free {
                        "block".to_owned()
                    } else {
                        "counted reference".to_owned()
                    }
                },
                |n| n.subject.clone(),
            ),
        },
    ));
}

/// Where [`link`] puts what it writes: the body, and with origins, the
/// origin of each instruction a relocation writes but its first.
pub(super) struct Sink<'a> {
    pub(super) bytes: &'a mut Vec<u8>,
    pub(super) mapped: Option<(&'a mut Vec<crate::InstructionOrigin>, Option<u32>)>,
}

impl Sink<'_> {
    /// Writes `ops`, each but the first mapped to the relocated
    /// instruction's origin when `first_mapped`, as [`link`] maps the
    /// first already.
    pub(super) fn ops(
        &mut self,
        ops: impl IntoIterator<Item = wasm_encoder::Instruction<'static>>,
        first_mapped: bool,
    ) {
        use wasm_encoder::Encode as _;
        for (k, op) in ops.into_iter().enumerate() {
            if let Some((list, origin)) = &mut self.mapped
                && (k > 0 || !first_mapped)
            {
                list.push(crate::InstructionOrigin {
                    offset: offset(self.bytes.len()),
                    origin: *origin,
                });
            }
            op.encode(self.bytes);
        }
    }
}

/// A body's code from its object: its bytes with each relocation's
/// instruction from `write`, then `end`; with every position the object
/// records moved past what the relocations wrote before it. Gives the
/// body, its mapped origins, count operations and rows, in order.
/// Cost: one copy of the bytes and one call per relocation.
pub(super) fn link(
    o: &Object,
    track_origins: bool,
    origin_root: Option<u32>,
    mut write: impl FnMut(Kind, &mut Sink<'_>) -> StageResult<()>,
) -> StageResult<Linked> {
    let mut out = Linked {
        bytes: Vec::with_capacity(o.bytes.len() + 3 * o.relocs.len() + 1),
        ..Linked::default()
    };
    let (mut from, mut moved) = (0usize, 0u32);
    let (mut mapped, mut counts, mut rows) = (0, 0, 0);
    // What the object records before relocation `upto`, moved past what
    // the relocations before it wrote.
    let mut flush = |upto: u32, moved: u32, out: &mut Linked| {
        while let Some(&(p, origin)) = o.mapped.get(mapped).filter(|m| m.0.relocs <= upto) {
            out.mapped.push(crate::InstructionOrigin {
                offset: p.at + moved,
                origin,
            });
            mapped += 1;
        }
        while let Some((_, c)) = o.counts.get(counts).filter(|c| c.0 <= upto) {
            let mut c = c.clone();
            c.offset += moved;
            out.counts.push(c);
            counts += 1;
        }
        while let Some(&(p, a)) = o.rows.get(rows).filter(|r| r.0.relocs <= upto) {
            out.rows.push((p.at + moved, a));
            rows += 1;
        }
    };
    for (k, r) in o.relocs.iter().enumerate() {
        flush(offset(k), moved, &mut out);
        let at = r.at as usize;
        out.bytes.extend_from_slice(&o.bytes[from..at]);
        let before = out.bytes.len();
        let origin = out.mapped.last().map(|m| m.origin);
        let mut sink = Sink {
            bytes: &mut out.bytes,
            mapped: (track_origins).then_some((&mut out.mapped, origin.flatten())),
        };
        write(r.kind, &mut sink)?;
        moved += offset(out.bytes.len() - before);
        from = at;
    }
    flush(u32::MAX, moved, &mut out);
    out.bytes.extend_from_slice(&o.bytes[from..]);
    if track_origins {
        out.mapped.push(crate::InstructionOrigin {
            offset: offset(out.bytes.len()),
            origin: origin_root,
        });
    }
    out.bytes.push(0x0b);
    Ok(out)
}

/// What [`link`] gives.
#[derive(Default)]
pub(super) struct Linked {
    pub(super) bytes: Vec<u8>,
    pub(super) mapped: Vec<crate::InstructionOrigin>,
    pub(super) counts: Vec<crate::views::CountOperation>,
    /// Each row's offset and the anchor its call holds.
    pub(super) rows: Vec<(u32, u32)>,
}

fn offset(n: usize) -> u32 {
    // ruled out: V8 and wasmtime refuse a module over 1 GiB, so an offset
    // in one of its bodies fits a `u32`.
    u32::try_from(n).expect("offset")
}
