# Module `std.prelude.testing`

The prelude names of test code, such as `it`, `assert` and `assert_equal`.

std.prelude.testing.assert  pub fn assert(condition: bool, reason: string = "") -> void  Fails the test when `condition` is false.
std.prelude.testing.assert_equal  pub fn assert_equal[T < Eq & Debug](actual: T, expected: T, reason: string = "") -> void  Fails the test when `actual` and `expected` differ, and shows both.
