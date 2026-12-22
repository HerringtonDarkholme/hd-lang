# Module `std.convert`

Converting one type to another: `std.convert.From` for conversions that always work, `std.convert.TryFrom` for those that can fail.

std.convert.From  pub trait From[T]  A conversion from a `T` that always succeeds.
std.convert.TryFrom  pub trait TryFrom[T]  A conversion from a `T` that fails when the value cannot be represented.
std.convert.CharTryFromError  pub struct CharTryFromError  The error of `char::try_from(u32)`: the number is not a Unicode scalar value.
