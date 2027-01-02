//! What a small runtime leaves out.
//!
//! This host also runs what only hd itself runs: a program over a Wasm memory, and one that
//! is recorded, replayed or tested, whose calls of the system the host then makes. Nearly
//! every executable of Linux or macOS needs none of them. Its program is machine code on
//! the system's own memory and makes those calls itself (`OWN_PROVIDERS` of
//! `selfhost/src/host_abi/table.hd`), so the feature `slim` builds a runtime without that
//! code, which is more than half of this crate. `selfhost/src/unified/executables.hd` says which
//! programs need the other runtime.
//!
//! The code names one of those below where it goes on to such a thing, and the linker
//! drops what nothing reaches. It is compiled all the same, so no build breaks unseen.
//! Go's linker drops what no reachable code names in the same way.

/// Whether this host has all of it: `hd` does, and each runtime of Windows, where the
/// system's calls are Rust's.
pub(crate) const WHOLE: bool = cfg!(any(
    feature = "compiler",
    not(feature = "slim"),
    not(any(target_os = "linux", target_os = "macos"))
));

/// Whether the files of a program and its children are this host's in some case. On macOS a
/// special file is (r-std-fs.special-file), and a command that has one.
pub(crate) const FILES: bool = WHOLE || cfg!(target_os = "macos");

pub use only::Only;
pub(crate) use only::{only, taken};

#[cfg(any(
    feature = "compiler",
    not(feature = "slim"),
    not(any(target_os = "linux", target_os = "macos"))
))]
mod only {
    /// What only a [`super::WHOLE`] host may hold: a `T` there. In another no value of it
    /// exists, so the compiler knows that an `Option` of it is `None`, and drops what would
    /// use one.
    pub type Only<T> = T;

    /// `value`, or `None` in a host that may hold none.
    #[allow(clippy::unnecessary_wraps, reason = "the other host gives none")]
    pub(crate) fn only<T>(value: T) -> Option<Only<T>> {
        Some(value)
    }

    /// The value itself.
    pub(crate) fn taken<T>(value: Only<T>) -> T {
        value
    }
}

#[cfg(not(any(
    feature = "compiler",
    not(feature = "slim"),
    not(any(target_os = "linux", target_os = "macos"))
)))]
mod only {
    use std::convert::Infallible;
    use std::marker::PhantomData;
    use std::ops::{Deref, DerefMut};

    // Without a field of a size of its own, or an `Option` of it would have room for one.
    #[derive(Clone)]
    pub struct Only<T>(Infallible, PhantomData<T>);

    pub(crate) fn only<T>(_: T) -> Option<Only<T>> {
        None
    }

    #[allow(clippy::needless_pass_by_value, reason = "the other host takes it")]
    pub(crate) fn taken<T>(value: Only<T>) -> T {
        match value.0 {}
    }

    impl<T> Deref for Only<T> {
        type Target = T;
        fn deref(&self) -> &T {
            match self.0 {}
        }
    }

    impl<T> DerefMut for Only<T> {
        fn deref_mut(&mut self) -> &mut T {
            match self.0 {}
        }
    }
}
