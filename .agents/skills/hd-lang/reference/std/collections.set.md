# Module `std.collections.set`

A set of distinct values.

std.collections.set.Set  pub struct Set[T < Eq & Hash]  A collection of distinct values, kept in the order they were first added.
std.collections.set.SetIter  pub struct SetIter[T < Eq & Hash, 'a]  The cursor of a borrowed set: its elements in the set's order.
std.collections.set.SetIntoIter  pub struct SetIntoIter[T < Eq & Hash]  The consuming cursor of a set: its elements in the set's order.
std.collections.set.Union  pub struct Union[T < Eq & Hash, 'a]  The lazy union of two borrowed sets.
std.collections.set.Intersection  pub struct Intersection[T < Eq & Hash, 'a]  The lazy intersection of two borrowed sets.
std.collections.set.Difference  pub struct Difference[T < Eq & Hash, 'a]  The lazy difference of two borrowed sets.
std.collections.set.SymmetricDifference  pub struct SymmetricDifference[T < Eq & Hash, 'a]  The lazy symmetric difference of two borrowed sets.
std.collections.set.SetDrain  pub struct SetDrain[T < Eq & Hash, 'a]  A borrowed cursor over all elements removed by `std.collections.set.Set.drain`.
