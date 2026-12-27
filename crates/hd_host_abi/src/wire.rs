//! The exchange-buffer encoding of `crates/hd_run_wasmtime/DESIGN.md` §17.4, as the
//! JS host's `Enc` writes it (`host/wire.ts`): integers as
//! LEB128 (zigzag when signed), strings and byte lists as their length
//! then their bytes, lists as their count then their elements, an
//! optional as 0, or 1 and the value, an enum as its variant index then
//! its payload, data as its fields in order.
//!
//! `Wire` is a value's codec. This file holds the codecs of the language's
//! own types (`Result`, `T?`, lists, tuples, integers, strings, handles);
//! `wire/types.rs`, generated from the ABI model, holds every std type a
//! host method crosses with its codec. The Wasmtime host decodes its
//! calls with them, and a durable engine (`hd_run::durable`) reads
//! requests and replies with them, so both read one encoding one way.
//! Only the feature `wire` builds it: the web compiler leaves it off.

use std::fmt;

pub mod types;

/// A value that does not decode: the host reports the `host-contract`
/// panic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodeError;

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an argument does not decode")
    }
}

impl std::error::Error for DecodeError {}

/// A decoded value, or [`DecodeError`].
pub type Decoded<T> = Result<T, DecodeError>;

#[derive(Default)]
pub struct Enc {
    buf: Vec<u8>,
}

impl Enc {
    pub fn zz(&mut self, v: i64) -> &mut Self {
        self.leb((v.unsigned_abs() << 1).wrapping_sub(u64::from(v < 0)))
    }
    pub fn leb(&mut self, v: u64) -> &mut Self {
        hd_base::leb::put(&mut self.buf, v);
        self
    }

    pub fn bytes(&mut self, b: &[u8]) -> &mut Self {
        self.leb(b.len() as u64);
        self.buf.extend_from_slice(b);
        self
    }

    pub fn str(&mut self, s: &str) -> &mut Self {
        self.bytes(s.as_bytes())
    }

    /// Raw IEEE 754 bits, little-endian, including NaN payloads and signed zero.
    pub fn f32(&mut self, value: f32) -> &mut Self {
        self.buf.extend_from_slice(&value.to_le_bytes());
        self
    }

    /// Raw IEEE 754 bits, little-endian, including NaN payloads and signed zero.
    pub fn f64(&mut self, value: f64) -> &mut Self {
        self.buf.extend_from_slice(&value.to_le_bytes());
        self
    }

    /// The bytes written so far.
    #[must_use]
    pub fn done(&self) -> &[u8] {
        &self.buf
    }

    /// Transfers the encoded reply without copying its payload.
    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }
}

/// A checked decoder over copied exchange-buffer arguments. Malformed
/// input reports the same host-contract text as Node's `Dec`.
pub struct Dec<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Dec<'a> {
    #[must_use]
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    pub fn leb(&mut self) -> Decoded<u64> {
        hd_base::leb::get(self.bytes, &mut self.at, 64).ok_or_else(decode_error)
    }

    /// The bytes not read yet.
    #[must_use]
    pub fn rest(&self) -> usize {
        self.bytes.len() - self.at
    }

    /// The next `N` bytes, as a float's raw little-endian bits.
    pub fn raw<const N: usize>(&mut self) -> Decoded<[u8; N]> {
        let end = self.at.checked_add(N).ok_or_else(decode_error)?;
        let bytes = self.bytes.get(self.at..end).ok_or_else(decode_error)?;
        self.at = end;
        bytes.try_into().map_err(|_| decode_error())
    }

    pub fn bytes(&mut self) -> Decoded<&'a [u8]> {
        let len = usize::try_from(self.leb()?).map_err(|_| decode_error())?;
        let end = self.at.checked_add(len).ok_or_else(decode_error)?;
        let bytes = self.bytes.get(self.at..end).ok_or_else(decode_error)?;
        self.at = end;
        Ok(bytes)
    }

    pub fn zz(&mut self) -> Decoded<i64> {
        let value = self.leb()?;
        Ok(i64::from_le_bytes((value >> 1).to_le_bytes()) ^ -i64::try_from(value & 1).unwrap_or(0))
    }

    pub fn str(&mut self) -> Decoded<String> {
        Ok(String::from_utf8_lossy(self.bytes()?).into_owned())
    }

    /// A tag below `count`: an option's, a result's or an enum's.
    pub fn tag(&mut self, count: u64) -> Decoded<u64> {
        let tag = self.leb()?;
        if tag < count {
            Ok(tag)
        } else {
            Err(decode_error())
        }
    }
}

/// How a value crosses the exchange buffer: `enc` writes it, `dec` reads
/// it back or fails with the `host-contract` panic.
pub trait Wire: Sized {
    fn enc(&self, e: &mut Enc);
    /// At least as many bytes as `enc` writes: each integer counts as the
    /// widest of its type, so two values that differ only in their numbers,
    /// as two files' times do, have the same.
    fn room(&self) -> usize;
    fn dec(d: &mut Dec<'_>) -> Decoded<Self>;
}

/// A std data type with its codec, as `types.rs` declares one: a struct
/// whose fields cross in declaration order, or a newtype whose one field
/// crosses as itself.
macro_rules! wire_struct {
    ($(#[$doc:meta])* pub struct $n:ident(pub $of:ty);) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub struct $n(pub $of);

        impl $crate::wire::Wire for $n {
            fn enc(&self, e: &mut $crate::wire::Enc) {
                $crate::wire::Wire::enc(&self.0, e);
            }
            fn room(&self) -> usize {
                $crate::wire::Wire::room(&self.0)
            }
            fn dec(d: &mut $crate::wire::Dec<'_>) -> $crate::wire::Decoded<Self> {
                Ok(Self($crate::wire::Wire::dec(d)?))
            }
        }
    };
    (
        $(#[$doc:meta])*
        pub struct $n:ident $(<$($g:ident),+>)? { $(pub $f:ident: $t:ty),+ $(,)? }
    ) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub struct $n $(<$($g),+>)? { $(pub $f: $t),+ }

        impl $(<$($g: $crate::wire::Wire),+>)? $crate::wire::Wire for $n $(<$($g),+>)? {
            fn enc(&self, e: &mut $crate::wire::Enc) {
                $($crate::wire::Wire::enc(&self.$f, e);)+
            }
            fn room(&self) -> usize {
                0 $(+ $crate::wire::Wire::room(&self.$f))+
            }
            fn dec(d: &mut $crate::wire::Dec<'_>) -> $crate::wire::Decoded<Self> {
                Ok(Self { $($f: $crate::wire::Wire::dec(d)?),+ })
            }
        }
    };
}
pub(crate) use wire_struct;

/// A std enum with its codec, as `types.rs` declares one: each variant
/// after its tag, its variant index; the tag crosses first, then the
/// variant's fields in order. A tag past the last variant fails to decode.
macro_rules! wire_enum {
    (
        $(#[$doc:meta])*
        pub enum $n:ident $(<$($g:ident),+>)? {
            $($tag:literal => $v:ident $({ $($f:ident: $t:ty),+ })?),+ $(,)?
        }
    ) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub enum $n $(<$($g),+>)? { $($v $({ $($f: $t),+ })?),+ }

        impl $(<$($g: $crate::wire::Wire),+>)? $crate::wire::Wire for $n $(<$($g),+>)? {
            fn enc(&self, e: &mut $crate::wire::Enc) {
                match self {
                    $(Self::$v $({ $($f),+ })? => {
                        e.leb($tag);
                        $($($crate::wire::Wire::enc($f, e);)+)?
                    })+
                }
            }
            fn room(&self) -> usize {
                match self {
                    $(Self::$v $({ $($f),+ })? => {
                        hd_base::leb::len($tag) $($(+ $crate::wire::Wire::room($f))+)?
                    })+
                }
            }
            fn dec(d: &mut $crate::wire::Dec<'_>) -> $crate::wire::Decoded<Self> {
                Ok(match d.leb()? {
                    $($tag => Self::$v $({ $($f: $crate::wire::Wire::dec(d)?),+ })?,)+
                    _ => return Err($crate::wire::decode_error()),
                })
            }
        }
    };
}
pub(crate) use wire_enum;

/// `value`, encoded, in one allocation that its numbers do not change: a
/// buffer that grew with a file's times allocated once more or less with the
/// clock, and `HD_WORK` counts allocations.
///
/// cost: two walks of `value`. A number takes up to ten bytes of the buffer
/// while the reply lives, however small it is.
pub fn encode<T: Wire>(value: &T) -> Enc {
    let mut e = Enc {
        buf: Vec::with_capacity(value.room()),
    };
    value.enc(&mut e);
    e
}

/// The bytes that the widest integer of `bits` bits takes.
const fn widest(bits: u32) -> usize {
    bits.div_ceil(7) as usize
}

/// The bytes that `len` bytes take after their length.
fn counted(len: usize) -> usize {
    hd_base::leb::len(len as u64) + len
}

/// A host handle: its handle number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handle(pub u64);

impl Wire for Handle {
    fn enc(&self, e: &mut Enc) {
        e.leb(self.0);
    }
    fn room(&self) -> usize {
        widest(u64::BITS)
    }
    fn dec(d: &mut Dec<'_>) -> Decoded<Self> {
        Ok(Self(d.leb()?))
    }
}

/// `void`, as a result's `T`: no bytes.
impl Wire for () {
    fn enc(&self, _: &mut Enc) {}
    fn room(&self) -> usize {
        0
    }
    fn dec(_: &mut Dec<'_>) -> Decoded<Self> {
        Ok(())
    }
}

impl Wire for String {
    fn enc(&self, e: &mut Enc) {
        e.str(self);
    }
    fn room(&self) -> usize {
        counted(self.len())
    }
    fn dec(d: &mut Dec<'_>) -> Decoded<Self> {
        d.str()
    }
}

/// An integer narrower than 64 bits: LEB128 when unsigned, zigzag LEB128
/// when signed. `u8` has no codec of its own: `List[u8]` crosses as its
/// length and its bytes.
macro_rules! narrow {
    ($put:ident, $get:ident, $wide:ty: $($t:ty),*) => {$(
        impl Wire for $t {
            fn enc(&self, e: &mut Enc) {
                e.$put(<$wide>::from(*self));
            }
            fn room(&self) -> usize {
                widest(<$t>::BITS)
            }
            fn dec(d: &mut Dec<'_>) -> Decoded<Self> {
                Self::try_from(d.$get()?).map_err(|_| decode_error())
            }
        }
    )*};
}
narrow!(leb, leb, u64: u16, u32);
narrow!(zz, zz, i64: i8, i16, i32);

impl Wire for u64 {
    fn enc(&self, e: &mut Enc) {
        e.leb(*self);
    }
    fn room(&self) -> usize {
        widest(u64::BITS)
    }
    fn dec(d: &mut Dec<'_>) -> Decoded<Self> {
        d.leb()
    }
}

impl Wire for usize {
    fn enc(&self, e: &mut Enc) {
        e.leb(*self as u64);
    }
    fn room(&self) -> usize {
        widest(u64::BITS)
    }
    fn dec(d: &mut Dec<'_>) -> Decoded<Self> {
        Self::try_from(d.leb()?).map_err(|_| decode_error())
    }
}

impl Wire for i64 {
    fn enc(&self, e: &mut Enc) {
        e.zz(*self);
    }
    fn room(&self) -> usize {
        widest(u64::BITS)
    }
    fn dec(d: &mut Dec<'_>) -> Decoded<Self> {
        d.zz()
    }
}

/// `List[u8]`: its length, then its bytes.
impl Wire for Vec<u8> {
    fn enc(&self, e: &mut Enc) {
        e.bytes(self);
    }
    fn room(&self) -> usize {
        counted(self.len())
    }
    fn dec(d: &mut Dec<'_>) -> Decoded<Self> {
        Ok(d.bytes()?.to_vec())
    }
}

/// `List[T]`: its count, then its elements.
impl<T: Wire> Wire for Vec<T> {
    fn enc(&self, e: &mut Enc) {
        e.leb(self.len() as u64);
        for x in self {
            x.enc(e);
        }
    }
    fn room(&self) -> usize {
        hd_base::leb::len(self.len() as u64) + self.iter().map(Wire::room).sum::<usize>()
    }
    fn dec(d: &mut Dec<'_>) -> Decoded<Self> {
        let count = d.leb()?;
        (0..count).map(|_| T::dec(d)).collect()
    }
}

/// `T?`: 0, or 1 and the value.
impl<T: Wire> Wire for Option<T> {
    fn enc(&self, e: &mut Enc) {
        match self {
            None => {
                e.leb(0);
            }
            Some(v) => {
                e.leb(1);
                v.enc(e);
            }
        }
    }
    fn room(&self) -> usize {
        1 + self.as_ref().map_or(0, Wire::room)
    }
    fn dec(d: &mut Dec<'_>) -> Decoded<Self> {
        Ok(match d.tag(2)? {
            0 => None,
            _ => Some(T::dec(d)?),
        })
    }
}

/// `Result[T, E]`: 0 and `.Ok`'s value, or 1 and `.Err`'s.
impl<T: Wire, E: Wire> Wire for Result<T, E> {
    fn enc(&self, e: &mut Enc) {
        match self {
            Ok(v) => {
                e.leb(0);
                v.enc(e);
            }
            Err(error) => {
                e.leb(1);
                error.enc(e);
            }
        }
    }
    fn room(&self) -> usize {
        1 + self.as_ref().map_or_else(Wire::room, Wire::room)
    }
    fn dec(d: &mut Dec<'_>) -> Decoded<Self> {
        Ok(match d.tag(2)? {
            0 => Ok(T::dec(d)?),
            _ => Err(E::dec(d)?),
        })
    }
}

/// A tuple: its elements in order.
impl<A: Wire, B: Wire> Wire for (A, B) {
    fn enc(&self, e: &mut Enc) {
        self.0.enc(e);
        self.1.enc(e);
    }
    fn room(&self) -> usize {
        self.0.room() + self.1.room()
    }
    fn dec(d: &mut Dec<'_>) -> Decoded<Self> {
        Ok((A::dec(d)?, B::dec(d)?))
    }
}

pub(crate) fn decode_error() -> DecodeError {
    DecodeError
}

impl Wire for bool {
    fn enc(&self, e: &mut Enc) {
        e.leb(u64::from(*self));
    }
    fn room(&self) -> usize {
        1
    }
    fn dec(d: &mut Dec<'_>) -> Decoded<Self> {
        Ok(d.tag(2)? == 1)
    }
}
