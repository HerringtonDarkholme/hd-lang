# Module `std.testing.engine`

The property-test engine that `hd test` runs beside the test module.

std.testing.engine.TestEngine  pub trait TestEngine  The host capability of the property engine: the host's input for one step, and the engine's answer.
std.testing.engine.PropertySpec  pub struct PropertySpec  A property the engine starts: its caps and example count, which its first execution reports, its base seed, its saved regression file, and what the test command says about it.
std.testing.engine.CaseRecord  pub struct CaseRecord  How one run of a case ended, as the host saw it: the request it ran, `.None` when it never asked for one; its draw buffer's bytes, header first, `.None` when the heap could not be read; whether it trapped or exited nonzero; whether it found no case left to run; its panic; its trap's frames, innermost first, each `function << 32 | offset`; its input's text; and whether it ran in an instance an earlier run had used.
std.testing.engine.BatchResult  pub struct BatchResult  How a batch of generated cases ended: the cases that passed, and the run that stopped it, `.None` when every case passed.
std.testing.engine.PropertyReport  pub struct PropertyReport  A property's report: the record the test command judges.
std.testing.engine.RunRequest  pub struct RunRequest  A case to run: its request, whether it needs a fresh instance, whether the host keeps the run that just ended (each kept run is numbered from 0, in order), and the report to give if the worker stops before shrinking ends.
std.testing.engine.EngineInput  pub enum EngineInput  One input of a step.
std.testing.engine.EngineStep  pub enum EngineStep  The engine's answer: a case to run, a batch of generated cases, or the property's report.
