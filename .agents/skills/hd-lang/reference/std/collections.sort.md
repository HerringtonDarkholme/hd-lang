# Module `std.collections.sort`

The stable sort that `List.sort`, `sort_by` and `sort_by_key` use.

std.collections.sort.DriftOrder  pub trait DriftOrder[T]  How the sort decides that one item goes before another; it is the plumbing behind `sort` and `sort_by`, not something to implement.
std.collections.sort.sort_storage  pub fn sort_storage[T < Ord](items: Ptr[T], size: usize) -> void  Sorts raw storage in place by `Ord`; `List.sort` calls it, so call that instead.
std.collections.sort.sort_storage_by  pub fn sort_storage_by[T, F < FnMut(&T, &T) -> Ordering]( items: Ptr[T], size: usize, compare: F, ) -> void  Sorts raw storage in place with a comparison function; `List.sort_by` calls it, so call that instead.
std.collections.sort.drift_sort  pub fn drift_sort[T, O < DriftOrder[T]](items: Ptr[T], size: usize, by: &mut O) -> void  Sorts raw storage in place with any `std.collections.sort.DriftOrder`; the shared core of the sort functions, not for direct use.
