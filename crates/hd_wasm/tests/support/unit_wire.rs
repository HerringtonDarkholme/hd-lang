//! Explicit record values for the emitted-unit codec. Each variant must
//! preserve its discriminant, every field, and the exact encoded bytes.
use super::{
    BTreeMap, BTreeSet, CallRes, CountAction, Counted, Disc, Discr, Elem, Emitted, Enc, Flat,
    Global, Hash128, Helper, HostArg, HostCounts, HostRes, Import, In, LBuild, LCodec, LEnum,
    LFill, LHandle, LHeld, LNamed, LObject, LSeq, LTable, LTy, LWalk, Leaf, Mem, Niche, Out, Part,
    Portion, Reader, Reason, RefLayout, RefRead, Shim, ShimSyms, SlotCtx, Sym, TestGraph, Ty,
    TypeIdParts, Wire,
};
use std::fmt::Debug;

trait Sample {
    fn sample(seed: u32) -> Self;
}
fn s<T: Sample>(seed: u32) -> T {
    T::sample(seed)
}
macro_rules! integer_samples { ($($t:ty),*) => {$(impl Sample for $t {
    fn sample(seed: u32) -> Self { Self::try_from(seed % 97 + 1).unwrap() }
})*}; }
integer_samples!(u8, u16, u32, u64, usize, i32, i64);
impl Sample for bool {
    fn sample(seed: u32) -> Self {
        seed.is_multiple_of(2)
    }
}
impl Sample for String {
    fn sample(seed: u32) -> Self {
        format!("field-{seed}\0é")
    }
}
impl Sample for &'static str {
    fn sample(_: u32) -> Self {
        "wire reason"
    }
}
impl Sample for Box<str> {
    fn sample(seed: u32) -> Self {
        String::sample(seed).into()
    }
}
impl Sample for Hash128 {
    fn sample(seed: u32) -> Self {
        Self(u128::from(seed) << 96 | 0x11)
    }
}
impl Sample for Ty {
    fn sample(seed: u32) -> Self {
        Self(seed + 16)
    }
}
impl<T: Sample> Sample for Box<T> {
    fn sample(seed: u32) -> Self {
        Box::new(s(seed))
    }
}
impl<T: Sample> Sample for Vec<T> {
    fn sample(seed: u32) -> Self {
        vec![s(seed), s(seed + 1)]
    }
}
impl<T: Sample> Sample for Box<[T]> {
    fn sample(seed: u32) -> Self {
        Vec::sample(seed).into()
    }
}
impl<T: Sample> Sample for Option<T> {
    fn sample(seed: u32) -> Self {
        Some(s(seed))
    }
}
impl<T: Sample + Ord> Sample for BTreeSet<T> {
    fn sample(seed: u32) -> Self {
        [s(seed)].into()
    }
}
impl<K: Sample + Ord, V: Sample> Sample for BTreeMap<K, V> {
    fn sample(seed: u32) -> Self {
        [(s(seed), s(seed + 1))].into()
    }
}
impl<T: Sample, const N: usize> Sample for [T; N] {
    fn sample(seed: u32) -> Self {
        std::array::from_fn(|i| s(seed + u32::try_from(i).unwrap()))
    }
}
macro_rules! tuple_samples { ($($t:ident $n:literal),*) => {impl<$($t:Sample),*> Sample for ($($t,)*) {fn sample(seed:u32)->Self { ($(s::<$t>(seed+$n),)*) }} }; }
tuple_samples!(A 0,B 1);
tuple_samples!(A 0,B 1,C 2);
tuple_samples!(A 0,B 1,C 2,D 3);
tuple_samples!(A 0,B 1,C 2,D 3,E 4);
impl Sample for LHandle {
    fn sample(seed: u32) -> Self {
        Self {
            ptr: crate::module::Val::I64,
            vtable: s(seed),
            wrap: s(seed + 1),
            release: s(seed + 2),
        }
    }
}
impl Sample for LNamed {
    fn sample(seed: u32) -> Self {
        Self {
            id: s(seed),
            vals: s(seed + 1),
        }
    }
}

fn check<T: Wire + Debug>(value: &T) {
    let mut out = Out::default();
    value.put(&mut out);
    let mut input = In {
        r: Reader::new(&out.w.bytes),
        tys: &out.tys,
        linked: false,
    };
    let decoded = T::get(&mut input);
    if out.unstorable {
        // Module-local handle/recursive-codec numbers deliberately force re-emission.
        assert!(decoded.is_none(), "unstorable {value:?}");
        return;
    }
    let decoded = decoded.expect("valid record");
    assert!(input.r.ok() && input.r.at_end());
    assert_eq!(format!("{value:?}"), format!("{decoded:?}"));
    let mut again = Out::default();
    decoded.put(&mut again);
    assert_eq!(out.w.bytes, again.w.bytes);
    assert_eq!(out.tys, again.tys);
    for n in 0..out.w.bytes.len() {
        let mut input = In {
            r: Reader::new(&out.w.bytes[..n]),
            tys: &out.tys,
            linked: false,
        };
        let decoded = T::get(&mut input);
        assert!(
            decoded.is_none() || !input.r.ok(),
            "truncated {value:?} at {n}"
        );
    }
}
impl Sample for Import {
    fn sample(seed: u32) -> Self {
        Self {
            module: s(seed),
            name: s(seed + 1),
            params: s(seed + 2),
            results: s(seed + 3),
        }
    }
}
impl Sample for crate::module::DescriptorKey {
    fn sample(seed: u32) -> Self {
        Self { kind: s(seed) }
    }
}
impl Sample for crate::module::DataAddr {
    fn sample(seed: u32) -> Self {
        Self {
            data: crate::module::DataId(s(seed)),
            offset: s(seed + 1),
        }
    }
}
impl Sample for crate::rt::RootProvider {
    fn sample(seed: u32) -> Self {
        Self {
            key: s(seed + 3),
            supers: s(seed + 4),
            vtable: s(seed),
            wrap: s(seed + 1),
            owned: s(seed + 2),
        }
    }
}
impl Sample for TestGraph {
    fn sample(seed: u32) -> Self {
        Self {
            at: s(seed),
            unit_offsets: s(seed + 1),
            units: s(seed + 2),
            scratch: s(seed + 3),
        }
    }
}
impl Sample for TypeIdParts {
    fn sample(seed: u32) -> Self {
        Self {
            name: s(seed),
            shown: s(seed + 1),
        }
    }
}
impl Sample for RefRead {
    fn sample(seed: u32) -> Self {
        Self { value: s(seed) }
    }
}
impl Sample for SlotCtx {
    fn sample(seed: u32) -> Self {
        Self {
            ids: s(seed),
            forward: s(seed + 1),
        }
    }
}
impl Sample for RefLayout {
    fn sample(seed: u32) -> Self {
        Self {
            size: s(seed),
            leaves: s(seed + 1),
            counted: s(seed + 2),
        }
    }
}
impl Sample for Elem {
    fn sample(seed: u32) -> Self {
        Self {
            size: s(seed),
            leaves: s(seed + 1),
            counted: s(seed + 2),
            parts: s(seed + 3),
            cyclic: s(seed + 4),
            leaf: s(seed + 5),
        }
    }
}
impl Sample for HostCounts {
    fn sample(seed: u32) -> Self {
        Self {
            borrowed: s(seed),
            owned: s(seed + 1),
        }
    }
}
impl Sample for ShimSyms {
    fn sample(seed: u32) -> Self {
        Self {
            retain: s(seed),
            release: s(seed + 1),
            retain_value: s(seed + 2),
            release_value: s(seed + 3),
            width: s(seed + 4),
            hooked: s(seed + 5),
            release_at: s(seed + 6),
            retain_at: s(seed + 7),
            in_place: s(seed + 8),
            small: s(seed + 9),
            skip: s(seed + 10),
        }
    }
}
impl Sample for crate::rt::Skip {
    fn sample(seed: u32) -> Self {
        Self {
            cell: s(seed),
            leaf: s(seed + 1),
            lo: s(seed + 2),
            mask: s(seed + 3),
            then: None,
        }
    }
}
impl Sample for crate::rt::row::RowAdapter {
    fn sample(seed: u32) -> Self {
        Self {
            params: s(seed),
            results: s(seed + 1),
            entries: s(seed + 2),
            open: s(seed + 3),
            code: s(seed + 4),
        }
    }
}
impl Sample for crate::rt::row::RowEntry {
    fn sample(seed: u32) -> Self {
        Self {
            required: s(seed),
            supplier: s(seed + 1),
            projection: s(seed + 2),
        }
    }
}
impl Sample for Leaf {
    fn sample(seed: u32) -> Self {
        Self {
            offset: s(seed),
            val: s(seed + 1),
            bytes: s(seed + 2),
            signed: s(seed + 3),
        }
    }
}
impl Sample for Niche {
    fn sample(seed: u32) -> Self {
        Self {
            offset: s(seed),
            bytes: s(seed + 1),
            size: s(seed + 2),
            start: s(seed + 3),
            end: s(seed + 4),
        }
    }
}
impl Sample for Mem {
    fn sample(seed: u32) -> Self {
        Self {
            size: s(seed),
            align: s(seed + 1),
            leaves: s(seed + 2),
            niche: s(seed + 3),
            uninhabited: s(seed + 4),
        }
    }
}
impl Sample for Discr {
    fn sample(seed: u32) -> Self {
        Self {
            leaf: s(seed),
            value: s(seed + 1),
            enc: s(seed + 2),
        }
    }
}
impl Sample for Flat {
    fn sample(seed: u32) -> Self {
        Self {
            mem: s(seed),
            disc: s(seed + 1),
            positions: s(seed + 2),
            offsets: s(seed + 3),
            leaves: s(seed + 4),
        }
    }
}
impl Sample for LEnum {
    fn sample(seed: u32) -> Self {
        Self {
            layout: s(seed),
            variants: s(seed + 1),
        }
    }
}
impl Sample for LCodec {
    fn sample(seed: u32) -> Self {
        Self {
            vals: s(seed),
            size: s(seed + 1),
            leaves: s(seed + 2),
            codec: s(seed + 3),
        }
    }
}
impl Sample for LHeld {
    fn sample(seed: u32) -> Self {
        Self {
            vals: s(seed),
            size: s(seed + 1),
            leaves: s(seed + 2),
        }
    }
}
impl Sample for LSeq {
    fn sample(seed: u32) -> Self {
        Self {
            held: s(seed),
            size: s(seed + 1),
            align: s(seed + 6),
            leaves: s(seed + 2),
            ty: Some(LTy::Str(crate::module::Val::I32)),
            span: s(seed + 4),
            build: s(seed + 5),
        }
    }
}
impl Sample for LBuild {
    fn sample(seed: u32) -> Self {
        Self {
            calls: s(seed),
            run: s(seed + 1),
            left: s(seed + 2),
        }
    }
}
impl Sample for LTable {
    fn sample(seed: u32) -> Self {
        Self {
            held: s(seed),
            key: LTy::Str(crate::module::Val::I32),
            val: LTy::F64,
            walk: s(seed + 3),
            build: s(seed + 4),
        }
    }
}
impl Sample for LWalk {
    fn sample(seed: u32) -> Self {
        Self {
            cursor: s(seed),
            calls: s(seed + 1),
            next: s(seed + 2),
            some: s(seed + 3),
            key_leaves: s(seed + 4),
            val_leaves: s(seed + 5),
            cursor_counted: s(seed + 6),
        }
    }
}
impl Sample for LFill {
    fn sample(seed: u32) -> Self {
        Self {
            calls: s(seed),
            left: s(seed + 1),
        }
    }
}
impl Sample for LObject {
    fn sample(seed: u32) -> Self {
        Self {
            ptr: crate::module::Val::I64,
            elem: s(seed),
            recursive: s(seed + 1),
            tracked: s(seed + 2),
            ty: s(seed + 3),
        }
    }
}
impl Sample for hd_layout::Val {
    fn sample(_seed: u32) -> Self {
        hd_layout::Val::I32
    }
}
impl Sample for Helper {
    fn sample(_seed: u32) -> Self {
        Helper::MemoryCopy {
            source: s(11),
            dest: s(12),
        }
    }
}
impl Sample for Sym {
    fn sample(_seed: u32) -> Self {
        Sym::Inst(s(11))
    }
}
impl Sample for Part {
    fn sample(_seed: u32) -> Self {
        Part::Body
    }
}
impl Sample for Global {
    fn sample(_seed: u32) -> Self {
        Global::Forbid
    }
}
impl Sample for crate::module::Address {
    fn sample(_seed: u32) -> Self {
        crate::module::Address::Static(s(11))
    }
}
impl Sample for Counted {
    fn sample(_seed: u32) -> Self {
        Counted::None
    }
}
impl Sample for HostArg {
    fn sample(_seed: u32) -> Self {
        HostArg::Str
    }
}
impl Sample for HostRes {
    fn sample(_seed: u32) -> Self {
        HostRes::Void
    }
}
impl Sample for CallRes {
    fn sample(_seed: u32) -> Self {
        CallRes::Void
    }
}
impl Sample for LTy {
    fn sample(_seed: u32) -> Self {
        LTy::Void
    }
}
impl Sample for CountAction {
    fn sample(_seed: u32) -> Self {
        CountAction::Retain
    }
}
impl Sample for Reason {
    fn sample(_seed: u32) -> Self {
        Reason::Stored
    }
}
impl Sample for Shim {
    fn sample(_seed: u32) -> Self {
        Shim::Retain
    }
}
impl Sample for Portion {
    fn sample(_seed: u32) -> Self {
        Portion::All
    }
}
impl Sample for Enc {
    fn sample(_seed: u32) -> Self {
        Enc::Direct
    }
}
impl Sample for Disc {
    fn sample(_seed: u32) -> Self {
        Disc::One(s(11))
    }
}
pub fn round_trip_records() {
    malformed_records();
    emitted_units();
    numbered_symbols();
    check(&false);
    check(&true);
    check(&None::<u32>);
    check(&i32::MIN);
    check(&i64::MIN);
    check(&u64::MAX);

    check(&hd_layout::Val::I32);
    check(&hd_layout::Val::I64);
    check(&hd_layout::Val::F32);
    check(&hd_layout::Val::F64);
    check(&Helper::MemoryCopy {
        source: s(11),
        dest: s(12),
    });
    check(&Helper::MemoryFill(s(11)));
    check(&Helper::CanCancel);
    check(&Helper::CancellationRoot);
    check(&Helper::EntryInit { inits: s(11) });
    check(&Helper::EntryPoll {
        main: s(11),
        providers: s(12),
        results: s(13),
        report: s(14),
        then: s(15),
        bang: s(16),
        context: s(17),
    });
    check(&Helper::CheckedPoll {
        poll: s(11),
        audit: s(12),
    });
    check(&Helper::CollectPoll { poll: s(11) });
    check(&Helper::TestPoll {
        polls: s(11),
        reinit: s(12),
    });
    check(&Helper::TestInit { inits: s(11) });
    check(&Helper::TestPollPart { polls: s(11) });
    check(&Helper::TestInitWalk {
        inits: s(11),
        graph: s(12),
    });
    check(&Helper::TestInitPart { inits: s(11) });
    check(&Helper::EntryReset);
    check(&Helper::Teardown);
    check(&Helper::Collect);
    check(&Helper::CycleTrace);
    check(&Helper::CycleRelease);
    check(&Helper::CycleFree);
    check(&Helper::Opaque);
    check(&Helper::Panic(s(11)));
    check(&Helper::PanicStr);
    check(&Helper::PanicWith);
    check(&Helper::ToBuf);
    check(&Helper::Alloc);
    check(&Helper::New);
    check(&Helper::NewFixed { size: s(11) });
    check(&Helper::AllocClass {
        class: s(11),
        bytes: s(12),
    });
    check(&Helper::FreeClass);
    check(&Helper::FreeClassLoaded);
    check(&Helper::FreeFrame);
    check(&Helper::Str);
    check(&Helper::ReleaseRef);
    check(&Helper::ReleaseDrain);
    check(&Helper::RetainKnown);
    check(&Helper::ReleaseKnown);
    check(&Helper::RetainFields {
        leaves: s(11),
        parts: s(12),
    });
    check(&Helper::ReleaseSpilled {
        size: s(11),
        leaves: s(12),
        shim: s(13),
    });
    check(&Helper::DropParts {
        leaves: s(11),
        parts: s(12),
    });
    check(&Helper::ListBuf { elem: s(11) });
    check(&Helper::DropElems { elem: s(11) });
    check(&Helper::CtxFind);
    check(&Helper::StepForeign);
    check(&Helper::CtxNew);
    check(&Helper::RowAdapter(s(11)));
    check(&Helper::CopyElems { elem: s(11) });
    check(&Helper::MapSeed);
    check(&Helper::DynSlot {
        target: s(11),
        body: true,
        retained_result: s(12),
        leaves: s(13),
        table: None,
        params: s(14),
        results: s(15),
        receiver: s(19),
        own: s(16),
        given: s(17),
        ctx: s(18),
    });
    check(&Helper::DynRead {
        target: s(11),
        retained_result: s(12),
        read: s(13),
        params: s(14),
        results: s(15),
        receiver: s(19),
        own: s(16),
        given: s(17),
        ctx: s(18),
    });
    check(&Helper::TypeIdOf(s(11)));
    check(&Helper::TypeInfo(s(11)));
    check(&Helper::RuntimeType(s(11)));
    check(&Helper::DynTrap {
        params: s(11),
        results: s(12),
    });
    check(&Helper::StrAppend);
    check(&Helper::FmtInt { signed: s(11) });
    check(&Helper::StrEq);
    check(&Helper::BytesIndexSet(s(11)));
    check(&Helper::BytesIndex);
    check(&Helper::BytesIndexPair);
    check(&Helper::BytesMismatch);
    check(&Helper::HostPrim {
        name: s(11),
        result: s(12),
    });
    check(&Helper::ForbidCheck);
    check(&Helper::HostCold {
        module: s(11),
        method: s(12),
        args: s(13),
        area: s(14),
        counts: s(15),
        res: s(16),
    });
    check(&Helper::HostPoll {
        blocking: s(11),
        module: s(12),
        method: s(13),
        args: s(14),
        area: s(15),
        res: s(16),
    });
    check(&Helper::HostCancel);
    check(&Helper::HostDrive {
        blocking: s(11),
        module: s(12),
        method: s(13),
        args: s(14),
        area: s(15),
        counts: s(16),
        res: s(17),
    });
    check(&Helper::Drive {
        blocking: s(11),
        cold: s(12),
        params: s(13),
        results: s(14),
    });
    check(&Helper::HostCall {
        module: s(11),
        method: s(12),
        args: s(13),
        result: s(14),
        owned: s(15),
    });
    check(&Helper::HandleSlot {
        inner: s(11),
        params: s(12),
        ctx: s(13),
        results: s(14),
    });
    check(&Helper::PackageHandleRelease { module: s(11) });
    check(&Helper::Fit);
    check(&Helper::LebPut);
    check(&Helper::LebGet);
    check(&Helper::Enc(s(11)));
    check(&Helper::Dec(s(11)));
    check(&Helper::Frame(s(11)));
    check(&Helper::FrameEnsure(s(11)));
    check(&Helper::PollCheck);
    check(&Helper::CancelCheck);
    check(&Helper::CancelEnter);
    check(&Helper::CancelLeave);
    check(&Helper::CancelChild);
    check(&Helper::WakeMark);
    check(&Helper::WakeTake);
    check(&Helper::WakeSlot);
    check(&Helper::WakeRegister);
    check(&Helper::WakeRemove);
    check(&Helper::WakeSignal);
    check(&Helper::WakerNew);
    check(&Helper::WakerParent);
    check(&Helper::WakerSlot);
    check(&Helper::WakerLive);
    check(&Helper::WakerDrop);
    check(&Helper::WakeLink);
    check(&Helper::WakeNotify);
    check(&Helper::EntryCancel { abandon: s(11) });
    check(&Helper::EntryCall { func: s(11) });
    check(&Helper::RetainAny);
    check(&Helper::ChildDrop);
    check(&Helper::CleanupCold);
    check(&Helper::CleanupPoll);
    check(&Helper::CleanupCancel);
    check(&Helper::PendingCold { results: s(11) });
    check(&Helper::PendingPoll { results: s(11) });
    check(&Helper::PendingCancel);
    check(&Helper::WaitCell);
    check(&Helper::WaitCold);
    check(&Helper::WaitPoll);
    check(&Helper::WaitSignal);
    check(&Helper::IdleHook);
    check(&Helper::IdleWake);
    check(&Helper::ThreadStart);
    check(&Helper::IdleBlock);
    check(&Helper::Race {
        part: s(11),
        results: s(12),
        counted: s(13),
    });
    check(&Helper::RaceDrop {
        results: s(11),
        counted: s(12),
    });
    check(&Helper::All {
        part: s(11),
        elem: s(12),
    });
    check(&Sym::Inst(s(11)));
    check(&Sym::Shim(s(11), s(12), s(13), s(14)));
    check(&Sym::CellDrop(s(11)));
    check(&Sym::Part(s(11), s(12)));
    check(&Sym::Helper(s(11)));
    check(&Sym::Import(s(11)));
    check(&Part::Body);
    check(&Part::Poll);
    check(&Part::Cancel);
    check(&Part::Drop);
    check(&Part::Lent);
    check(&Part::Indirect);
    check(&Global::Forbid);
    check(&Global::HeapTop);
    check(&Global::HeapFloor);
    check(&Global::HeapEnd);
    check(&Global::HashSeed);
    check(&Global::HashSeedReady);
    check(&Global::MapSeedCounter);
    check(&Global::Aband);
    check(&Global::AbSeen);
    check(&Global::Rewake);
    check(&Global::IdleHook);
    check(&Global::Root);
    check(&Global::Owner);
    check(&Global::WakeTab);
    check(&Global::WakeCap);
    check(&Global::BlockingWakes);
    check(&Global::NodeTab);
    check(&Global::NodeCap);
    check(&Global::NodeLen);
    check(&Global::NodeFree);
    check(&Global::Waker);
    check(&Global::WakeBit);
    check(&Global::AllPolls);
    check(&Global::ReleaseHead);
    check(&Global::Releasing);
    check(&Global::Tracing);
    check(&Global::Stack);
    check(&Global::StackLimit);
    check(&Global::SessionData);
    check(&Global::Binding(s(11)));
    check(&Global::Storage(s(11), s(12), s(13)));
    check(&crate::module::Address::Static(s(11)));
    check(&crate::module::Address::Binding(s(11)));
    check(&Counted::None);
    check(&Counted::Address {
        index: s(11),
        known: s(12),
    });
    check(&Counted::Optional {
        index: s(11),
        known: s(12),
    });
    check(&Counted::Shims(s(11)));
    check(&HostArg::Str);
    check(&HostArg::Scalar(s(11)));
    check(&HostArg::Buf(s(11)));
    check(&HostArg::Span(s(11)));
    check(&HostRes::Void);
    check(&HostRes::Tags);
    check(&HostRes::Buf(s(11)));
    check(&CallRes::Void);
    check(&CallRes::Scalar(s(11)));
    check(&CallRes::Buf(s(11)));
    check(&LTy::Void);
    check(&LTy::Int {
        bits: s(11),
        signed: s(12),
    });
    check(&LTy::Char);
    check(&LTy::F32);
    check(&LTy::F64);
    check(&LTy::Str(crate::module::Val::I32));
    check(&LTy::Record(s(11)));
    check(&LTy::Enum(s(11)));
    check(&LTy::Handle(s(11)));
    check(&LTy::Codec(s(11)));
    check(&LTy::Named(s(11)));
    check(&LTy::Never(s(11)));
    check(&LTy::Object(s(11)));
    check(&LTy::Seq(s(11)));
    check(&LTy::Table(s(11)));
    check(&CountAction::Retain);
    check(&CountAction::Release);
    check(&CountAction::Free);
    check(&Reason::Stored);
    check(&Reason::SecondOwner);
    check(&Reason::LastUse);
    check(&Reason::Overwritten);
    check(&Reason::Cancelled);
    check(&Reason::PointerLoan);
    check(&Reason::ByDesign);
    check(&Reason::Conservative(s(11)));
    check(&Shim::Retain);
    check(&Shim::Release);
    check(&Shim::CellDrop);
    check(&Portion::All);
    check(&Portion::Thin);
    check(&Portion::Rest);
    check(&Enc::Direct);
    check(&Enc::Niche {
        untagged: s(11),
        first: s(12),
        last: s(13),
        start: s(14),
        bytes: s(15),
    });
    check(&Disc::One(s(11)));
    check(&Disc::Cell(s(11)));
    check(&s::<Import>(19));
    check(&s::<crate::module::DescriptorKey>(19));
    check(&s::<TestGraph>(19));
    check(&s::<TypeIdParts>(19));
    check(&s::<RefRead>(19));
    check(&s::<SlotCtx>(19));
    check(&s::<RefLayout>(19));
    check(&s::<Elem>(19));
    check(&s::<HostCounts>(19));
    check(&s::<ShimSyms>(19));
    check(&s::<crate::rt::row::RowAdapter>(19));
    check(&s::<crate::rt::row::RowEntry>(19));
    check(&s::<Leaf>(19));
    check(&s::<Niche>(19));
    check(&s::<Mem>(19));
    check(&s::<Discr>(19));
    check(&s::<Flat>(19));
    check(&s::<LEnum>(19));
    check(&s::<LCodec>(19));
    check(&s::<LObject>(19));
}

fn malformed<T: Wire>(bytes: &[u8], tys: &[Ty]) {
    let mut input = In {
        r: Reader::new(bytes),
        tys,
        linked: false,
    };
    assert!(T::get(&mut input).is_none() || !input.r.ok());
}
fn malformed_records() {
    malformed::<bool>(&[2], &[]);
    malformed::<Option<u32>>(&[2], &[]);
    malformed::<Ty>(&0u32.to_le_bytes(), &[]);
    malformed::<Vec<u32>>(&[255, 255, 255, 255], &[]);
}
/// What the link's request reads of a stored unit, and what it refuses.
fn emitted_units() {
    let ask = (
        Hash128(51),
        (Ty::STRING, Shim::Retain, Portion::All, true, Hash128(52)),
    );
    let table = crate::module::TraitTable {
        at: 7,
        from: Ty::BOOL,
        names: 2,
        shims: 1,
    };
    let mut out = Out::default();
    out.w.u32(super::VERSION);
    3u32.put(&mut out);
    vec![ask].put(&mut out);
    // Two objects: a function's, and one that asks for a table.
    2u32.put(&mut out);
    out.w.u8(0);
    9u32.put(&mut out);
    out.w.u8(1);
    table.put(&mut out);
    let read = out.w.bytes.len();
    // The code, which only the linker reads.
    out.w.bytes.extend([1, 2, 3]);
    let stored = (out.w.bytes, out.tys);
    let unit = Emitted::read(stored.clone()).expect("a stored unit");
    assert_eq!(unit.width, 3);
    assert_eq!(unit.shims().collect::<Vec<_>>(), [ask.1]);
    assert_eq!(unit.tables, [table]);
    assert_eq!(unit.stored, stored);
    let refused = |bytes: &[u8]| Emitted::read((bytes.to_vec(), stored.1.clone())).is_none();
    for n in 0..read {
        assert!(refused(&stored.0[..n]), "{n} bytes");
    }
    let mut other = stored.0.clone();
    other[0] ^= 1;
    assert!(refused(&other), "another version");
}

/// A symbol that holds a number of the module has no stored form.
fn numbered_symbols() {
    use super::symbol;
    assert!(symbol(&Sym::Inst(s(11))).is_some());
    let named = Helper::HostCold {
        module: s(11),
        method: s(12),
        args: vec![HostArg::Buf(LTy::Named(s(13)))],
        area: s(15),
        counts: s(16),
        res: HostRes::Void,
    };
    assert!(symbol(&Sym::Helper(named)).is_none());
}
