# Module `std.contract`

State what a function needs and what it promises with runtime checks.

std.contract.EnsureGuard  pub struct EnsureGuard[F < Fn() -> bool & 'a, 'a]  The guard that `std.contract.ensure` returns; it runs its check when it goes out of scope.
std.contract.ensure  pub fn ensure[F < Fn() -> bool & 'a, 'a](message: string, condition: F) -> EnsureGuard[F, 'a]  Registers a check that runs when the calling function exits normally.
std.contract.require  pub fn require[F < Fn() -> bool](message: string = "requirement failed", condition: F) -> void  Panics with `message` unless `condition` returns true.
std.contract.require  pub fn require[F < Fn() -> bool](message: string = "requirement failed", condition: F) -> void  Panics with `message` unless `condition` returns true.
