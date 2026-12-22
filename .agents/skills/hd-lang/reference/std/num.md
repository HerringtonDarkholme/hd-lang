# Module `std.num`

Work with integer overflow, bit operations and floating-point math.

std.num.Num  pub trait Num < AnyVal & Copy & PartialOrd & Display & Add[Out = Self] & Sub[Out = Self] & Mul[ Out = Self, ] & Div[Out = Self] & Rem[Out = Self]  The trait every built-in number type implements.
std.num.Integer  pub trait Integer < Num & Ord & BitAnd[Out = Self] & BitOr[Out = Self] & BitXor[Out = Self] & Not[ Out = Self, ] & Shl[u32, Out = Self] & Shr[u32, Out = Self]  The trait every built-in integer type implements.
std.num.Signed  pub trait Signed < Integer  The signed integer types and their same-width unsigned counterparts.
std.num.Unsigned  pub trait Unsigned < Integer  The trait the unsigned integer types implement; it adds `std.num.Unsigned.to_index`, the value as a list index.
std.num.Float  pub trait Float < Num & PartialOrd & Neg[Out = Self]  The trait of `f32` and `f64`, for code generic over float width.
std.num.ParseNumberError  pub enum ParseNumberError  Why text did not read as a number: it was empty, had an invalid digit, or did not fit.
std.num.TryFromIntError  pub struct TryFromIntError  The error of a `TryFrom` between integer types: the value does not fit the target.
std.num.Complex  pub struct Complex[T < Float]  A complex number: `real + imag * i`.
std.num.i  pub fn i[N < Num](value: N) -> Complex[f64]  The imaginary literal suffix: `2i` is a `Complex[f64]` with real part zero.
std.num.N  impl[N < Integer] N
std.num.i8  impl i8
std.num.i16  impl i16
std.num.i32  impl i32
std.num.i64  impl i64
std.num.u8  impl u8
std.num.u16  impl u16
std.num.u32  impl u32
std.num.usize  impl usize
std.num.u64  impl u64
std.num.f64  impl f64
std.num.f32  impl f32
