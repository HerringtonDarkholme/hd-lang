//! Package host imports on `native` (`cli.host.package.native-*`): the
//! module's contract indexed once at load, the native preflight that
//! resolves an embedder's registrations by nominal identity and checks the
//! root manifest's consent before linking, and the linked root methods
//! that call them.
//!
//! Cost. Load decodes the contract and indexes every import it describes
//! (`hd_host_abi::schema::Imports`): one pass over its methods. Preflight builds one identity map and one
//! trait-path map over the registrations, decodes the companion's contract
//! once and indexes it by module, then visits each contract interface once,
//! probing the consent index once per source path: linear in the
//! registrations plus the two contracts, times a log of the grant's keys.
//! Linking probes the index once per module import. A call costs its
//! argument and result bytes. A pending call adds one insert into the
//! reactor's operation map at `.start`, one queue push at its completion,
//! one map probe when the reactor takes that push, and one removal at
//! `.finish` or abort: nothing scans the pending calls. A returned handle
//! costs one insert into the instance's handle registry, and each method
//! call or release on it one slot probe (`native::handles`): nothing scans
//! the handles.

use std::any::Any;

use hd_base::{HashMap, HashSet};
use hd_engine::Linker;
use hd_host_abi::schema::{Contract, Imports, Interface, Part, Value};
use hd_run::{Consent, StartError};

use super::boundary::{self, Data, Delivery, Form, Len, Parks, Region};
use super::reply::{bytes, handle, int_arg, int_val, usize_arg};
use super::{Host, Stop};
use crate::native::c::{CTable, Library, Provider};
use crate::native::c_trampoline::{CType, Sig, Trampoline};
use crate::native::{Answer, Bindings, Dispatch, Failure, HostError, Unregistered};
use hd_host_abi::c::{Num, Param, Ret, Table};
use std::sync::Arc;

/// A module's package host contract and the imports it describes, with
/// the C table of each C-bound root interface (`hd_host_abi::c`).
pub(crate) struct Package {
    contract: Contract,
    imports: Imports,
    /// Per contract interface, its C table and each method's slot by name,
    /// or `None` for an interface that no C provider serves.
    c: Vec<Option<CInterface>>,
    /// Each C-bound handle trait's interface, by trait name, which a C
    /// method's handle result names (`Ret::Handle`).
    c_handles: HashMap<String, usize>,
}

/// A C-bound root interface's table, and each method's slot index and row
/// by method name, indexed once.
pub(crate) struct CInterface {
    table: Table,
    slots: HashMap<String, (usize, usize)>,
}

impl Package {
    /// Cost: one pass over the contract's methods and the tables' methods.
    pub(crate) fn new(contract: Contract, c_tables: Vec<Table>) -> Self {
        let imports = Imports::new(&contract);
        let mut by_module: HashMap<String, Table> = c_tables
            .into_iter()
            .map(|t| (t.module.clone(), t))
            .collect();
        let c = contract
            .interfaces
            .iter()
            .map(|i| {
                let table = by_module.remove(&i.module)?;
                let mut slots = HashMap::default();
                let mut at = 0;
                for (row, m) in table.methods.iter().enumerate() {
                    slots.insert(m.name.clone(), (at, row));
                    at += 1 + usize::from(m.suspends);
                }
                Some(CInterface { table, slots })
            })
            .collect::<Vec<_>>();
        let c_handles = c
            .iter()
            .enumerate()
            .filter_map(|(n, i)| {
                let i = i.as_ref().filter(|i| i.table.handle)?;
                Some((i.table.trait_name.clone(), n))
            })
            .collect();
        Self {
            contract,
            imports,
            c,
            c_handles,
        }
    }

    /// Interface `index`'s C table, when a C provider serves it.
    fn c_interface(&self, index: usize) -> Option<&CInterface> {
        self.c.get(index).and_then(Option::as_ref)
    }

    /// Whether any root interface is served by a C provider.
    pub(crate) fn has_c(&self) -> bool {
        self.c.iter().any(Option::is_some)
    }

    /// Whether the contract describes the import `module` `name`.
    pub(crate) fn describes(&self, module: &str, name: &str) -> bool {
        self.imports.describes(module, name)
    }

    /// The first root interface no C provider serves, the one a refusal
    /// names when no embedder registered a provider.
    /// The contract this module's package host imports describe.
    pub(crate) fn contract(&self) -> &Contract {
        &self.contract
    }

    fn first_root(&self) -> Option<&Interface> {
        self.contract
            .interfaces
            .iter()
            .enumerate()
            .find(|(n, i)| !i.handle && self.c_interface(*n).is_none())
            .map(|(_, i)| i)
    }
}

/// One linked root provider. The instance holds one slot per contract
/// interface, at its index; a handle trait's slot is empty, since each
/// handle carries its own trait object and dispatch.
pub(crate) struct Native {
    provider: Box<dyn Any>,
    dispatch: Dispatch,
}

/// What a failed call of the method `label` does to the program.
fn stop(failure: Failure, label: &str) -> Stop {
    match failure {
        Failure::Ended(status) => Stop::Ended(status),
        failure => Stop::Contract(failure.message(label)),
    }
}

fn refused(message: String) -> StartError {
    StartError::Refused(message)
}

/// Resolves `bindings` against the module's contract before anything is
/// linked or the guest starts, and returns the providers in contract
/// interface order. With no registry, a module requiring a root trait is
/// refused (`cli.host.package.native-cli-binds-c`). A registered provider runs
/// only when `consent`, the root manifest's, grants its trait
/// (`native-two-keys`): registration grants the guest nothing.
pub(crate) fn preflight(
    package: Option<&Package>,
    bindings: Option<Bindings>,
    consent: &Consent,
) -> Result<Vec<Option<Native>>, StartError> {
    let Some(bindings) = bindings else {
        return match package.and_then(Package::first_root) {
            Some(root) => Err(refused(
                Unregistered::new(&root.identity.to_string()).to_string(),
            )),
            None => Ok(package.map_or_else(Vec::new, |p| {
                p.contract.interfaces.iter().map(|_| None).collect()
            })),
        };
    };
    let companion = bindings.contract();
    let mut registrations: Vec<_> = bindings
        .into_registrations()
        .into_iter()
        .map(Some)
        .collect();
    // One map by nominal identity (`cli.host.package.duplicate`), and one
    // by trait path, which only names the registered identity when the
    // required one is missing (`native-mismatch`).
    let mut by_identity: HashMap<&'static str, usize> = HashMap::default();
    let mut by_trait: HashMap<&'static str, &'static str> = HashMap::default();
    for (n, r) in registrations.iter().flatten().enumerate() {
        if by_identity.insert(r.identity, n).is_some() {
            return Err(refused(format!(
                "duplicate native provider registrations for package host trait {:?}",
                r.identity
            )));
        }
        let trait_path = r.identity.rsplit_once('/').map_or(r.identity, |(_, t)| t);
        by_trait.entry(trait_path).or_insert(r.identity);
    }
    let interfaces = package.map_or(&[][..], |p| &p.contract.interfaces[..]);
    let mut natives = Vec::with_capacity(interfaces.len());
    // The companion's contract, by module, once, with each interface's
    // index: the companion names a handle trait by that index.
    let generated: HashMap<String, (usize, Interface)> = if interfaces.is_empty() {
        HashMap::default()
    } else {
        Contract::decode(companion)
            .map_err(|why| refused(format!("invalid native provider contract: {why}")))?
            .interfaces
            .into_iter()
            .enumerate()
            .map(|(n, i)| (i.module.clone(), (n, i)))
            .collect()
    };
    let differs = |name: &str| {
        refused(format!(
            "native provider for package host trait {name:?} was generated from a different contract"
        ))
    };
    for (index, interface) in interfaces.iter().enumerate() {
        let name = interface.identity.to_string();
        // A C provider serves it (`c_preflight`); no registration does.
        if package.is_some_and(|p| p.c_interface(index).is_some()) {
            natives.push(None);
            continue;
        }
        if interface.handle {
            // A handle trait has no registration: a result's handle brings
            // its trait object and the companion's dispatch, which names
            // the trait by its index, so the index must mean this trait.
            if !generated
                .get(&interface.module)
                .is_some_and(|(n, i)| *n == index && i == interface)
            {
                return Err(differs(&name));
            }
            natives.push(None);
            continue;
        }
        let Some(&n) = by_identity.get(name.as_str()) else {
            return Err(refused(
                match by_trait.get(interface.identity.trait_path.as_str()) {
                    Some(registered) => format!(
                        "native provider for package host trait {name:?} is registered as {registered:?}"
                    ),
                    None => Unregistered::new(&name).to_string(),
                },
            ));
        };
        let Some(registration) = registrations[n].take() else {
            unreachable!("ruled out: contract identities are unique (Contract::validate)")
        };
        // The second key, in the same visit: the app's own decision, which
        // no registration and no `--cap` flag replaces
        // (`manifest-consent`, `consent-preflight`).
        consent
            .package(interface)
            .map_err(|why| refused(why.message(interface)))?;
        // The companion's interface of the registered module: the same
        // methods in the same order, so a method index means one method.
        if generated.get(registration.module).map(|(_, i)| i) != Some(interface) {
            return Err(differs(&name));
        }
        natives.push(Some(Native {
            provider: registration.provider,
            dispatch: registration.dispatch,
        }));
    }
    if let Some(r) = registrations.iter().flatten().next() {
        return Err(refused(format!(
            "native provider for package host trait {:?} names no trait this module requires",
            r.identity
        )));
    }
    Ok(natives)
}

/// Opens and creates the C provider of each C-bound root interface from
/// `libraries` before anything is linked or the guest starts, in contract
/// interface order (`cli.host.c.entry`, `cli.host.c.check`,
/// `cli.host.c.create`). A provider runs only with the app manifest's
/// consent to its trait (`native-two-keys`). Each method must have a slot
/// the library filled, and a suspending one its abort slot too, and each
/// slot's C signature gets its trampoline. Every check comes before any
/// `create` runs.
///
/// Cost: one library open, one symbol probe and one `create` per C-bound
/// root, and one slot probe per called method.
pub(crate) fn c_preflight<'a>(
    package: Option<&'a Package>,
    libraries: &'a [Library],
    consent: &Consent,
) -> Result<CBound, StartError> {
    let Some(package) = package.filter(|p| p.has_c()) else {
        return Ok(CBound::default());
    };
    let by_module: HashMap<&str, &Library> =
        libraries.iter().map(|l| (l.module.as_str(), l)).collect();
    let interfaces = &package.contract.interfaces;
    let mut bound = CBound {
        providers: (0..interfaces.len()).map(|_| None).collect(),
        handles: (0..interfaces.len()).map(|_| None).collect(),
    };
    // Each opened library, and the handle traits to check, each with the
    // library of the trait that returns it, which it shares (decision 1).
    let mut opened: HashMap<&std::path::Path, std::mem::ManuallyDrop<libloading::Library>> =
        HashMap::default();
    let mut todo: Vec<(usize, &Library)> = Vec::new();
    // Each queued handle trait's library, and each library's entry names
    // taken so far: a conflict the check could not see, as between two
    // modules, refuses the run (`cli.host.c.handle-library`,
    // `cli.host.c.handle-entry`).
    let mut queued: HashMap<usize, &Library> = HashMap::default();
    let mut entries: HashMap<(&std::path::Path, &str), String> = HashMap::default();
    let check_slots = |index: usize, table: &CTable, library: &Library, name: &str| {
        let interface = &interfaces[index];
        let Some(c) = package.c_interface(index) else {
            return Ok(());
        };
        // Each called method's slot, and a suspending one's abort slot
        // after it (`cli.host.c.slot`, `cli.host.c.abort-slot`): the
        // contract lists only the methods the module calls.
        for m in &interface.methods {
            let slot = c.slots.get(&m.name).map(|&(slot, _)| slot);
            let empty = |at: Option<usize>| at.and_then(|at| table.slot(at)).is_none();
            let what = if empty(slot) {
                "slot"
            } else if m.suspends && empty(slot.map(|slot| slot + 1)) {
                "abort slot"
            } else {
                continue;
            };
            return Err(refused(format!(
                "the C provider `{}` of package `{}` leaves the {what} of {name:?}'s method `{}` empty",
                library.name, library.package, m.member
            )));
        }
        // Each called slot's trampoline, and the abort slots' one, now: a
        // host Cranelift cannot target, or a failed compile, refuses the
        // run before any `create`. Linking finds them in the cache.
        let mut suspends = false;
        for m in &interface.methods {
            let Some(&(_, row)) = c.slots.get(&m.name) else {
                continue;
            };
            let row = &c.table.methods[row];
            suspends |= row.suspends;
            Trampoline::of(&c_sig(row)).map_err(|why| refused(format!("{name:?}: {why}")))?;
        }
        if suspends {
            Trampoline::of(&abort_sig()).map_err(|why| refused(format!("{name:?}: {why}")))?;
        }
        Ok(())
    };
    let mut load_table = |index: usize,
                          c: &'a CInterface,
                          lib: &libloading::Library,
                          library: &'a Library,
                          name: &str,
                          todo: &mut Vec<(usize, &'a Library)>|
     -> Result<Arc<CTable>, StartError> {
        claim(&mut entries, library, &c.table.trait_name, name)?;
        let table = crate::native::c::table(lib, library, name, &c.table).map_err(refused)?;
        check_slots(index, &table, library, name)?;
        for m in &c.table.methods {
            if let Ret::Handle(handle) = &m.result
                && let Some(&h) = package.c_handles.get(handle)
            {
                queue(&mut queued, todo, h, library, &interfaces[h])?;
            }
        }
        Ok(table)
    };
    // Roots first, in contract order, then their handle traits; every
    // check and refusal comes before any `create` runs.
    let mut checked = Vec::new();
    for (index, interface) in interfaces.iter().enumerate() {
        let Some(c) = package.c_interface(index).filter(|_| !interface.handle) else {
            continue;
        };
        let name = interface.identity.to_string();
        consent
            .package(interface)
            .map_err(|why| refused(why.message(interface)))?;
        let library = *by_module.get(interface.module.as_str()).ok_or_else(|| {
            refused(format!(
                "no C provider library was selected for package host trait {name:?}"
            ))
        })?;
        let path = library.path.as_path();
        if !opened.contains_key(path) {
            let lib = crate::native::c::load(library, &name).map_err(refused)?;
            opened.insert(path, lib);
        }
        let table = load_table(index, c, &opened[path], library, &name, &mut todo)?;
        checked.push((index, table, library, name));
    }
    // Then each handle trait a checked trait returns, once, over a
    // worklist: one visit per handle trait and per method that returns one.
    // A handle trait no C-bound trait returns gets no table.
    while let Some((index, library)) = todo.pop() {
        let Some(c) = package.c_interface(index) else {
            continue;
        };
        let name = interfaces[index].identity.to_string();
        let Some(lib) = opened.get(library.path.as_path()) else {
            unreachable!("ruled out: a handle trait's library opened with its root")
        };
        bound.handles[index] = Some(load_table(index, c, lib, library, &name, &mut todo)?);
    }
    // Every table checked: each root's provider is created
    // (`cli.host.c.create`).
    for (index, table, library, name) in checked {
        bound.providers[index] =
            Some(crate::native::c::create(table, library, &name).map_err(refused)?);
    }
    Ok(bound)
}

/// Takes `library`'s entry name `trait_name` for the trait `label`, or
/// refuses the run when another C-bound trait took it
/// (`cli.host.c.handle-entry`).
fn claim<'a>(
    entries: &mut HashMap<(&'a std::path::Path, &'a str), String>,
    library: &'a Library,
    trait_name: &'a str,
    label: &str,
) -> Result<(), StartError> {
    if let Some(other) = entries.insert((library.path.as_path(), trait_name), label.to_owned()) {
        return Err(refused(format!(
            "{label:?} and {other:?} would both take the entry symbol `{}_{trait_name}` of the C provider `{}` of package `{}`",
            library.name, library.name, library.package
        )));
    }
    Ok(())
}

/// Queues the handle interface `h` with the library of the trait that
/// returns it, once, or refuses the run when traits of two libraries
/// return it (`cli.host.c.handle-library`).
fn queue<'a>(
    queued: &mut HashMap<usize, &'a Library>,
    todo: &mut Vec<(usize, &'a Library)>,
    h: usize,
    library: &'a Library,
    handle: &Interface,
) -> Result<(), StartError> {
    match queued.get(&h) {
        Some(other) if other.path != library.path => Err(refused(format!(
            "the handle trait {:?} is returned by C providers of two libraries, `{}` and `{}`",
            handle.identity.to_string(),
            other.name,
            library.name
        ))),
        Some(_) => Ok(()),
        None => {
            queued.insert(h, library);
            todo.push((h, library));
            Ok(())
        }
    }
}

/// The C providers of an instance's C-bound root interfaces and the checked
/// tables of its C-bound handle interfaces, by contract interface.
#[derive(Default)]
pub(crate) struct CBound {
    pub(crate) providers: Vec<Option<Provider>>,
    pub(crate) handles: Vec<Option<Arc<CTable>>>,
}

/// The C type of the number `n`.
fn c_num(n: Num) -> CType {
    match n {
        Num::I8 => CType::I8,
        Num::I16 => CType::I16,
        Num::I32 => CType::I32,
        Num::I64 => CType::I64,
        Num::U8 => CType::U8,
        Num::U16 => CType::U16,
        Num::U32 => CType::U32,
        Num::U64 => CType::U64,
        Num::Usize => CType::Ptr,
        Num::F32 => CType::F32,
        Num::F64 => CType::F64,
    }
}

/// A slot's C signature, `self` first, then a suspending slot's token, as
/// its row of the C value table passes them
/// (`module.host.package.c-references`). A suspending slot returns nothing.
fn c_sig(row: &hd_host_abi::c::Method) -> Sig {
    let mut params = vec![CType::Ptr];
    if row.suspends {
        params.push(CType::Ptr);
    }
    for (_, p) in &row.params {
        match *p {
            Param::Bool => params.push(CType::Bool),
            Param::Num(n) => params.push(c_num(n)),
            Param::Ref { .. } => params.push(CType::Ptr),
            Param::List { .. } | Param::Str => params.extend([CType::Ptr, CType::Ptr]),
        }
    }
    let result = match &row.result {
        _ if row.suspends => None,
        Ret::Void => None,
        Ret::Bool => Some(CType::Bool),
        Ret::Num(n) => Some(c_num(*n)),
        Ret::Handle(_) => Some(CType::Ptr),
        // ruled out: module.host.package.c-types gives a method that
        // returns at once no bytes or `Result` row.
        Ret::Bytes | Ret::Result(_) => None,
    };
    Sig { params, result }
}

/// The signature of every abort slot, `(self, token, completed)`.
fn abort_sig() -> Sig {
    Sig {
        params: vec![CType::Ptr, CType::Ptr, CType::Bool],
        result: None,
    }
}

/// The guest heap's base address and size, which a C call's pointer
/// arguments are offsets into.
fn heap(caller: &mut hd_engine::Caller<'_, Host>) -> Result<(usize, usize), Stop> {
    match caller.data().c_heap.clone() {
        Some(hd_engine::Extern::Memory(memory)) => Ok((
            memory.data_ptr(&*caller) as usize,
            memory.data_size(&*caller),
        )),
        Some(hd_engine::Extern::SharedMemory(memory)) => {
            let data = memory.data();
            Ok((data.as_ptr() as usize, data.len()))
        }
        _ => Err(Stop::Contract(
            "a C provider's call needs the guest heap, which the module does not export".into(),
        )),
    }
}

/// How lent reference addresses in [`borrow`] map to host pointers.
#[derive(Clone, Copy, Debug)]
pub(crate) enum BorrowSpace {
    /// Linear-memory Wasm heap: `at` is an offset into `[base, base + size)`.
    Linear { base: usize, size: usize },
    /// Direct 64-bit process pointers: `at` is already a virtual address.
    Native,
}

/// Validates and translates a C reference/list/string pointer argument `at`
/// spanning `bytes` bytes with required alignment `align`:
/// - In linear mode (`Some((base, size))`): checks alignment and
///   `at + bytes <= size`, returning `base + at`.
/// - In native mode (`None`): checks alignment, non-null when `bytes > 0`,
///   and `at.checked_add(bytes)`, returning `at` directly.
pub(crate) fn place_c_ptr(
    linear_heap: Option<(usize, usize)>,
    at: u64,
    bytes: u64,
    align: u8,
    fail: impl FnOnce(&str) -> Stop,
) -> Result<u64, Stop> {
    if !at.is_multiple_of(u64::from(align)) {
        return Err(Stop::Contract(
            crate::native::wire::fail("misaligned C pointer argument").0,
        ));
    }
    if let Some((base, size)) = linear_heap {
        at.checked_add(bytes)
            .filter(|end| *end <= size as u64)
            .map(|_| base as u64 + at)
            .ok_or_else(|| fail("a pointer argument leaves the guest heap"))
    } else {
        if bytes > 0 && at == 0 {
            return Err(fail("a pointer argument is null"));
        }
        at.checked_add(bytes)
            .map(|_| at)
            .ok_or_else(|| fail("a pointer argument overflows the address space"))
    }
}

/// Validates and translates a C pointer argument in native-pointer mode
/// (`GuestMemory::Native`): checks alignment, non-null when `bytes > 0`, and
/// `at.checked_add(bytes)`, returning `at` directly with no `c_heap` lookup.
#[cfg(feature = "testing")]
pub fn place_c_ptr_native(at: u64, bytes: u64, align: u8) -> Result<u64, Stop> {
    place_c_ptr(None, at, bytes, align, |why| Stop::Contract(why.into()))
}

/// Borrows lent reference regions directly from 64-bit native pointers
/// (`GuestMemory::Native`), enforcing non-null (when `len > 0`), overflow
/// checks, and the O(k log k) `&mut` non-overlap check.
#[cfg(feature = "testing")]
pub fn borrow_native<'a>(
    params: &[hd_engine::Val],
    regions: &[Region],
) -> Result<crate::native::Borrowed<'a>, &'static str> {
    borrow(BorrowSpace::Native, params, regions)
}

/// The spans a native call lends its provider from `regions`
/// (`module.host.package.native-references`), validated according to `space`.
/// A `&mut` span overlaps no other: hd's references never lend one place twice
/// when one is mutable, and a module that does broke its contract.
///
/// Cost: O(k log k) for k lent references, for the overlap check.
#[allow(unsafe_code)]
pub(crate) fn borrow<'a>(
    space: BorrowSpace,
    params: &[hd_engine::Val],
    regions: &[Region],
) -> Result<crate::native::Borrowed<'a>, &'static str> {
    use crate::native::HeapSpan;
    let mut extents = Vec::with_capacity(regions.len());
    for r in regions {
        let at =
            usize_arg(params, r.at).map_err(|_| "a lent reference's address is not a number")?;
        let len = match r.len {
            Len::Fixed(n) => n,
            Len::Count { count, width } => usize_arg(params, count)
                .ok()
                .and_then(|n| n.checked_mul(width))
                .ok_or("a lent list's length is past the guest heap")?,
        };
        match space {
            BorrowSpace::Linear { size, .. } => {
                if at.checked_add(len).is_none_or(|end| end > size) {
                    return Err("a lent reference is past the guest heap");
                }
            }
            BorrowSpace::Native => {
                if len > 0 && at == 0 {
                    return Err("a lent reference is null");
                }
                if at.checked_add(len).is_none() || isize::try_from(len).is_err() {
                    return Err("a lent reference overflows the address space");
                }
            }
        }
        extents.push((at, len, r.mutable));
    }
    let mut order: Vec<usize> = (0..extents.len()).filter(|&k| extents[k].1 > 0).collect();
    hd_base::SliceSort::sort_stable_by_key(&mut order[..], |&k| extents[k].0);
    // The furthest end of any span so far, and of any `&mut` one.
    let (mut any_end, mut mut_end) = (0, 0);
    for k in order {
        let (at, len, mutable) = extents[k];
        if at < mut_end || (mutable && at < any_end) {
            return Err("a `&mut` lent reference overlaps another");
        }
        any_end = any_end.max(at + len);
        if mutable {
            mut_end = mut_end.max(at + len);
        }
    }
    let spans = extents
        .into_iter()
        .map(|(at, len, mutable)| {
            let ptr = match space {
                BorrowSpace::Linear { base, .. } => (base + at) as *mut u8,
                BorrowSpace::Native => {
                    if len == 0 {
                        std::ptr::NonNull::<u8>::dangling().as_ptr()
                    } else {
                        at as *mut u8
                    }
                }
            };
            // SAFETY: in `Linear` mode the span lies in the guest heap (checked
            // above); in `Native` mode `ptr` is a live, non-null, non-overflowing
            // 64-bit guest pointer (or dangling for `len == 0`) that stays
            // mapped while the provider runs. A `&mut` span overlaps no other
            // span (checked above), and no guest code runs during the call.
            unsafe {
                if mutable {
                    HeapSpan::Mut(std::slice::from_raw_parts_mut(ptr, len))
                } else {
                    HeapSpan::Shared(std::slice::from_raw_parts(ptr, len))
                }
            }
        })
        .collect();
    Ok(crate::native::Borrowed::new(spans))
}

/// Defines the import of the C-bound method `row`, method `index` and
/// slot `slot` of interface `interface`: each Wasm parameter becomes its C
/// argument, a pointer offset by the guest heap's base after a bounds
/// check, and the slot's result becomes the import's
/// (`module.host.package.c-types`). A suspending method's import is its
/// `.start`: the slot takes a new token second and returns at once, and
/// the call waits in the instance's reactor for the token's completion
/// (`native::c_token`).
#[allow(unsafe_code)]
fn define_c(
    linker: &mut Linker<Host>,
    defined: &mut HashSet<(String, String)>,
    (m, n): (&str, &str),
    (ty, memory64): (hd_engine::FuncType, bool),
    (interface, index, on_handle, slot, label): (usize, usize, bool, usize, String),
    (row, returned): (&hd_host_abi::c::Method, Option<usize>),
) -> Result<(), StartError> {
    let sig = c_sig(row);
    // A suspending slot's completion, and its abort slot's trampoline.
    let suspends = if row.suspends {
        let Some(expect) = crate::native::c_token::Expect::of(&row.result) else {
            unreachable!(
                "ruled out: module.host.package.c-suspend (selfhost check/c_types.hd c_result)"
            )
        };
        Some((expect, Trampoline::of(&abort_sig()).map_err(refused)?))
    } else {
        None
    };
    // One trampoline per distinct signature, compiled at most once per
    // process (`native::c_trampoline`).
    let trampoline = Trampoline::of(&sig).map_err(refused)?;
    // A handle method's import takes the handle's number first; a
    // `.start` gives its status and the pending call's number.
    let wasm_params = sig.params.len() - 1 - usize::from(row.suspends) + usize::from(on_handle);
    let gives = if row.suspends {
        2
    } else {
        usize::from(!matches!(row.result, Ret::Void))
    };
    if matches!(row.result, Ret::Handle(_)) && returned.is_none() {
        return Err(refused(format!(
            "{label} returns a handle whose trait has no C table in this module"
        )));
    }
    if ty.params().len() != wasm_params || ty.results().len() != gives {
        return Err(refused(format!(
            "the import `{m}` `{n}` of C provider method {label} has an unexpected signature"
        )));
    }
    let params_of = row.params.iter().map(|(_, p)| *p).collect::<Vec<_>>();
    let result = row.result.clone();
    // The registry's interface number of this handle trait.
    let interface_index = u32::try_from(interface).unwrap_or(u32::MAX);
    let form = if row.suspends {
        Form::Start
    } else {
        Form::Call
    };
    let regions = c_regions(&params_of, on_handle, memory64);
    boundary::define(
        linker,
        defined,
        (m, n),
        ty,
        (form, Data::Heap(regions)),
        Parks::Never,
        move |caller, params, out| {
            let fail = |why: &str| Stop::Contract(format!("{label}: {why}"));
            let linear_heap = if caller.data().is_native_memory() {
                None
            } else {
                Some(heap(caller)?)
            };
            // An integer or address argument's bits: a Wasm64 or native-pointer
            // address / `usize` is an `i64` (`types.usize.targets`).
            let word = |k: usize| match params.get(k) {
                Some(hd_engine::Val::I32(v)) => u64::from(v.cast_unsigned()),
                Some(hd_engine::Val::I64(v)) => v.cast_unsigned(),
                // ruled out: the import's signature was checked above, and
                // floats are read by their own arms.
                _ => 0,
            };
            let host = caller.data_mut();
            // The slot and its `self`: the root's provider, or the handle
            // object of a live number this instance issued for this trait
            // (`native-handle-check`).
            let (table, this) = if on_handle {
                // The registry issues positive `i32` numbers only.
                let number = u32::try_from(word(0)).unwrap_or(0);
                let handle = host
                    .handles
                    .host::<crate::native::c::Handle>(number, interface_index)
                    .ok_or_else(|| {
                        Stop::Contract(crate::native::handles::fail("call of an invalid handle").0)
                    })?;
                (&handle.table, handle.this)
            } else {
                let Some(provider) = host.c_providers.get(interface).and_then(Option::as_ref)
                else {
                    unreachable!("ruled out: c_preflight created every C-bound root's provider")
                };
                (provider.table(), provider.this())
            };
            // A suspending method's abort slot follows its own.
            let f = table.slot(slot);
            let abort = suspends.as_ref().and_then(|_| table.slot(slot + 1));
            let Some(f) = f else {
                unreachable!("ruled out: c_preflight refused an empty slot of a called method")
            };
            let mut args = Vec::with_capacity(plan_len(&params_of) + 2);
            args.push(this as u64);
            let word = |k: usize| word(k + usize::from(on_handle));
            let place = |at: u64, bytes: u64, align: u8| -> Result<u64, Stop> {
                place_c_ptr(linear_heap, at, bytes, align, fail)
            };
            let mut k = 0;
            for p in &params_of {
                match *p {
                    Param::Bool => args.push(u64::from(word(k) != 0)),
                    Param::Num(Num::F32) => {
                        // `Val::f32` gives the value; the trampoline reads
                        // its bits from the low half of the word.
                        let x = params.get(k).and_then(hd_engine::Val::f32).unwrap_or(0.0);
                        args.push(u64::from(x.to_bits()));
                    }
                    Param::Num(Num::F64) => {
                        let x = params.get(k).and_then(hd_engine::Val::f64).unwrap_or(0.0);
                        args.push(x.to_bits());
                    }
                    Param::Num(num) => args.push(extend(num, word(k))),
                    Param::Ref { num, .. } => {
                        let bytes = num.bytes(memory64);
                        args.push(place(word(k), u64::from(bytes), bytes)?);
                    }
                    Param::List { num, .. } => {
                        let len = word(k + 1);
                        let bytes = len
                            .checked_mul(u64::from(num.bytes(memory64)))
                            .ok_or_else(|| fail("a list argument leaves the guest heap"))?;
                        args.push(place(word(k), bytes, num.bytes(memory64))?);
                        args.push(len);
                        k += 1;
                    }
                    Param::Str => {
                        let len = word(k + 1);
                        args.push(place(word(k), len, 1)?);
                        args.push(len);
                        k += 1;
                    }
                }
                k += 1;
            }
            if let Some((expect, abort_trampoline)) = &suspends {
                let Some(abort) = abort else {
                    unreachable!("ruled out: c_preflight refused an empty abort slot")
                };
                let slots = crate::native::c_token::Slots {
                    this,
                    call: f,
                    abort,
                    abort_trampoline: Arc::clone(abort_trampoline),
                };
                // SAFETY: as the call below; a suspending slot takes only
                // numbers (`module.host.package.c-suspend`), and its `self`
                // lives until the call ends, since the reactor that holds
                // the call drops before the providers and handles.
                let call =
                    unsafe { crate::native::c_token::start(slots, &trampoline, args, *expect) };
                let h = caller
                    .data_mut()
                    .reactor
                    .native(call, (interface, index))
                    .ok_or_else(|| fail("the call ended before it was registered"))?;
                if let [status, handle] = out {
                    *status = hd_engine::Val::I32(1);
                    *handle = hd_engine::Val::I32(h);
                }
                return Ok(Delivery::default());
            }
            // SAFETY: the table's contract hash matched the module's C
            // table (`c_preflight`), so the slot takes these parameters and
            // returns this result; each pointer lies inside the guest heap,
            // which only this instance's thread grows (`cli.host.c.thread`).
            let raw = unsafe { trampoline.call(f, &args) };
            if let Some(handle) = returned {
                // A returned handle object joins the registry under its
                // trait; its last release runs its table's `destroy`.
                // The result register holds a pointer of this target's width.
                let this = usize::try_from(raw).unwrap_or(0) as *mut std::ffi::c_void;
                if this.is_null() {
                    return Err(fail("the C provider returned no handle").into());
                }
                let host = caller.data_mut();
                let Some(table) = host.c_handles.get(handle).and_then(Option::as_ref) else {
                    unreachable!("ruled out: c_preflight checked every reachable handle table")
                };
                let value = crate::native::c::Handle {
                    table: Arc::clone(table),
                    this,
                };
                let index = u32::try_from(handle).unwrap_or(u32::MAX);
                let number = host
                    .handles
                    .insert_host(index, Box::new(value))
                    .map_err(|e| Stop::Contract(e.0))?;
                if let Some(slot) = out.first_mut() {
                    *slot = hd_engine::Val::I32(number.cast_signed());
                }
                return Ok(Delivery::default());
            }
            if let Some(slot) = out.first_mut() {
                *slot = c_result(&result, raw, memory64);
            }
            Ok(Delivery::default())
        },
    )
    .map_err(|error| StartError::Engine(error.to_string()))?;
    Ok(())
}

/// Whether `module` uses 64-bit addresses and `usize` (either a native-pointer
/// module with a [`hd_engine::VmCtx`] or a Wasm64 linear-memory module).
/// Cost: O(1).
fn memory64(module: &hd_engine::Module) -> bool {
    module.vmctx_layout().is_some()
        || module
            .get_export("hd.heap")
            .is_some_and(|heap| heap.memory().is_some_and(hd_engine::MemoryType::is_64))
}

/// The guest heap regions a C call with `params` reads, and writes when
/// mutable, as `define_c` passes them: each reference, list and string
/// argument by its Wasm parameters, after a handle method's handle.
fn c_regions(params: &[Param], on_handle: bool, memory64: bool) -> Vec<Region> {
    let mut regions = Vec::new();
    let mut k = usize::from(on_handle);
    for p in params {
        let (len, mutable) = match *p {
            Param::Bool | Param::Num(_) => {
                k += 1;
                continue;
            }
            Param::Ref { num, mutable } => (Len::Fixed(usize::from(num.bytes(memory64))), mutable),
            Param::List { num, mutable } => (
                Len::Count {
                    count: k + 1,
                    width: usize::from(num.bytes(memory64)),
                },
                mutable,
            ),
            Param::Str => (
                Len::Count {
                    count: k + 1,
                    width: 1,
                },
                false,
            ),
        };
        regions.push(Region {
            at: k,
            len,
            mutable,
        });
        k += if matches!(len, Len::Fixed(_)) { 1 } else { 2 };
    }
    regions
}

/// How many C arguments `params` take after `self`.
fn plan_len(params: &[Param]) -> usize {
    params
        .iter()
        .map(|p| match p {
            Param::List { .. } | Param::Str => 2,
            _ => 1,
        })
        .sum()
}

/// An integer argument, from its Wasm value's bits, extended to 64 bits by
/// its type's signedness. Each cast keeps the bits of the narrow type, as
/// meant.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn extend(num: Num, value: u64) -> u64 {
    match num {
        Num::I8 => i64::from(value as i8).cast_unsigned(),
        Num::I16 => i64::from(value as i16).cast_unsigned(),
        Num::I32 => i64::from(value as i32).cast_unsigned(),
        Num::U8 => u64::from(value as u8),
        Num::U16 => u64::from(value as u16),
        // Unsigned and zero-extended already, or 64 bits wide.
        _ => value,
    }
}

/// A C slot's result register `raw` as its Wasm value: `bool` from its low
/// byte, a narrow integer truncated and extended by its signedness, a
/// 64-bit one, as a `usize` of a 64-bit heap is, whole, a
/// float from its register's bits. Each cast keeps the
/// bits of the result's type, as meant.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)]
fn c_result(result: &Ret, raw: u64, memory64: bool) -> hd_engine::Val {
    let low = raw as u32;
    match result {
        Ret::Bool => hd_engine::Val::I32(i32::from(raw as u8 != 0)),
        Ret::Num(Num::F32) => hd_engine::Val::F32(low),
        Ret::Num(Num::F64) => hd_engine::Val::F64(raw),
        Ret::Num(Num::I64 | Num::U64) => hd_engine::Val::I64(raw.cast_signed()),
        Ret::Num(Num::Usize) if memory64 => hd_engine::Val::I64(raw.cast_signed()),
        Ret::Num(Num::I8) => hd_engine::Val::I32(i32::from(raw as i8)),
        Ret::Num(Num::I16) => hd_engine::Val::I32(i32::from(raw as i16)),
        Ret::Num(Num::U8) => hd_engine::Val::I32(i32::from(raw as u8)),
        Ret::Num(Num::U16) => hd_engine::Val::I32(i32::from(raw as u16)),
        Ret::Num(_) => hd_engine::Val::I32(low.cast_signed()),
        // ruled out: module.host.package.c-types gives a method that
        // returns at once no bytes or `Result`, and `define_c` gives a
        // `void` method no result.
        Ret::Void | Ret::Bytes | Ret::Result(_) | Ret::Handle(_) => hd_engine::Val::I32(0),
    }
}

/// The handle number a handle method or `$release` gets first. The
/// registry issues positive numbers only, so a negative one reads as 0,
/// which names no handle.
fn handle_number(params: &[hd_engine::Val]) -> hd_engine::Result<u32> {
    Ok(u32::try_from(int_arg(params, 0)?).unwrap_or(0))
}

/// Links each package host method import of an instance that binds no
/// provider: a program thread's (`module.rt.thread.spawn`) or a worker's
/// (`std-remote.workers.host`). Its import still names the method, so the
/// instance links; a call traps. ruled out: a call. The code such an
/// instance runs is a crossing closure, which has no requirement row
/// (`std-thread.background`, `std-remote.workers.run`), and no provider
/// value is `Send` or `Wire`, so nothing it runs reaches a provider.
/// Records each import in `defined`, so `define` leaves it.
///
/// Cost: one pass over the module's imports, one lookup each.
pub(crate) fn define_absent(
    linker: &mut Linker<Host>,
    module: &hd_engine::Module,
    package: Option<&Package>,
    defined: &mut HashSet<(String, String)>,
) -> Result<(), String> {
    let Some(package) = package else {
        return Ok(());
    };
    for import in module.imports() {
        let (m, n) = (import.module(), import.name());
        let (Some(_), Some(ty)) = (package.imports.call(m, n), import.ty().func().cloned()) else {
            continue;
        };
        let label = format!("{m} {n}");
        linker
            .func_new(m, n, ty, move |_, _, _| {
                Err(Stop::Contract(format!(
                    "the host method import {label} was called on an instance with no providers"
                ))
                .into())
            })
            .map_err(|e| format!("{e:#}"))?;
        defined.insert((m.to_owned(), n.to_owned()));
    }
    Ok(())
}

/// Defines each module import of a method that preflight linked to
/// its provider, and records it in `defined`. Every other described import
/// is left to `define`, which names it. A suspending method is two
/// imports: `.start` answers at once or registers its pending call with
/// the instance's reactor, and `.finish` takes the delivered value
/// (`cli.host.package.native-completion-forms`).
pub(crate) fn define(
    linker: &mut Linker<Host>,
    module: &hd_engine::Module,
    package: Option<&Package>,
    defined: &mut HashSet<(String, String)>,
    parks: Parks,
) -> Result<(), StartError> {
    let Some(package) = package else {
        return Ok(());
    };
    let native_mem = module.vmctx_layout().is_some();
    let memory64 = memory64(module);
    for import in module.imports() {
        let (m, n) = (import.module(), import.name());
        let (Some((interface, index, part)), Some(ty)) =
            (package.imports.call(m, n), import.ty().func().cloned())
        else {
            continue;
        };
        let declared = &package.contract.interfaces[interface];
        let method = &declared.methods[index];
        let label = format!("{}.{}", declared.identity, method.member);
        // A C-bound method's call or `.start` takes C arguments
        // (`define_c`); its `.finish` and a handle's `$release` are any
        // package method's, below.
        if let Some(c) = package
            .c_interface(interface)
            .filter(|_| matches!(part, Part::Call | Part::Start))
        {
            let Some(&(slot, row)) = c.slots.get(&method.name) else {
                unreachable!("ruled out: a C table lists every method of its trait")
            };
            let row = &c.table.methods[row];
            let returned = match &row.result {
                Ret::Handle(name) => package.c_handles.get(name).copied(),
                _ => None,
            };
            define_c(
                &mut *linker,
                defined,
                (m, n),
                (ty, memory64),
                (interface, index, declared.handle, slot, label),
                (row, returned),
            )?;
            continue;
        }
        // `.start` and a plain call take one argument length when the
        // method takes any argument, after the handle a handle method is
        // called on; `.finish` and `$release` take a handle. A plain call
        // has one result length unless it returns `()`, never returns, or the
        // program is one of OS pointers,
        // `.start` a status and its length or handle, `.finish` a length,
        // `$release` nothing.
        let on_handle = declared.handle && matches!(part, Part::Call | Part::Start);
        // A lent reference (`module.host.package.native-references`) is
        // an import parameter, its address and a list's length, as a C
        // reference is (`c_regions`), after the handle; the other
        // arguments cross in the buffer, whose length comes last.
        let lent: Vec<Param> = method
            .params
            .iter()
            .filter_map(|p| match p.value {
                Value::Lent(param) => Some(param),
                _ => None,
            })
            .collect();
        let buffered = method
            .params
            .iter()
            .any(|p| !matches!(p.value, Value::Lent(_)));
        let regions = c_regions(&lent, on_handle, memory64);
        let length_at = usize::from(on_handle) + plan_len(&lent);
        let takes = match part {
            Part::Finish | Part::Release => 1,
            _ => length_at + usize::from(buffered) * if native_mem { 2 } else { 1 },
        };
        let gives = match (part, &method.result) {
            (Part::Release, _) => Some(0),
            (Part::Start, _) => Some(2),
            (_, Value::Never) => None,
            (Part::Call, Value::Void) => Some(0),
            // With OS pointers a plain call finds its result in the exchange
            // buffer and takes no length.
            (Part::Call, _) => Some(usize::from(!native_mem)),
            _ => Some(1),
        };
        if ty.params().len() != takes || gives.is_some_and(|g| ty.results().len() != g) {
            return Err(refused(format!(
                "the import `{m}` `{n}` of package host method {label} has an unexpected signature"
            )));
        }
        let results: Vec<_> = ty.results().collect();
        let result = method.result.clone();
        let call = (interface, index);
        // The handle trait's index in the registry; contracts hold far
        // fewer interfaces than `u32::MAX`.
        let trait_index = u32::try_from(interface).unwrap_or(u32::MAX);
        let form = match part {
            Part::Call => Form::Call,
            Part::Start => Form::Start,
            Part::Finish => Form::Finish,
            Part::Release => Form::Release,
        };
        let calls = matches!(part, Part::Call | Part::Start);
        let input = (calls && buffered).then_some(length_at);
        let data = if calls && !regions.is_empty() {
            Data::Lent {
                len: input,
                regions: regions.clone(),
            }
        } else {
            Data::Exchange(input)
        };
        boundary::define(
            linker,
            defined,
            (m, n),
            ty,
            (form, data),
            parks,
            move |caller, params, out| {
                let fail = |why: &str| Stop::Contract(format!("{label}: {why}"));
                // The JS host names no method for a bad handle.
                let invalid = |error: HostError| Stop::Contract(error.0);
                // The reply: `.start`'s status (0 ready, 1 pending) and its
                // result length or handle, or a call's or `.finish`'s
                // length. The signature check above fixed the counts.
                let reply = |out: &mut [hd_engine::Val], status: i64, value: i64| {
                    if let [s, v] = &results[..] {
                        out[0] = int_val(*s, status);
                        out[1] = int_val(*v, value);
                    } else if let [one] = &results[..] {
                        out[0] = int_val(*one, value);
                    }
                };
                let value = match part {
                    Part::Release => {
                        // The last hd reference is gone: the trait object
                        // drops with no provider call (`native-handle-release`).
                        let number = handle_number(params)?;
                        caller
                            .data_mut()
                            .handles
                            .release(number, trait_index)
                            .map_err(invalid)?;
                        return Ok(Delivery::default());
                    }
                    Part::Finish => {
                        let h = handle(int_arg(params, 0)?);
                        let host = caller.data_mut();
                        host.reactor
                            .finish_native(h, call, &mut host.handles)
                            .ok_or_else(|| fail("a finish of an operation that is not pending"))?
                            .map_err(|failure| stop(failure, &label))?
                    }
                    Part::Call | Part::Start => {
                        let args = match input {
                            Some(at) => bytes(caller, params, at)?,
                            None => Vec::new(),
                        };
                        // The lent spans point into the guest heap (or direct
                        // 64-bit OS memory in native mode), which no code grows
                        // or moves until the call returns.
                        let space = if caller.data().is_native_memory() {
                            BorrowSpace::Native
                        } else if regions.is_empty() {
                            BorrowSpace::Linear { base: 0, size: 0 }
                        } else {
                            let (base, size) = heap(caller)?;
                            BorrowSpace::Linear { base, size }
                        };
                        let borrowed = &mut borrow(space, params, &regions).map_err(fail)?;
                        let host = caller.data_mut();
                        let answer = if on_handle {
                            // A handle this instance issued for this trait
                            // and has not released, or no method runs
                            // (`native-handle-check`). Its trait object
                            // leaves its slot for the call, so a handle
                            // the result returns can enter the registry.
                            let mut lent = host
                                .handles
                                .lend(handle_number(params)?, trait_index)
                                .map_err(invalid)?;
                            let answer = (lent.dispatch)(
                                lent.value.as_mut(),
                                index,
                                &args,
                                borrowed,
                                &mut host.handles,
                            );
                            host.handles.restore(lent);
                            answer
                        } else {
                            let Some(native) = host.natives[interface].as_mut() else {
                                unreachable!("ruled out: preflight links every root interface")
                            };
                            (native.dispatch)(
                                native.provider.as_mut(),
                                index,
                                &args,
                                borrowed,
                                &mut host.handles,
                            )
                        }
                        .map_err(|failure| stop(failure, &label))?;
                        match (part, answer) {
                            (_, Answer::Ready(value)) => value,
                            (Part::Start, Answer::Pending(pending)) => {
                                let h = caller
                                    .data_mut()
                                    .reactor
                                    .native(pending, call)
                                    .ok_or_else(|| {
                                        fail("the provider aborted the pending call it returned")
                                    })?;
                                reply(out, 1, i64::from(h));
                                return Ok(Delivery::default());
                            }
                            (_, Answer::Later) if parks == Parks::Resident => {
                                caller.data_mut().parked = true;
                                return Ok(Delivery::default());
                            }
                            (_, Answer::Pending(_) | Answer::Later) => {
                                return Err(fail(
                                    "a method that does not suspend returned a pending call",
                                )
                                .into());
                            }
                        }
                    }
                };
                // The result: its length, after the value is written to
                // the exchange buffer; `()` writes nothing, and its
                // `.start` or `.finish` length is 0.
                let (length, payload) = match result {
                    Value::Void => (0, None),
                    Value::Never => {
                        return Err(fail(
                            "package host: the method never returns, but its provider returned",
                        )
                        .into());
                    }
                    _ => (i64::try_from(value.len()).unwrap_or(i64::MAX), Some(value)),
                };
                reply(out, 0, length);
                Ok(Delivery {
                    payload,
                    ..Delivery::default()
                })
            },
        )
        .map_err(|error| StartError::Engine(error.to_string()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{BorrowSpace, Len, Region, borrow};
    use hd_engine::Val;

    /// A list whose address is parameter `at` and whose element count is
    /// parameter `count`.
    fn list(at: usize, count: usize, width: usize, mutable: bool) -> Region {
        Region {
            at,
            len: Len::Count { count, width },
            mutable,
        }
    }

    /// `module.host.package.native-reference-checks`: each lent span lies
    /// in the heap, a `&mut` one overlaps no other, and a slice is taken
    /// at its element type's alignment.
    #[test]
    fn lent_spans_are_checked_before_the_provider_sees_them() {
        let mut heap = [0u32; 8];
        let (base, size) = (heap.as_mut_ptr() as usize, size_of_val(&heap));
        let space = BorrowSpace::Linear { base, size };
        let args = |v: &[u32]| {
            v.iter()
                .map(|n| Val::I32(n.cast_signed()))
                .collect::<Vec<_>>()
        };
        // Two shared views may overlap; a `&mut` one is written in place.
        let params = args(&[0, 2, 4, 2, 16, 2]);
        let regions = [
            list(0, 1, 4, false),
            list(2, 3, 4, false),
            list(4, 5, 4, true),
        ];
        let mut lent = borrow(space, &params, &regions).unwrap();
        assert_eq!(lent.slice::<u32>(0).unwrap(), &[0, 0]);
        lent.slice_mut::<u32>(2).unwrap()[1] = 7;
        assert!(
            lent.slice::<u32>(0).is_err(),
            "each reference is taken once"
        );
        drop(lent);
        assert_eq!(heap[5], 7);
        let refused = |params: &[u32], regions: &[Region]| {
            borrow(space, &args(params), regions).err().unwrap()
        };
        assert_eq!(
            refused(&[28, 2], &[list(0, 1, 4, false)]),
            "a lent reference is past the guest heap"
        );
        assert_eq!(
            refused(&[0, 4, 12, 1], &[list(0, 1, 4, true), list(2, 3, 4, false)]),
            "a `&mut` lent reference overlaps another"
        );
        assert_eq!(
            refused(&[0, 4, 12, 1], &[list(0, 1, 4, false), list(2, 3, 4, true)]),
            "a `&mut` lent reference overlaps another"
        );
        // An empty `&mut` list overlaps nothing.
        assert!(
            borrow(
                space,
                &args(&[4, 0, 0, 2]),
                &[list(0, 1, 4, true), list(2, 3, 4, false)]
            )
            .is_ok()
        );
        // A misaligned `u32` view fails the call.
        let mut lent = borrow(space, &args(&[2, 1]), &[list(0, 1, 4, false)]).unwrap();
        assert!(lent.slice::<u32>(0).is_err());
    }
}
