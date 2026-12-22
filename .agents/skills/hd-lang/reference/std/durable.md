# Module `std.durable`

Durable steps: functions whose results a run keeps, so a resumed run does not repeat them.

std.durable.Step  pub struct Step  The fact that `@step` attaches to a step function.
std.durable.step  pub fn step() -> Step  The `@step` decorator: it makes a `!` function or method a step.
std.durable.step_do  pub fn step_do![T < Wire, $ R](name: string, body: fn!() -> T + Wire $ R) -> T $ R  Runs `body` as one step named `name`, and returns its result.
std.durable.step_key  pub fn step_key() -> string?  Returns the key of the running step, as `RUN/NAME/COUNT`, or `.None` outside a step of a durable run.
