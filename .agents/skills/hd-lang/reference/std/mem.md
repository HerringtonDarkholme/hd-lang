# Module `std.mem`

Moving values in and out of places: `std.mem.replace`, `std.mem.swap` and `std.mem.take`.

std.mem.replace  pub fn replace[T](dest: &mut T, value: T) -> T  Puts `value` in the place `dest` refers to and returns the value it held.
std.mem.swap  pub fn swap[T](a: &mut T, b: &mut T) -> void  Exchanges the values of the two places.
std.mem.take  pub fn take[T < Default](dest: &mut T) -> T  Returns the value of the place `dest` refers to, leaving `T::default()` there.
