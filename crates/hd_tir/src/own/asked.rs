//! The ownership passes' questions, asked through a recorder
//! ([`crate::replay`]): an [`OwnCx`] that answers as the context it wraps
//! and writes each question with its answer.

use hd_base::{DefId, Symbol};
use hd_types::Ty;

use super::memory_effects::Writes;
use super::{CallMemory, OwnCx, ParameterMode, Pass, Tri, Uncopied};
use crate::ir::{Body, Callee};
use crate::replay::{PlaceAt, Put, Rec, Sink};

/// `cx`, its answers recorded by `rec`.
pub struct Asked<'a, 'p> {
    pub cx: &'a dyn OwnCx,
    pub rec: &'a Rec<'p>,
}

/// Each question that takes values and gives one.
macro_rules! asks {
    ($($name:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)*) => {$(
        fn $name(&self, $($arg: $ty),*) -> $ret {
            (self.rec).ask(stringify!($name), ($($arg,)*), || self.cx.$name($($arg),*))
        }
    )*};
}

/// Each question that fills a list, which every context clears first: its
/// answer is the flag and the list.
macro_rules! fills {
    ($($name:ident($($arg:ident: $ty:ty),*; $item:ty);)*) => {$(
        fn $name(&self, $($arg: $ty,)* out: &mut Vec<$item>) -> bool {
            let (yes, items) = (self.rec).ask(stringify!($name), ($($arg,)*), || {
                let mut items = Vec::new();
                (self.cx.$name($($arg,)* &mut items), items)
            });
            *out = items;
            yes
        }
    )*};
}

/// Each question about a place, asked by what the place holds.
macro_rules! places {
    ($($name:ident;)*) => {$(
        fn $name(&self, b: &Body, word: u32) -> bool {
            (self.rec).ask(stringify!($name), PlaceAt(b, word), || self.cx.$name(b, word))
        }
    )*};
}

// A question left to its default would answer otherwise than `cx` does.
#[deny(clippy::missing_trait_methods)]
impl OwnCx for Asked<'_, '_> {
    asks! {
        parameter_mode(ty: Ty, function: bool) -> ParameterMode;
        copies_collection(ty: Ty) -> bool;
        cold_parameter_transfers(item: DefId, ty: Ty) -> bool;
        declares_binding(init: DefId, global: DefId) -> bool;
        temporary_owner_name() -> Symbol;
        parameter_count(item: DefId) -> Option<usize>;
        holds_drop(ty: Ty) -> Tri;
        by_address(ty: Ty) -> Tri;
        own_drop(ty: Ty) -> Tri;
        function_suspends(ty: Ty) -> bool;
        function_has_requirement_row(ty: Ty) -> bool;
        dynamic_receiver_may_load(callee: &Callee, receiver: Ty) -> bool;
        call_has_requirement_context(callee: &Callee) -> bool;
        has_requirement_row(item: DefId) -> bool;
        returned_loan(callee: &Callee) -> Option<u8>;
        retains_result(callee: &Callee) -> bool;
        shared_argument(callee: &Callee) -> Option<u8>;
        call_reads_storage_only(callee: &Callee) -> bool;
        counted(ty: Ty) -> bool;
        may_frame_referent(ty: Ty) -> bool;
        single_counted_address(ty: Ty) -> bool;
        thin_counted_reference(ty: Ty) -> bool;
        reference_target(ty: Ty) -> Option<Ty>;
        trait_value_widens(from: Ty, to: Ty) -> bool;
        plain_reference(ty: Ty) -> bool;
        tracked(ty: Ty) -> bool;
        reference(ty: Ty) -> Option<(Ty, bool)>;
        input_transfers(ty: Ty) -> bool;
        mutable_ref(ty: Ty) -> bool;
        is_map(ty: Ty) -> bool;
        list_element(ty: Ty) -> Option<Ty>;
        wrapping_add(callee: &Callee) -> bool;
        pointer_ref(callee: &Callee) -> bool;
        plain_result(callee: &Callee) -> bool;
        raw_addresses(callee: &Callee) -> u32;
        pass(callee: &Callee, k: usize, n: usize) -> Pass;
        cold_argument_transfers(callee: &Callee, k: usize, n: usize) -> bool;
        call_argument_may_own(callee: &Callee, k: usize, n: usize) -> bool;
        pass_value(fn_ty: Ty, k: usize, n: usize) -> Pass;
        function_lends_counts(fn_ty: Ty, k: usize, n: usize) -> bool;
        keeps(callee: &Callee, k: usize, n: usize) -> bool;
        stores_arg(callee: &Callee, into: usize, from: usize) -> bool;
        may_write(callee: &Callee) -> bool;
        call_writes(callee: &Callee) -> Writes;
        call_memory(callee: &Callee) -> CallMemory;
        local_ref_param(item: DefId, k: usize, n: usize) -> bool;
        in_place_struct(ty: Ty) -> bool;
        trait_value(ty: Ty) -> bool;
        received(item: DefId, k: usize, n: usize) -> Pass;
        suspending(item: DefId) -> bool;
        entry_root(item: DefId) -> bool;
        holds_coll(ty: Ty) -> bool;
        holds_ref(ty: Ty) -> bool;
        holds_suspension(ty: Ty) -> bool;
        holds_local_ref(ty: Ty) -> bool;
        function_value(ty: Ty) -> bool;
        closure_object(ty: Ty) -> bool;
        lends(from: Ty, to: Ty) -> bool;
        counted_refs_only(ty: Ty) -> bool;
        copies(ty: Ty) -> Tri;
        summarizes() -> bool;
    }
    fills! {
        param_fields(callee: &Callee, k: usize; u32);
        struct_fields(ty: Ty; Ty);
        parts(ty: Ty, variant: Option<u32>; Ty);
        drop_parts(ty: Ty, variant: Option<u32>; Ty);
        empty_variants(ty: Ty; bool);
    }
    places! {
        shared_place;
        room_pointer;
    }
    fn pool(&self) -> Option<&hd_types::InternPool> {
        self.cx.pool()
    }
    fn names(&self) -> Option<crate::replay::Names<'_>> {
        self.cx.names()
    }
    fn shown(&self, ty: Ty) -> String {
        self.cx.shown(ty)
    }
}

/// An enumeration of the questions' answers, by its variant's index.
macro_rules! put_index {
    ($($ty:ty),*) => {$(
        impl Put for $ty {
            fn put(&self, s: &mut Sink<'_>) {
                s.word(*self as u32);
            }
        }
    )*};
}
put_index!(Tri, Pass, ParameterMode);

/// The relation's index and its argument, 0 where it has none.
impl Put for CallMemory {
    fn put(&self, s: &mut Sink<'_>) {
        let (kind, k) = match *self {
            CallMemory::None => (0, 0),
            CallMemory::Allocate => (1, 0),
            CallMemory::Derive(k) => (2, k),
            CallMemory::Write(k) => (3, k),
            CallMemory::Load(k) => (4, k),
            CallMemory::Address(k) => (5, k),
        };
        s.word(kind);
        s.word(u32::from(k));
    }
}

impl Put for Writes {
    fn put(&self, s: &mut Sink<'_>) {
        (self.external, self.parameters, self.handles).put(s);
    }
}

impl Put for Uncopied {
    fn put(&self, s: &mut Sink<'_>) {
        (self.inst, self.capture, self.retain).put(s);
        (self.ty, self.copies).put(s);
    }
}
