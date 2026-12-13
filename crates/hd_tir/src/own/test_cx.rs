//! Shared defaults for ownership test contexts. Each test keeps only its
//! policy differences; production `OwnCx` implementations remain explicit.
/// Delegate a test context's unchanged policies to its shared base.
#[macro_export]
/// `lent = [..]` lists policies that answer as a context whose calls only
/// lend: `pass`, `pass_value` and `received` give `Pass::Lent`, and
/// `may_write` and `holds_coll` give false.
macro_rules! own_cx {
    ($ty:ty, [$($method:ident),* $(,)?], lent = [$($lent:ident),* $(,)?], {$($overrides:item)*}) => {
        impl $crate::own::OwnCx for $ty {
            $($crate::own_cx!(@ $method, $crate::own::tests::Cx);)*
            $($crate::own_cx!(@lent $lent);)*
            $($overrides)*
        }
    };
    ($ty:ty, [$($method:ident),* $(,)?], {$($overrides:item)*}) => {
        $crate::own_cx!($ty, [$($method),*], $crate::own::tests::Cx, {$($overrides)*});
    };
    ($ty:ty, [$($method:ident),* $(,)?], $base:expr, {$($overrides:item)*}) => {
        impl $crate::own::OwnCx for $ty {
            $($crate::own_cx!(@ $method, $base);)*
            $($overrides)*
        }
    };
    (@lent pass) => {
        fn pass(&self, _: &$crate::ir::Callee, _: usize, _: usize) -> $crate::own::Pass {
            $crate::own::Pass::Lent
        }
    };
    (@lent pass_value) => {
        fn pass_value(&self, _: hd_types::Ty, _: usize, _: usize) -> $crate::own::Pass {
            $crate::own::Pass::Lent
        }
    };
    (@lent received) => {
        fn received(&self, _: hd_base::DefId, _: usize, _: usize) -> $crate::own::Pass {
            $crate::own::Pass::Lent
        }
    };
    (@lent may_write) => {
        fn may_write(&self, _: &$crate::ir::Callee) -> bool {
            false
        }
    };
    (@lent holds_coll) => {
        fn holds_coll(&self, _: hd_types::Ty) -> bool {
            false
        }
    };
    (@ temporary_owner_name, $base:expr) => {
        fn temporary_owner_name(&self) -> hd_base::Symbol {
            $crate::own::OwnCx::temporary_owner_name(&$base)
        }
    };
    (@ counted, $base:expr) => {
        fn counted(&self, ty: hd_types::Ty) -> bool {
            $crate::own::OwnCx::counted(&$base, ty)
        }
    };
    (@ pass, $base:expr) => {
        fn pass(&self, callee: &$crate::ir::Callee, k: usize, n: usize) -> $crate::own::Pass {
            $crate::own::OwnCx::pass(&$base, callee, k, n)
        }
    };
    (@ pass_value, $base:expr) => {
        fn pass_value(&self, ty: hd_types::Ty, k: usize, n: usize) -> $crate::own::Pass {
            $crate::own::OwnCx::pass_value(&$base, ty, k, n)
        }
    };
    (@ may_write, $base:expr) => {
        fn may_write(&self, callee: &$crate::ir::Callee) -> bool {
            $crate::own::OwnCx::may_write(&$base, callee)
        }
    };
    (@ parts, $base:expr) => {
        fn parts(&self, ty: hd_types::Ty, variant: Option<u32>, out: &mut Vec<hd_types::Ty>) -> bool {
            $crate::own::OwnCx::parts(&$base, ty, variant, out)
        }
    };
    (@ received, $base:expr) => {
        fn received(&self, item: hd_base::DefId, k: usize, n: usize) -> $crate::own::Pass {
            $crate::own::OwnCx::received(&$base, item, k, n)
        }
    };
    (@ holds_coll, $base:expr) => {
        fn holds_coll(&self, ty: hd_types::Ty) -> bool {
            $crate::own::OwnCx::holds_coll(&$base, ty)
        }
    };
}
pub(crate) use own_cx;

/// [`super::run`] over a test body built with unmarked reads, as the
/// checker would mark it were every value a copy: each `use` read is a
/// `copy`, and one through a pointer a `move` (`module.rt.ptr.read`).
pub(crate) fn run(
    b: &mut crate::ir::Body,
    cx: &dyn super::OwnCx,
    scratch: &mut super::OwnScratch,
) -> Result<(), String> {
    use crate::ir::{ReadMode, Tag};
    for i in 0..b.len() {
        if b.tags[i] == Tag::Read && b.data[i][1] == ReadMode::Use as u32 {
            let ptr = b.ptr_target(i).is_some();
            b.data[i][1] = if ptr { ReadMode::Move } else { ReadMode::Copy } as u32;
        }
    }
    super::run(b, cx, scratch)
}
