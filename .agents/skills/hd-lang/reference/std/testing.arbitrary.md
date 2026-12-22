# Module `std.testing.arbitrary`

The fact that a derived `Arbitrary` reads.

std.testing.arbitrary.With  pub struct With[F]  The typed fact type of `@arbitrary.with(gen)`: it holds the generator `gen`.
std.testing.arbitrary.with  pub fn with[F, G < Fn(&mut Choices) -> F & 'static](gen: G) -> With[F]  Returns the `@arbitrary.with(gen)` fact: the member is drawn by `gen` instead of its type's `Arbitrary`.
