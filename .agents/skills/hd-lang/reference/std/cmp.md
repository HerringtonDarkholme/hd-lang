# Module `std.cmp`

Comparing and ordering values: `std.cmp.Eq`, `std.cmp.PartialOrd`, `std.cmp.Ord` and `std.cmp.Ordering`.

std.cmp.Ordering  pub enum Ordering  How two values compare: `Less`, `Equal` or `Greater`.
std.cmp.PartialOrd  pub trait PartialOrd < Eq  A partial order: `std.cmp.PartialOrd.partial_cmp` returns `.None` for values that cannot be compared.
std.cmp.Ord  pub trait Ord < PartialOrd  A total order: `std.cmp.Ord.cmp` always returns an `std.cmp.Ordering`, and agrees with `std.cmp.PartialOrd.partial_cmp`.
std.cmp.min  pub fn min[T < Ord](a: T, b: T) -> T  Returns the smaller of two values; the first when they are equal.
std.cmp.max  pub fn max[T < Ord](a: T, b: T) -> T  Returns the larger of two values; the second when they are equal.
std.cmp.clamp  pub fn clamp[T < Ord](value: T, low: T, high: T) -> T  Returns `value`, or `low` if it is below, or `high` if it is above.
std.cmp.Reverse  pub struct Reverse[T]  A wrapper that orders its value backwards.
std.cmp.Id  pub struct Id[T]  A reference that compares and hashes by where it points, not by the value there.
std.cmp.DeepVisits  pub struct DeepVisits  The pairs of references a `std.cmp.deep_equal` call is comparing; derived `std.cmp.DeepEq` uses it to stop at cycles.
std.cmp.DeepEq  pub trait DeepEq  Types that `std.cmp.deep_equal` can compare through references, member by member.
std.cmp.deep_equal  pub fn deep_equal[T < DeepEq](left: T, right: T) -> bool  Tells whether two values are equal member by member, following references.
std.cmp.Eq  pub trait Eq  The one equality trait: `==` and `!=` invoke its `eq`, which must be reflexive.
