//! What a link asks of the linker written in hd (#3384): every unit, the
//! program's vtables and entry, and what the link knows of its instances.
//! `Input` of `selfhost/src/link/input.hd` is the other half and says what
//! each part is.
//!
//! A unit crosses in its stored form ([`super::wire`]). One that names what
//! the module numbers (a handle's vtable, a recursive boundary codec) is
//! emitted again here, in order, against the module that numbers it.
//!
//! cost: O(the units' bytes and the vtables' slots).

use hd_base::{Hash128, InstId, NotImplemented, SliceSort as _, Stage, StageResult};

use super::wire::{self, Out, Wire};
use super::{
    DataAddr, DescriptorKey, Edit, Emitted, Global, Module, Object, Session, SessionFunction,
    SessionGlobal, Sym, Symbols, Val,
};
use crate::views::CountOperation;
use crate::{
    FunctionOrigins, Input, InstructionOrigin, MappedModule, Reads as _, StaticData, emit,
};
use hd_types::Ty;
use std::collections::BTreeMap;

/// The version of the form, which the linker checks.
const VERSION: u32 = 3;

/// The bits of an instance's flags word.
mod flags {
    pub const COLD: u32 = 1;
    pub const NEVER: u32 = 1 << 1;
    pub const RUNTIME: u32 = 1 << 2;
    pub const COLLECTOR: u32 = 1 << 3;
}

/// The link of one input of a REPL session: what its earlier modules define,
/// and the runtime's functions, which the first keeps for the later ones.
pub(crate) struct Epoch<'a> {
    pub(crate) previous: Option<&'a Session>,
    pub(crate) kept: Vec<Hash128>,
}

/// A link's request, and the types it names by number.
pub(crate) struct Request {
    pub(crate) bytes: Vec<u8>,
    pub(crate) tys: Vec<Ty>,
}

/// The request for `input`'s link, whose instances' `units` were made against
/// `m`'s facts. `tools` asks what each function holds. `failed` says where instance's unit that did not emit is.
pub(crate) fn encode(
    input: &Input<'_>,
    m: &mut Module,
    keys: Option<&crate::units::Keys<'_, '_>>,
    ported: Option<&dyn crate::ported::Emitter>,
    recorded: Option<emit::Recorded<'_>>,
    units: Vec<(InstId, Emitted<NotImplemented>)>,
    tools: bool,
    epoch: Option<Epoch<'_>>,
    failed: impl Fn(InstId, NotImplemented) -> NotImplemented,
) -> StageResult<Request> {
    let mut o = Out::linked();
    VERSION.put(&mut o);
    m.target.memory64().put(&mut o);
    input.optimized().put(&mut o);
    input.inline_counts().put(&mut o);
    input.double_add().put(&mut o);
    input.release().put(&mut o);
    m.threads.put(&mut o);
    (!m.release()).put(&mut o);
    m.open_world.put(&mut o);
    let lends = o.w.bytes.len();
    false.put(&mut o);
    tools.put(&mut o);

    // `address_globals` made them.
    let slots = m.slots.len();

    o.w.len_of(&units);
    for (id, unit) in units {
        let key = input.collected.table.key[id.idx()];
        let unit = in_order(m, unit, |m| emit::instance(input, m, id));
        let tables = tables(input, m, id, &unit).map_err(|e| failed(id, e))?;
        let bit = |on: bool, b: u32| if on { b } else { 0 };
        key.put(&mut o);
        ((input.data_rank)(input.collected.table.item[id.idx()]) as u8).put(&mut o);
        (bit(m.cold_insts.contains(&key), flags::COLD)
            | bit(m.never_insts.contains(&key), flags::NEVER)
            | bit(m.rt_insts.contains(&key), flags::RUNTIME)
            | bit(m.cycle_insts.contains(&key), flags::COLLECTOR))
        .put(&mut o);
        put_unit(m, unit, &mut o).map_err(|e| failed(id, e))?;
        tables.put(&mut o);
    }
    m.init_insts.put(&mut o);

    // The entry's vtables ask for count shims too, and a shim's unit for its
    // parts'. The entry's section follows what it makes here.
    let at = o.w.bytes.len();
    crate::rt::asked::put(input, m, &mut o)?;
    let asked = o.w.bytes.split_off(at);
    let mut shims = emit::shim_units(input, m, keys, ported, recorded)?;
    let mut made = 0u32;
    while let Some(request) = m.shim_queue.pop() {
        // ruled out: `shim_units` follows every request of every unit.
        let unit = emit::required(shims.remove(&request.4), "a requested count shim");
        let unit = in_order(m, unit, |m| emit::shim(input, m, &request));
        let width = unit.f.as_ref().map_or(0, |f| f.params.len());
        emit::shim_sym(input, &request, width).put(&mut o);
        put_unit(m, unit, &mut o)?;
        made += 1;
    }
    let shims = o.w.bytes.split_off(at);
    made.put(&mut o);
    o.w.bytes.extend(shims);
    m.slots.put(&mut o);
    let mut ready: Vec<Hash128> = m.ready.iter().copied().collect();
    ready.sort_stable();
    ready.put(&mut o);
    let const_inits: Vec<_> = (m.const_inits.iter())
        .map(|(&key, &(val, bits, reset))| (key, val, bits, reset))
        .collect();
    const_inits.put(&mut o);
    o.w.len_of(&m.vtables);
    for (methods, parents, drives) in &m.vtables {
        for (k, syms) in [methods, drives].into_iter().enumerate() {
            if k == 1 {
                parents.put(&mut o);
            }
            o.w.len_of(syms);
            for &id in syms {
                m.symbols.get(id).put(&mut o);
            }
        }
    }
    m.named_codecs.put(&mut o);
    o.w.bytes.extend(asked);
    labels(m, tools).put(&mut o);
    epoch.is_some().put(&mut o);
    if let Some(Epoch { previous, kept }) = epoch {
        previous.is_some().put(&mut o);
        if let Some(previous) = previous {
            previous.put(&mut o);
        }
        let bindings: BTreeMap<_, _> = m.binding_slots.iter().map(|(k, at)| (*k, *at)).collect();
        bindings.put(&mut o);
        kept.put(&mut o);
    }
    (input.runtime.report().filter(|_| audits(m)))
        .map(|r| r.count_audit)
        .map(|h| {
            [
                h.mark,
                h.generated,
                h.observe,
                h.header,
                h.escape,
                h.escape_range,
            ]
        })
        .put(&mut o);
    (input.runtime.checked.map(|c| c.skipped_test)).put(&mut o);
    let sections = m.package_sections()?;
    o.w.bytes[lends] = u8::from(m.lends());
    o.w.len_of(&sections);
    for (name, bytes) in &sections {
        o.w.str(name);
        o.w.blob(bytes);
    }
    if m.slots.len() != slots {
        return Err(bug("a slot of no binding"));
    }
    if o.unstorable {
        return Err(bug("a part with no stored form"));
    }
    // The linker gives a type only its number.
    let mut out = Out::default();
    out.w.len_of(&o.tys);
    out.w.bytes.extend(o.w.bytes);
    Ok(Request {
        bytes: out.w.bytes,
        tys: o.tys,
    })
}

/// Whether the link audits its counts: not one of a session or a fixture.
#[cfg(feature = "checked-report")]
fn audits(m: &Module) -> bool {
    m.count_audit
}

#[cfg(not(feature = "checked-report"))]
const fn audits(_: &Module) -> bool {
    false
}

/// For a tool, what the link's preparation named: the static slots of
/// bindings, and the bindings.
fn labels(m: &Module, tools: bool) -> (Labels, BTreeMap<Hash128, String>) {
    if !tools {
        return Default::default();
    }
    let named = |(at, data): (&DataAddr, &StaticData)| match data {
        StaticData::Named(name) => Some((*at, name.clone())),
        _ => None,
    };
    let labels: BTreeMap<_, _> = m.static_labels.iter().filter_map(named).collect();
    let storage = (m.storage_names.iter())
        .map(|(k, name)| (*k, name.clone()))
        .collect();
    (labels.into_iter().collect(), storage)
}

type Labels = Vec<(DataAddr, String)>;

/// The module of the linker's `answer` (`selfhost/src/link/answer.hd`): with
/// what each function holds, when the request asked (`tools`), and what a
/// session's module adds to it.
pub(crate) fn decode(
    answer: Vec<u8>,
    tys: &[Ty],
    tools: bool,
    session: Option<&mut Session>,
) -> StageResult<MappedModule> {
    if !tools && session.is_none() {
        return Ok(MappedModule {
            wasm: answer,
            functions: Vec::new(),
        });
    }
    let read = || {
        let (len, rest) = answer.split_first_chunk::<4>()?;
        let len = usize::try_from(u32::from_le_bytes(*len)).ok()?;
        let (wasm, rest) = rest.split_at_checked(len)?;
        let mut i = wire::In::linked(rest, tys);
        let functions = Vec::<FunctionOrigins>::get(&mut i)?;
        let added = Option::<Session>::get(&mut i)?;
        if let Some(session) = session {
            session.add(added?);
        }
        Some(MappedModule {
            wasm: wasm.to_vec(),
            functions,
        })
    };
    read().ok_or_else(|| bug("an answer of another form"))
}

impl Session {
    /// Takes what the session's next module defines.
    fn add(&mut self, next: Session) {
        self.modules = next.modules;
        self.table_len = next.table_len;
        self.functions.extend(next.functions);
        self.globals.extend(next.globals);
        self.table_slots.extend(next.table_slots);
        self.descriptor_slots.extend(next.descriptor_slots);
        #[cfg(feature = "checked-report")]
        for ((_, key), slot) in &self.descriptor_slots {
            let row = (slot + 1, key.kind);
            if !self.descriptors.contains(&row) {
                self.descriptors.push(row);
            }
        }
    }
}

/// A map's length, as a list's.
fn count(n: usize) -> u32 {
    // ruled out: a session defines less than 2^32 functions.
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// What its modules define; what its inputs ran is the driver's alone.
impl Wire for Session {
    fn put(&self, o: &mut Out) {
        self.modules.put(o);
        self.table_len.put(o);
        count(self.functions.len()).put(o);
        for (sym, f) in &self.functions {
            sym.put(o);
            f.module.put(o);
            f.name.put(o);
            f.params.put(o);
            f.results.put(o);
        }
        count(self.globals.len()).put(o);
        for (global, g) in &self.globals {
            global.put(o);
            g.module.put(o);
            g.name.put(o);
        }
        self.table_slots.put(o);
        count(self.descriptor_slots.len()).put(o);
        for ((sym, key), slot) in &self.descriptor_slots {
            sym.put(o);
            key.kind.put(o);
            slot.put(o);
        }
    }
    fn get(i: &mut wire::In<'_>) -> Option<Self> {
        type Function = (Sym, u32, String, Vec<Val>, Vec<Val>);
        let modules = Wire::get(i)?;
        let table_len = Wire::get(i)?;
        let functions = Vec::<Function>::get(i)?
            .into_iter()
            .map(|(sym, module, name, params, results)| {
                let of = SessionFunction {
                    module,
                    name,
                    params,
                    results,
                };
                (sym, of)
            })
            .collect();
        let globals = Vec::<(Global, u32, String)>::get(i)?
            .into_iter()
            .map(|(global, module, name)| (global, SessionGlobal { module, name }))
            .collect();
        let table_slots = Vec::<(Sym, u32)>::get(i)?.into_iter().collect();
        let descriptor_slots = Vec::<(Sym, u8, u32)>::get(i)?
            .into_iter()
            .map(|(sym, kind, slot)| ((sym, DescriptorKey { kind }), slot))
            .collect();
        Some(Session {
            functions,
            globals,
            table_slots,
            descriptor_slots,
            modules,
            table_len,
            ..Session::default()
        })
    }
}

/// Reads fields in order.
macro_rules! read_fields {
    ($t:ident { $($f:ident),+ $(,)? }) => {
        impl Wire for $t {
            // Only the linker writes one.
            fn put(&self, o: &mut Out) {
                o.unstorable = true;
            }
            fn get(i: &mut wire::In<'_>) -> Option<Self> {
                Some($t { $($f: Wire::get(i)?),+ })
            }
        }
    };
}

read_fields!(FunctionOrigins {
    index,
    name,
    item,
    type_args,
    before_opt,
    counts,
    instructions,
    locals,
    statics,
    globals,
});
read_fields!(CountOperation {
    offset,
    origin,
    action,
    subject,
    reason,
});
read_fields!(InstructionOrigin { offset, origin });

impl Wire for StaticData {
    fn put(&self, o: &mut Out) {
        o.unstorable = true;
    }
    fn get(i: &mut wire::In<'_>) -> Option<Self> {
        Some(match u8::get(i)? {
            0 => StaticData::Bytes(Wire::get(i)?),
            1 => StaticData::Named(Wire::get(i)?),
            2 => StaticData::VTable(Wire::get(i)?),
            _ => return None,
        })
    }
}

fn bug(what: &str) -> NotImplemented {
    NotImplemented::bug(Stage::Link, format!("the link's request: {what}"))
}

/// `unit`, or, when its emission reads what the module numbers in order, what
/// `emit` makes of it now.
fn in_order(
    m: &mut Module,
    unit: Emitted<NotImplemented>,
    emit: impl FnOnce(&mut Module) -> StageResult<super::Func>,
) -> Emitted<NotImplemented> {
    if !unit.unit.serial {
        return unit;
    }
    m.body_fact = unit.cell;
    let module = std::mem::replace(&mut m.symbols, Symbols::unit());
    let f = emit(m);
    let mut unit = std::mem::take(&mut m.unit);
    unit.serial = false;
    Emitted {
        symbols: std::mem::replace(&mut m.symbols, module),
        unit,
        f,
        cell: None,
    }
}

/// The numbers of the vtables that instance `id`'s `unit` asks for, made in
/// `m`.
fn tables(
    input: &Input<'_>,
    m: &mut Module,
    id: InstId,
    unit: &Emitted<NotImplemented>,
) -> StageResult<Vec<usize>> {
    let mut tables = Vec::new();
    for object in &unit.unit.objects {
        if let Object::Table(ask) = object {
            tables.push(emit::dyn_value::trait_table(input, m, id, *ask)?);
        }
    }
    Ok(tables)
}

/// Writes `unit`, and gives `m` what the module holds once: its shims, and
/// the package interfaces it names.
fn put_unit(m: &mut Module, mut unit: Emitted<NotImplemented>, o: &mut Out) -> StageResult<()> {
    unit.f = Ok(unit.f?);
    let edits = std::mem::take(&mut unit.unit.edits);
    for edit in edits {
        match edit {
            Edit::PackageInterface(_) | Edit::CTable(_) => m.edit(edit),
            _ => unit.unit.edits.push(edit),
        }
    }
    for request in &unit.unit.shim_queue {
        m.queue_shim(*request);
    }
    let mut own = Out::linked();
    wire::put(&unit, &mut own);
    if own.unstorable {
        return Err(bug("a unit with no stored form"));
    }
    o.w.blob(&own.w.bytes);
    o.w.len_of(&own.tys);
    for t in own.tys {
        t.put(o);
    }
    Ok(())
}
