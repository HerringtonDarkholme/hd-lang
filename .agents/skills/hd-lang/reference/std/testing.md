# Module `std.testing`

Write assertions, table tests, property tests and snapshots.

std.testing.arbitrary  The fact that a derived `Arbitrary` reads.
std.testing.TestRunner  pub trait TestRunner  The capability the test runner provides to a test case.
std.testing.CaseRequest  pub struct CaseRequest  The case the property engine chose for an execution instance.
std.testing.TestExecution  pub trait TestExecution  The capability a property test's execution instance uses to read its case.
std.testing.Choices  pub struct Choices  The source of generated values for a property test.
std.testing.Arbitrary  pub trait Arbitrary  A type's default generator, used by `std.testing.it_prop` and `std.testing.Choices.draw`.
std.testing.it_each  pub fn it_each[A, T < Termination, $ R]( name: string, rows: List[A], ignore: string? = .None, expect_panic: string? = .None, timeout: Duration? = .None, body: fn!(A) -> T $ R, ) -> void $ R  Registers one test case for each element of `rows`, named `name[i]`, which runs `body` with that element.
std.testing.it_prop  pub fn it_prop[T < Arbitrary & Clone & Debug, R < Termination, $ Q]( name: string, ignore: string? = .None, expect_panic: string? = .None, timeout: Duration? = .None, cases: usize = 100, shrink: usize = 500, examples: List[T] = [], prop: fn!(T) -> R $ Q, ) -> void $ Q  Registers a property test: the body runs on many generated values of `T` and must hold for all of them.
std.testing.it_prop_with  pub fn it_prop_with[T < Clone & Debug, R < Termination, $ Q]( name: string, gen: fn(&mut Choices) -> T, ignore: string? = .None, expect_panic: string? = .None, timeout: Duration? = .None, cases: usize = 100, shrink: usize = 500, examples: List[T] = [], prop: fn!(T) -> R $ Q, ) -> void $ Q  Registers a property test whose inputs come from `gen`, a function over `std.testing.Choices`.
std.testing.assert  pub fn assert(condition: bool, reason: string = "") -> void  Fails the test when `condition` is false.
std.testing.assert_equal  pub fn assert_equal[T < Eq & Debug](actual: T, expected: T, reason: string = "") -> void  Fails the test when `actual` and `expected` differ, and shows both.
std.testing.snapshot  pub fn snapshot(text: string, expect: string = "") -> void  Compares `text` with `expect`, written in the source, and fails on a difference.
std.testing.snapshot_file  pub fn snapshot_file(text: string) -> void $ TestRunner  Compares `text` with the snapshot file the runner names for this test case.
std.testing.hd_run  pub fn hd_run!(command: Command) -> ProcessOutput $ Process  Runs a program of the package, such as an executable or task, and returns its output and exit status.
std.testing.temp_dir  pub fn temp_dir() -> Path $ TestRunner  Returns a fresh, empty directory that belongs to this test case alone.
std.testing.skip  pub fn skip(reason: string) -> never $ TestRunner  Ends the running test with an ignored outcome and `reason`.
std.testing.commands  pub fn commands[M, C < Copy]( c: &mut Choices, max: usize, initial: M, next: fn(&mut Choices, &M) -> C?, advance: fn(&M, &C) -> M, ) -> List[C]  Draws a bounded history of commands, advancing a model as it goes.
std.testing.With  pub struct With[F]  The typed fact type of `@arbitrary.with(gen)`: it holds the generator `gen`.
std.testing.with  pub fn with[F, G < Fn(&mut Choices) -> F & 'static](gen: G) -> With[F]  Returns the `@arbitrary.with(gen)` fact: the member is drawn by `gen` instead of its type's `Arbitrary`.
