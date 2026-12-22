# Module `std.collections.list`

A growable list of values, in order.

std.collections.list.List  pub struct List[T]  An ordered, growable list of `T` values.
std.collections.list.counts  pub fn counts[T < Copy & Eq & Hash](items: List[T]) -> Map[T, usize]  Counts how often each distinct item occurs and returns a map from item to count.
std.collections.list.ListSplice  pub struct ListSplice[T, I < Iterable[T], 'a]  A cursor that drains a list range and, when dropped, puts the replacement items in its place.
std.collections.list.ChunksExact  pub struct ChunksExact[T, 'a]  A cursor over full-sized spans of a list, with a separate short tail.
std.collections.list.ListIter  pub struct ListIter[T, 'a]  A cursor that borrows a `std.collections.list.List` and yields its elements by reference.
std.collections.list.ListIterMut  pub struct ListIterMut[T, 'a]  A cursor that borrows a `std.collections.list.List` mutably and yields a writable reference to each element.
std.collections.list.ListDrain  pub struct ListDrain[T, 'a]  A borrowing cursor that moves a list range out and restores the remaining tail on drop.
std.collections.list.ListIntoIter  pub struct ListIntoIter[T]  The consuming cursor of a `std.collections.list.List`; it moves the elements out in order.
std.collections.list.list_extend_run  pub fn list_extend_run[T](items: &mut List[T], run: Run[T]) -> void  Moves the run's items in at the end of `items` with one reservation and one copy.
std.collections.list.collection_capacity_sum  pub fn collection_capacity_sum(left: usize, right: usize) -> usize
