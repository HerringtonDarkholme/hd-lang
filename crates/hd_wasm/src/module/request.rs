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

use hd_base::{Hash128, InstId, NotImplemented, Stage, StageResult};

use super::wire::{self, Out, Wire};
use super::{Edit, Emitted, Module, Object, Symbols};
use crate::{Input, Reads as _, emit};

/// The version of the form, which the linker checks.
const VERSION: u32 = 1;

/// The bits of an instance's flags word.
mod flags {
    pub const COLD: u32 = 1;
    pub const NEVER: u32 = 1 << 1;
    pub const RUNTIME: u32 = 1 << 2;
    pub const COLLECTOR: u32 = 1 << 3;
}

/// The request for `input`'s link, whose instances' `units` were made against
/// `m`'s facts. `failed` says where instance's unit that did not emit is.
pub(crate) fn encode(
    input: &Input<'_>,
    m: &mut Module,
    keys: Option<&crate::units::Keys<'_, '_>>,
    ported: Option<&dyn crate::ported::Emitter>,
    units: Vec<(InstId, Emitted<NotImplemented>)>,
    failed: impl Fn(InstId, NotImplemented) -> NotImplemented,
) -> StageResult<Vec<u8>> {
    let mut o = Out::linked();
    VERSION.put(&mut o);
    m.target.memory64().put(&mut o);
    input.optimized().put(&mut o);
    input.release().put(&mut o);
    m.threads.put(&mut o);
    (!m.release()).put(&mut o);
    m.open_world.put(&mut o);
    let lends = o.w.bytes.len();
    false.put(&mut o);

    // `address_globals` made the bindings' slots, the module's first data.
    let slots = (m.data.iter())
        .map(crate::static_data::Datum::as_slot)
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| bug("static data before its units"))?;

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
    let mut shims = emit::shim_units(input, m, keys, ported, None)?;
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
    slots.put(&mut o);
    let mut ready: Vec<Hash128> = m.ready.iter().copied().collect();
    ready.sort_unstable();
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
    (input.runtime.checked.map(|c| c.skipped_test)).put(&mut o);
    let sections = m.package_sections()?;
    o.w.bytes[lends] = u8::from(m.lends());
    o.w.len_of(&sections);
    for (name, bytes) in &sections {
        o.w.str(name);
        o.w.blob(bytes);
    }
    if m.data.len() != slots.len() {
        return Err(bug("an entry with static data of its own"));
    }
    if o.unstorable {
        return Err(bug("a part with no stored form"));
    }
    // The linker gives a type only its number.
    let mut out = Out::default();
    out.w.len_of(&o.tys);
    out.w.bytes.extend(o.w.bytes);
    Ok(out.w.bytes)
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
    if let Err(e) = unit.f {
        return Err(e);
    }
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
