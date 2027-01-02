//! The import boundary's one interception point. Every host import goes
//! through [`define`]: std's and the runtime's (`link.rs`), each
//! package's and each C provider's (`package.rs`). A run that a durable
//! engine wraps (`hd_run::durable::Engine`) gives it each call's request
//! before dispatch and its reply before the guest sees it, in the
//! boundary's encoding (`hd_run::durable`). The engine can
//! also serve a reply without a dispatch, or refuse the call. A run with
//! no engine pays one check per call.
//!
//! A request's bytes are the exchange buffer argument a call reads or,
//! for a C call, each reference argument's bytes in the guest heap. A
//! reply's are the exchange buffer result the call writes or, for a C
//! call, each mutable reference argument's bytes after it, which a served
//! reply writes back.

use std::borrow::Cow;
use std::sync::{Arc, Mutex, MutexGuard};

use hd_base::HashSet;
use hd_engine::{Caller, FuncType, Linker, Val, ValType};
use hd_run::durable::{Pipe, Probe, Shared, op, tag, unknown_tag};

use super::Stop;
use super::reply::{bytes, put_bytes, usize_arg};
use super::state::Host;

/// A durable engine as a host holds it, shared with its embedder.
pub type Wrapped = Shared;

/// How a site's import is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    Call,
    Start,
    /// A `.finish`; its handle is the first parameter.
    Finish,
    /// `hd:rt` `abort`; its handle is the first parameter.
    Abort,
    /// A package handle's `$release`.
    Release,
    /// `hd:rt` `block`.
    Wait,
}

/// Where a call's request and reply bytes are.
#[derive(Clone, Debug)]
pub(crate) enum Data {
    /// The exchange buffer: the argument bytes whose length is this
    /// parameter, when the call reads any, and the result it writes.
    Exchange(Option<usize>),
    /// The guest heap: a C call's reference arguments, in order.
    Heap(Vec<Region>),
    /// Both: a native call's lent references in the guest heap
    /// (`module.host.package.native-references`), and its other
    /// arguments in the exchange buffer, whose length is parameter `len`
    /// when it has any.
    Lent {
        len: Option<usize>,
        regions: Vec<Region>,
    },
}

/// A C reference argument: its offset (or 64-bit pointer in native mode) is
/// parameter `at`.
#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub at: usize,
    pub len: Len,
    pub mutable: bool,
}

/// A region's length in bytes.
#[derive(Clone, Copy, Debug)]
pub enum Len {
    Fixed(usize),
    /// Parameter `count` elements of `width` bytes.
    Count {
        count: usize,
        width: usize,
    },
}

/// One defined import.
pub(crate) struct Site {
    import: usize,
    module: Box<str>,
    name: Box<str>,
    form: Form,
    data: Data,
    params: Box<[ValType]>,
    results: Box<[ValType]>,
}

/// What a dispatch delivers after its scalar results: the exchange
/// buffer bytes, and what it publishes once they reach the guest.
#[derive(Default)]
pub(crate) struct Delivery {
    pub(crate) payload: Option<Vec<u8>>,
    pub(crate) directory: Option<Box<crate::fs::temp::Directory>>,
    #[cfg(windows)]
    pub(crate) server: Option<Box<crate::server::provider::Publication>>,
}

/// Whether a call may leave its instance waiting inside it
/// ([`crate::native::Answer::Later`]).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Parks {
    Never,
    /// The instance runs on a stack of its own ([`crate::Resident`]).
    Resident,
}

/// Leaves the instance's stack once, and goes on when it is next resumed.
async fn park() {
    let mut resumed = false;
    std::future::poll_fn(|_| {
        if std::mem::replace(&mut resumed, true) {
            std::task::Poll::Ready(())
        } else {
            std::task::Poll::Pending
        }
    })
    .await;
}

/// Defines the import `module` `name` of type `ty` in `linker` as
/// `dispatch` behind the interception point, numbered by and recorded in
/// `defined`. `dispatch` writes the scalar results.
pub(crate) fn define<D>(
    linker: &mut Linker<Host>,
    defined: &mut HashSet<(String, String)>,
    (module, name): (&str, &str),
    ty: FuncType,
    (form, data): (Form, Data),
    parks: Parks,
    dispatch: D,
) -> hd_engine::Result<usize>
where
    D: Fn(&mut Caller<'_, Host>, &[Val], &mut [Val]) -> hd_engine::Result<Delivery>
        + Send
        + Sync
        + 'static,
{
    let import = defined.len();
    let site = Site {
        import,
        module: module.into(),
        name: name.into(),
        form,
        data,
        params: ty.params().collect(),
        results: ty.results().collect(),
    };
    match parks {
        Parks::Never => {
            linker.func_new(module, name, ty, move |mut caller, params, out| {
                site.intercept(&mut caller, params, out, &dispatch)
            })?;
        }
        Parks::Resident => {
            let import = Arc::new((site, dispatch));
            linker.func_new_async(module, name, ty, move |mut caller, params, out| {
                let import = Arc::clone(&import);
                Box::new(async move {
                    let (site, dispatch) = &*import;
                    loop {
                        site.intercept(&mut caller, params, out, dispatch)?;
                        if !std::mem::take(&mut caller.data_mut().parked) {
                            return Ok(());
                        }
                        #[cfg(feature = "compiler")]
                        crate::engine::count_fuel(&mut caller);
                        park().await;
                    }
                })
            })?;
        }
    }
    defined.insert((module.to_owned(), name.to_owned()));
    Ok(import)
}

fn lock(engine: &Mutex<Pipe>) -> MutexGuard<'_, Pipe> {
    engine
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// An engine that could not write its journal stops the run.
pub(crate) fn journal_error(error: &std::io::Error) -> hd_engine::Error {
    Stop::Internal(format!("the durable journal: {error}")).into()
}

/// Runs `f` on the engine that wraps `host`, if one does.
pub(crate) fn with_engine<T>(
    host: &Host,
    f: impl FnOnce(&mut Pipe) -> std::io::Result<T>,
) -> hd_engine::Result<Option<T>> {
    match &host.recorded {
        Some(engine) => f(&mut lock(engine))
            .map(Some)
            .map_err(|e| journal_error(&e)),
        None => Ok(None),
    }
}

/// Writes `delivery` to the guest and publishes what it holds.
pub(crate) fn deliver(caller: &mut Caller<'_, Host>, delivery: Delivery) -> hd_engine::Result<()> {
    if let Some(bytes) = delivery.payload {
        put_bytes(caller, &bytes)?;
    }
    #[cfg(windows)]
    if let Some(server) = delivery.server {
        server.publish();
    }
    if let Some(directory) = delivery.directory {
        directory.publish();
    }
    Ok(())
}

fn past_heap() -> hd_engine::Error {
    Stop::Contract("a pointer argument leaves the guest heap".into()).into()
}

fn put_int(out: &mut Vec<u8>, v: i64) {
    hd_base::leb::put(out, v.cast_unsigned());
}

fn put_float(out: &mut Vec<u8>, bits: u64) {
    out.extend_from_slice(&bits.to_le_bytes());
}

/// Appends each scalar of `vals` in the boundary's encoding.
fn put_scalars(out: &mut Vec<u8>, vals: &[Val]) {
    for val in vals {
        match val {
            Val::I32(v) => put_int(out, i64::from(*v)),
            Val::I64(v) => put_int(out, *v),
            Val::F32(bits) => put_float(out, u64::from(*bits)),
            Val::F64(bits) => put_float(out, *bits),
            Val::V128(_) => {}
        }
    }
}

/// The arguments `params` as a journal holds them. The system chooses each run's
/// addresses on native memory, so a resume passes others: the place of each of
/// `regions` is 0 there, and its bytes follow. Linear memory has the same places in
/// each run.
///
/// cost: a copy of the arguments on native memory.
fn placeless<'a>(host: &Host, params: &'a [Val], regions: &[Region]) -> Cow<'a, [Val]> {
    if !host.is_native_memory() || regions.is_empty() {
        return Cow::Borrowed(params);
    }
    let mut kept = params.to_vec();
    for region in regions {
        if let Some(at) = kept.get_mut(region.at) {
            *at = Val::I64(0);
        }
    }
    Cow::Owned(kept)
}

impl Site {
    fn intercept<D>(
        &self,
        caller: &mut Caller<'_, Host>,
        params: &[Val],
        out: &mut [Val],
        dispatch: &D,
    ) -> hd_engine::Result<()>
    where
        D: Fn(&mut Caller<'_, Host>, &[Val], &mut [Val]) -> hd_engine::Result<Delivery>,
    {
        let Some(engine) = caller.data().recorded.clone() else {
            let delivery = dispatch(caller, params, out)?;
            return deliver(caller, delivery);
        };
        if self.form == Form::Release {
            let delivery = dispatch(caller, params, out)?;
            return deliver(caller, delivery);
        }
        // A request that cannot be read fails at the same read in dispatch.
        let Ok(request) = self.request(caller, params) else {
            let delivery = dispatch(caller, params, out)?;
            return deliver(caller, delivery);
        };
        let (part, handle) = self.part(params);
        let (asked, replaying) = {
            let mut guard = lock(&engine);
            let asked = guard
                .before(
                    self.import,
                    &self.module,
                    &self.name,
                    part,
                    handle,
                    &request,
                    &mut HostProbe(caller.data_mut()),
                )
                .map_err(|e| journal_error(&e))?;
            (asked, guard.replaying())
        };
        let Some((site, answer)) = asked else {
            let delivery = dispatch(caller, params, out)?;
            return deliver(caller, delivery);
        };
        if !replaying {
            caller.data_mut().end_replay();
        }
        let mut r = hd_base::wire::Reader::new(&answer);
        let (_replaying, kind) = (r.u8(), r.u8());
        let finish_handle = (part == tag::PART_FINISH).then_some(handle).flatten();
        let exact = |r: &hd_base::wire::Reader<'_>| {
            (r.ok() && r.at_end())
                .then_some(())
                .ok_or_else(|| journal_error(&hd_run::durable::unreadable()))
        };
        match kind {
            tag::BEFORE_PASS => {
                exact(&r)?;
                let delivery = dispatch(caller, params, out)?;
                deliver(caller, delivery)
            }
            tag::BEFORE_REFUSE => {
                let msg = r.str().to_owned();
                exact(&r)?;
                Err(Stop::Unsupported(msg).into())
            }
            tag::BEFORE_DIVERGED => {
                let why = r.str().to_owned();
                exact(&r)?;
                Err(Stop::Resume(lock(&engine).stop(why)).into())
            }
            tag::BEFORE_PANICKED => {
                let report = format!("{}: {}\n", r.str(), r.str());
                exact(&r)?;
                Err(Stop::Step(report, Vec::new()).into())
            }
            tag::BEFORE_SERVE => {
                if let Some(h) = finish_handle {
                    caller.data_mut().reactor.remove(h.cast_signed());
                }
                self.serve(caller, params, out, r.rest())
            }
            tag::BEFORE_DISPATCH => {
                let ticket = r.u64();
                exact(&r)?;
                if let Some(h) = finish_handle {
                    caller.data_mut().reactor.await_woken(h.cast_signed());
                }
                self.dispatch(
                    caller,
                    params,
                    out,
                    dispatch,
                    (&engine, site, (part, handle), ticket),
                )
            }
            tag::BEFORE_RESEND => {
                let (ticket, resend) = (r.u64(), r.rest());
                if !r.ok() {
                    return Err(journal_error(&hd_run::durable::unreadable()));
                }
                let native = caller.data().is_native_memory();
                let (mut args, bytes) = self.rebuild(resend, native).ok_or_else(|| {
                    Stop::Internal(format!(
                        "a durable resume cannot send `{}` `{}` again from its request",
                        self.module, self.name
                    ))
                })?;
                if native {
                    if let Data::Exchange(Some(k)) = self.data
                        && let Some(slot) = args.get_mut(k)
                    {
                        let ptr = if bytes.is_empty() {
                            0u64
                        } else {
                            bytes.as_ptr() as usize as u64
                        };
                        *slot = Val::I64(ptr.cast_signed());
                    }
                } else {
                    put_bytes(caller, &bytes)?;
                }
                self.dispatch(
                    caller,
                    &args,
                    out,
                    dispatch,
                    (&engine, site, (part, handle), ticket),
                )
            }
            other => Err(journal_error(&unknown_tag("before", other))),
        }
    }

    /// The arguments and exchange buffer bytes of a call whose request is
    /// `request`: the inverse of `request`, for a resume's resend. `None`
    /// for a C call, whose arguments point into the guest heap.
    fn rebuild(&self, request: &[u8], native: bool) -> Option<(Vec<Val>, Vec<u8>)> {
        let Data::Exchange(len) = self.data else {
            return None;
        };
        let mut at = 0;
        let mut args = Vec::with_capacity(self.params.len());
        for (k, ty) in self.params.iter().enumerate() {
            if let Some(buf) = len
                && (k == buf || (native && k == buf + 1))
            {
                args.push(match ty {
                    ValType::I64 => Val::I64(0),
                    _ => Val::I32(0),
                });
                continue;
            }
            let float = |at: &mut usize| -> Option<u64> {
                let bits = u64::from_le_bytes(request.get(*at..*at + 8)?.try_into().ok()?);
                *at += 8;
                Some(bits)
            };
            args.push(match ty {
                ValType::I32 => Val::I32(
                    i32::try_from(hd_base::leb::get(request, &mut at, 64)?.cast_signed()).ok()?,
                ),
                ValType::I64 => Val::I64(hd_base::leb::get(request, &mut at, 64)?.cast_signed()),
                ValType::F32 => Val::F32(u32::try_from(float(&mut at)?).ok()?),
                ValType::F64 => Val::F64(float(&mut at)?),
                ValType::V128 => return None,
            });
        }
        let bytes = request.get(at..)?.to_vec();
        if let Some(k) = len {
            let len_idx = if native { k + 1 } else { k };
            let n = i64::try_from(bytes.len()).ok()?;
            *args.get_mut(len_idx)? = match self.params.get(len_idx)? {
                ValType::I64 => Val::I64(n),
                _ => Val::I32(i32::try_from(n).ok()?),
            };
        }
        Some((args, bytes))
    }

    fn dispatch<D>(
        &self,
        caller: &mut Caller<'_, Host>,
        params: &[Val],
        out: &mut [Val],
        dispatch: &D,
        (engine, site, (part, handle), ticket): (&Wrapped, u32, (u8, Option<u32>), u64),
    ) -> hd_engine::Result<()>
    where
        D: Fn(&mut Caller<'_, Host>, &[Val], &mut [Val]) -> hd_engine::Result<Delivery>,
    {
        // A step's `.start` asks the engine for its identity by this.
        caller.data_mut().dispatching = Some(ticket);
        let delivery = match dispatch(caller, params, out) {
            Ok(delivery) => delivery,
            Err(error) => {
                // A guest panic the call raised: a step's ends the step
                // (`cli.durable.step.panic`). A host failure writes nothing.
                if let Some(Stop::Step(report, _)) = error.downcast_ref::<Stop>() {
                    let guard = lock(engine);
                    if guard.is_main() {
                        let first = report.lines().next().unwrap_or_default();
                        let (category, message) = first.split_once(": ").unwrap_or((first, ""));
                        guard
                            .tell_op(op::PANICKED, |w| {
                                w.u64(ticket);
                                w.str(category);
                                w.str(message);
                            })
                            .map_err(|e| journal_error(&e))?;
                    }
                }
                return Err(error);
            }
        };
        let mut reply = Vec::new();
        put_scalars(&mut reply, out);
        // The mutable regions' bytes, whose lengths the call's parameters
        // give, then the exchange buffer's result, the rest.
        match &self.data {
            Data::Exchange(_) => {}
            Data::Heap(regions) | Data::Lent { regions, .. } => {
                for region in regions.iter().filter(|r| r.mutable) {
                    reply.extend(Self::region(caller, params, *region)?);
                }
            }
        }
        if !matches!(self.data, Data::Heap(_)) {
            reply.extend_from_slice(delivery.payload.as_deref().unwrap_or_default());
        }
        lock(engine)
            .after((site, part, handle), ticket, &reply)
            .map_err(|e| journal_error(&e))?;
        deliver(caller, delivery)
    }

    /// The engine's wire part tag and optional handle for a call with `params`.
    fn part(&self, params: &[Val]) -> (u8, Option<u32>) {
        let handle = || {
            params
                .first()
                .and_then(|p| match p {
                    Val::I32(v) => u32::try_from(*v).ok(),
                    Val::I64(v) => u32::try_from(*v).ok(),
                    _ => None,
                })
                .unwrap_or(u32::MAX)
        };
        match self.form {
            Form::Call => (tag::PART_CALL, None),
            Form::Start => (tag::PART_START, None),
            Form::Finish => (tag::PART_FINISH, Some(handle())),
            Form::Abort => (tag::PART_ABORT, Some(handle())),
            Form::Release => (tag::PART_RELEASE, None),
            Form::Wait => (tag::PART_WAIT, None),
        }
    }

    /// The bytes of `region` in the guest heap (or at a direct 64-bit pointer
    /// in [`super::GuestMemory::Native`] mode).
    fn region(
        caller: &mut Caller<'_, Host>,
        params: &[Val],
        region: Region,
    ) -> hd_engine::Result<Vec<u8>> {
        region_bytes(&*caller, params, region)
    }

    fn extent(params: &[Val], region: Region) -> hd_engine::Result<(usize, usize)> {
        let len = match region.len {
            Len::Fixed(n) => n,
            Len::Count { count, width } => usize_arg(params, count)?
                .checked_mul(width)
                .ok_or_else(past_heap)?,
        };
        Ok((usize_arg(params, region.at)?, len))
    }

    /// The request of a call with `params`.
    fn request(&self, caller: &mut Caller<'_, Host>, params: &[Val]) -> hd_engine::Result<Vec<u8>> {
        let mut request = Vec::new();
        let given = params;
        let skip = if caller.data().is_native_memory() {
            2
        } else {
            1
        };
        match &self.data {
            Data::Exchange(None) => put_scalars(&mut request, params),
            // The argument bytes' length (and pointer in native mode) are
            // theirs, not scalar parameters.
            Data::Exchange(Some(i)) => {
                let (before, after) = params.split_at(*i);
                put_scalars(&mut request, before);
                put_scalars(&mut request, after.get(skip..).unwrap_or_default());
                request.extend(bytes(caller, params, *i)?);
            }
            Data::Heap(regions) => {
                put_scalars(&mut request, &placeless(caller.data(), params, regions));
                for region in regions {
                    request.extend(Self::region(caller, params, *region)?);
                }
            }
            Data::Lent { len, regions } => {
                let params = &*placeless(caller.data(), params, regions);
                match len {
                    Some(i) => {
                        let (before, after) = params.split_at(*i);
                        put_scalars(&mut request, before);
                        put_scalars(&mut request, after.get(skip..).unwrap_or_default());
                    }
                    None => put_scalars(&mut request, params),
                }
                for region in regions {
                    request.extend(Self::region(caller, given, *region)?);
                }
                if let Some(i) = len {
                    request.extend(bytes(caller, given, *i)?);
                }
            }
        }
        Ok(request)
    }

    /// Delivers the engine's `reply` as if a dispatch had made it.
    fn serve(
        &self,
        caller: &mut Caller<'_, Host>,
        params: &[Val],
        out: &mut [Val],
        reply: &[u8],
    ) -> hd_engine::Result<()> {
        let bad = || -> hd_engine::Error {
            Stop::Internal(format!(
                "the durable engine served `{}` `{}` a reply of another shape",
                self.module, self.name
            ))
            .into()
        };
        let mut at = 0;
        for (slot, ty) in out.iter_mut().zip(&self.results) {
            *slot = match ty {
                ValType::I32 => {
                    let v = hd_base::leb::get(reply, &mut at, 64).ok_or_else(bad)?;
                    Val::I32(i32::try_from(v.cast_signed()).map_err(|_| bad())?)
                }
                ValType::I64 => Val::I64(
                    hd_base::leb::get(reply, &mut at, 64)
                        .ok_or_else(bad)?
                        .cast_signed(),
                ),
                ValType::F32 | ValType::F64 => {
                    let bits = reply
                        .get(at..at + 8)
                        .and_then(|b| b.try_into().ok())
                        .map(u64::from_le_bytes)
                        .ok_or_else(bad)?;
                    at += 8;
                    if matches!(ty, ValType::F32) {
                        Val::F32(u32::try_from(bits).map_err(|_| bad())?)
                    } else {
                        Val::F64(bits)
                    }
                }
                ValType::V128 => return Err(bad()),
            };
        }
        let rest = &reply[at..];
        match &self.data {
            // A reply of no bytes has a length too, which a program on native
            // memory reads after the call.
            Data::Exchange(_) if rest.is_empty() && !caller.data().is_native_memory() => Ok(()),
            Data::Exchange(_) => put_bytes(caller, rest).map(drop),
            Data::Heap(regions) | Data::Lent { regions, .. } => {
                let mut rest = rest;
                for region in regions.iter().filter(|r| r.mutable) {
                    let (offset, len) = Self::extent(params, *region)?;
                    let (bytes, tail) = rest.split_at_checked(len).ok_or_else(bad)?;
                    put_heap(caller, offset, bytes)?;
                    rest = tail;
                }
                match &self.data {
                    Data::Lent { .. } if !rest.is_empty() => put_bytes(caller, rest).map(drop),
                    _ if rest.is_empty() => Ok(()),
                    _ => Err(bad()),
                }
            }
        }
    }
}

/// The host's ordinary imports, as a durable engine probes them with the
/// runtime's authority: `FsRead` and `FsWrite` (`crate::fs::probe`), the
/// methods tier 1's file check reads. The guest's memory and exchange
/// buffer are untouched.
pub(crate) struct HostProbe<'a>(pub(crate) &'a mut Host);

impl Probe for HostProbe<'_> {
    fn probe(&mut self, module: &str, name: &str, args: &[u8]) -> std::io::Result<Vec<u8>> {
        match module.strip_prefix("hd:") {
            Some("FsWrite") if name == hd_run::durable::TEMP_NAME => {
                let drawn = crate::fs::temp::draw(args)
                    .map_err(|e| std::io::Error::other(e.to_string()))?;
                let reply =
                    crate::codec::encode(&crate::abi::Path(drawn.to_string_lossy().into_owned()));
                self.0.temp_names.push_back(drawn);
                Ok(reply.into_bytes())
            }
            Some(key @ ("FsRead" | "FsWrite")) => {
                let host = &mut *self.0;
                let cwd =
                    super::working_directory(host.environment.as_ref(), &mut host.process_cwd)?;
                let read = match name {
                    hd_run::durable::READ_PART => crate::fs::read_part(cwd, args),
                    _ => crate::fs::probe(cwd, key, name, args),
                };
                read.map_err(|e| std::io::Error::other(e.to_string()))
            }
            _ => Err(std::io::Error::other(format!(
                "this host has no probe of `{module}` `{name}`"
            ))),
        }
    }
}

/// Reads `region` from the guest heap (in [`super::GuestMemory::Linear`] mode)
/// or directly from its 64-bit pointer (in [`super::GuestMemory::Native`] mode).
pub fn region_bytes(
    store: impl hd_engine::AsContext<Data = Host>,
    params: &[Val],
    region: Region,
) -> hd_engine::Result<Vec<u8>> {
    let (at, len) = Site::extent(params, region)?;
    super::reply::guest_heap_bytes(store, at, len).ok_or_else(past_heap)
}

/// Writes `bytes` at `start` of the guest heap (or directly to 64-bit pointer
/// `start` in [`super::GuestMemory::Native`] mode).
#[allow(unsafe_code)]
pub fn put_heap(
    caller: &mut impl hd_engine::AsContextMut<Data = Host>,
    start: usize,
    bytes: &[u8],
) -> hd_engine::Result<()> {
    let mut cx = caller.as_context_mut();
    if cx.data().is_native_memory() {
        return super::write_native_bytes(start, bytes, cx.data().is_multithreaded())
            .map_err(|_| past_heap());
    }
    let end = start.checked_add(bytes.len()).ok_or_else(past_heap)?;
    match cx.data().c_heap.clone() {
        Some(hd_engine::Extern::Memory(memory)) => {
            memory
                .data_mut(&mut cx)
                .get_mut(start..end)
                .ok_or_else(past_heap)?
                .copy_from_slice(bytes);
        }
        Some(hd_engine::Extern::SharedMemory(memory)) => {
            let cells = memory.data().get(start..end).ok_or_else(past_heap)?;
            for (cell, byte) in cells.iter().zip(bytes) {
                // SAFETY: as `reply::shared_heap_bytes`' load: `cell` is a
                // byte of the mapped heap, and `AtomicU8` has `u8`'s size
                // and alignment; a relaxed store is what the engine
                // documents beside guest threads.
                unsafe { std::sync::atomic::AtomicU8::from_ptr(cell.get()) }
                    .store(*byte, std::sync::atomic::Ordering::Relaxed);
            }
        }
        _ => return Err(past_heap()),
    }
    Ok(())
}
