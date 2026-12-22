# Module `std.collections.deque`

A queue with fast access to both ends.

std.collections.deque.Deque  pub struct Deque[T]  A queue you can add to and take from at both ends.
std.collections.deque.DequeDrain  pub struct DequeDrain[T]  The cursor `std.collections.deque.Deque.drain` returns: the removed elements, front first.
std.collections.deque.DequeIter  pub struct DequeIter[T]  The cursor of a deque's `into_iter`: its elements front to back.
std.collections.deque.DequeBorrowIter  pub struct DequeBorrowIter[T, 'a]  A cursor borrowing a deque's elements from front to back.
