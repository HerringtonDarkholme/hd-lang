# Module `std.process`

Processes: exit status, subprocesses through `Command`, and the test provider `ScriptedProcess`.

## Structs

- [`ProcessOutput`](#ProcessOutput): What `run!` returns for a started program: its output, exit status, and program name.
- [`ProcessOutputBytes`](#ProcessOutputBytes): A captured process result whose output bytes have not been decoded as UTF-8.
- [`StdioSource`](#StdioSource): An opaque routed host resource, constructed through Stdio.
- [`Command`](#Command): A program to start with its arguments, environment, working directory, and standard input.
- [`Child`](#Child): A running child process.
- [`ScriptedProcess`](#ScriptedProcess): The deterministic `Process` provider: it answers each program from queued results and records each command, with no host access.
- [`ScriptedChild`](#ScriptedChild): One scripted child for `spawn!`: what it writes to each pipe, then how it ends.
- [`SpawnRecord`](#SpawnRecord): What the fake saw of one spawned child: its command, the bytes written to its standard input, and how it ended.

## Enums

- [`ProcessError`](#ProcessError): Why a program did not start: not found or denied (each naming the program), not granted, or another reason with a message.
- [`Stdio`](#Stdio): A command stream destination: inherited, discarded, appended, piped, or standard error merged into standard output.
- [`ChildEnd`](#ChildEnd): How a scripted child's life ended, as a test reads it back.

## Traits

- [`Termination`](#Termination): What a `main` may return: `void`, an `ExitCode`, or a `Result` whose error is reported.
- [`Process`](#Process): The host capability to start a program, and wait for it to exit.
- [`ChildProcess`](#ChildProcess): The provider's handle of one started child, which `Child` owns.
- [`ChildStdin`](#ChildStdin): A child's standard input pipe: a `Write` sink; `close` ends the child's input.
- [`ChildOutput`](#ChildOutput): A child's standard output or error pipe: a `Read` source, empty at the child's end of output.

## Type Aliases

- [`ExitCode`](#ExitCode): The exit status a `main` returns: a small integer the process exits with.

## Functions

- [`status`](#status): Runs a command with its configured standard streams and returns its exit status.
- [`id`](#id): Returns the current process id through the covering Process provider.
- [`which`](#which): Resolves a program through the covering Process provider without starting it.
- [`run`](#run): Runs a command and rejects a nonzero exit while preserving its complete output.

<a id="ExitCode"></a>
## `ExitCode`

```hd
pub type ExitCode(u8)
```

The exit status a `main` returns: a small integer the process exits with.
See [module.entry.exit-code](spec/lang/10-modules.md#r-module.entry.exit-code).

<a id="Termination"></a>
## `Termination`

```hd
pub trait Termination:
    fn report(self) -> ExitCode
```

What a `main` may return: `void`, an `ExitCode`, or a `Result` whose error is reported.
See [module.entry.termination](spec/lang/10-modules.md#r-module.entry.termination).

<a id="ProcessOutput"></a>
## `ProcessOutput`

```hd
pub struct ProcessOutput:
    pub stdout: string = ""
    pub stderr: string = ""
    pub status: i32 = 0
    pub signal: i32? = .None
    pub program: string = ""
```

What `run!` returns for a started program: its output, exit status, and program name.
See [module.process.named-output](spec/lang/10-modules.md#r-module.process.named-output).

<a id="ProcessOutput.stdout"></a>
### `ProcessOutput.stdout`

```hd
pub stdout: string = ""
```

The text captured from the program's standard output.
See [module.process.named-output](spec/lang/10-modules.md#r-module.process.named-output).

<a id="ProcessOutput.stderr"></a>
### `ProcessOutput.stderr`

```hd
pub stderr: string = ""
```

The text captured from the program's standard error.
See [module.process.named-output](spec/lang/10-modules.md#r-module.process.named-output).

<a id="ProcessOutput.status"></a>
### `ProcessOutput.status`

```hd
pub status: i32 = 0
```

The status the program exited with; non-zero is still an ordinary `.Ok`; 128 plus the signal when a signal ended it.
See [module.process.nonzero-ok](spec/lang/10-modules.md#r-module.process.nonzero-ok).

<a id="ProcessOutput.signal"></a>
### `ProcessOutput.signal`

```hd
pub signal: i32? = .None
```

The signal that ended the program, or `.None` when it exited by itself.
See [std-process.output.signal](spec/std/process.md#r-std-process.output.signal).

<a id="ProcessOutput.program"></a>
### `ProcessOutput.program`

```hd
pub program: string = ""
```

The program named by the command, or empty for a literal without one.
See [module.process.output-program](spec/lang/10-modules.md#r-module.process.output-program).

<a id="ProcessOutput.ok"></a>
### `ProcessOutput.ok`

```hd
pub fn ok(self) -> Result[ProcessOutput, ProcessError]
```

Returns the complete output on zero status, or Exited carrying it on nonzero status.
See [std-process.output.ok](spec/std/process.md#r-std-process.output.ok).

<a id="ProcessOutputBytes"></a>
## `ProcessOutputBytes`

```hd
pub struct ProcessOutputBytes:
    pub stdout: List[u8] = []
    pub stderr: List[u8] = []
    pub status: i32 = 0
    pub signal: i32? = .None
    pub program: string = ""
```

A captured process result whose output bytes have not been decoded as UTF-8.
See [std-process.output-bytes.decl](spec/std/process.md#r-std-process.output-bytes.decl).

<a id="ProcessError"></a>
## `ProcessError`

```hd
pub enum ProcessError:
    NotFound(program: string)
    PermissionDenied(program: string)
    NotGranted
    Other(message: string)
    Exited(output: ProcessOutput)
    OutputNotGranted(path: string)
```

Why a program did not start: not found or denied (each naming the program), not granted, or another reason with a message.
See [module.process.decl-struct](spec/lang/10-modules.md#r-module.process.decl-struct).

<a id="Stdio"></a>
## `Stdio`

```hd
pub enum Stdio:
    Inherit
    Null
    Append(path: Path)
    Piped
    Stdout
    Handle(source: StdioSource)
```

A command stream destination: inherited, discarded, appended, piped, or standard error merged into standard output.
See [std-process.stdio.output-destinations](spec/std/process.md#r-std-process.stdio.output-destinations).

<a id="Stdio.from"></a>
### `Stdio.from`

```hd
pub fn from(source: &dyn File) -> Result[Stdio, IoError]
```

Routes an open host file; ordinary providers have no transferable host handle.
See [std-process.stdio.from](spec/std/process.md#r-std-process.stdio.from).

<a id="Stdio.from_stdin"></a>
### `Stdio.from_stdin`

```hd
pub fn from_stdin(source: &dyn ChildStdin) -> Result[Stdio, IoError]
```

Routes a child input pipe as the new child's output destination.
See [std-process.stdio.from-stdin](spec/std/process.md#r-std-process.stdio.from-stdin).

<a id="Stdio.from_output"></a>
### `Stdio.from_output`

```hd
pub fn from_output(source: &dyn ChildOutput) -> Result[Stdio, IoError]
```

Routes a child output pipe as the new child's input source.
See [std-process.stdio.from-output](spec/std/process.md#r-std-process.stdio.from-output).

<a id="StdioSource"></a>
## `StdioSource`

```hd
pub struct StdioSource:
    # private fields omitted
```

An opaque routed host resource, constructed through Stdio.
See [std-process.stdio.source](spec/std/process.md#r-std-process.stdio.source).

<a id="Command"></a>
## `Command`

```hd
pub struct Command:
    pub program: string
    pub args: List[string] = []
    pub env: List[(string, string?)] = []
    pub current_dir: Path? = .None
    pub stdin: string = ""
    pub stdout: Stdio? = .None
    pub stderr: Stdio? = .None
    pub input: Stdio? = .None
    pub env_cleared: bool = false
    pub stdin_bytes: List[u8]? = .None
```

A program to start with its arguments, environment, working directory, and standard input. `run!` starts it.
See [module.process.decl-struct](spec/lang/10-modules.md#r-module.process.decl-struct).

<a id="Command.program"></a>
### `Command.program`

```hd
pub program: string
```

The program to start.
See [module.process.run-command](spec/lang/10-modules.md#r-module.process.run-command).

<a id="Command.args"></a>
### `Command.args`

```hd
pub args: List[string] = []
```

The arguments, each one item with no shell.
See [module.process.args-no-shell](spec/lang/10-modules.md#r-module.process.args-no-shell).

<a id="Command.env"></a>
### `Command.env`

```hd
pub env: List[(string, string?)] = []
```

Ordered child environment edits: Some sets a variable and None removes it.
See [module.process.environment-edits](spec/lang/10-modules.md#r-module.process.environment-edits).

<a id="Command.current_dir"></a>
### `Command.current_dir`

```hd
pub current_dir: Path? = .None
```

The directory the child starts in, or `.None` for the program's own.
See [module.process.current-dir](spec/lang/10-modules.md#r-module.process.current-dir).

<a id="Command.stdin"></a>
### `Command.stdin`

```hd
pub stdin: string = ""
```

The text written to the child's standard input.
See [module.process.stdin](spec/lang/10-modules.md#r-module.process.stdin).

<a id="Command.stdout"></a>
### `Command.stdout`

```hd
pub stdout: Stdio? = .None
```

An output destination, or the terminal operation's default.
See [std-process.command.stdio-fields](spec/std/process.md#r-std-process.command.stdio-fields).

<a id="Command.stderr"></a>
### `Command.stderr`

```hd
pub stderr: Stdio? = .None
```

An error destination, or the terminal operation's default.
See [std-process.command.stdio-fields](spec/std/process.md#r-std-process.command.stdio-fields).

<a id="Command.input"></a>
### `Command.input`

```hd
pub input: Stdio? = .None
```

Where `spawn!` connects standard input; unset inherits it. `run!` and `status!` ignore it.
See [std-process.command.input](spec/std/process.md#r-std-process.command.input).

<a id="Command.env_cleared"></a>
### `Command.env_cleared`

```hd
pub env_cleared: bool = false
```

Whether this command starts without inheriting the caller's environment.
See [std-process.command.env-clear](spec/std/process.md#r-std-process.command.env-clear).

<a id="Command.stdin_bytes"></a>
### `Command.stdin_bytes`

```hd
pub stdin_bytes: List[u8]? = .None
```

Raw input overrides `stdin` when present; either setter clears the other kind.
See [std-process.command.stdin-bytes](spec/std/process.md#r-std-process.command.stdin-bytes).

<a id="Command.new"></a>
### `Command.new`

```hd
pub fn new(program: string) -> *mut Command
```

Returns a command for `program` with no arguments, no environment, the program's own directory, and no standard input.
See [std-process.command.new-ref](spec/std/process.md#r-std-process.command.new-ref).

<a id="Command.arg"></a>
### `Command.arg`

```hd
pub fn arg(*mut self, value: string) -> *mut Command
```

Appends one argument and returns the command, so calls chain.
See [std-process.command.arg-ref](spec/std/process.md#r-std-process.command.arg-ref).

<a id="Command.args"></a>
### `Command.args`

```hd
pub fn args(*mut self, values: List[string]) -> *mut Command
```

Appends each of `values` as its own argument and returns the command.
See [std-process.command.args-ref](spec/std/process.md#r-std-process.command.args-ref).

<a id="Command.env"></a>
### `Command.env`

```hd
pub fn env(*mut self, name: string, value: string) -> *mut Command
```

Appends one environment pair and returns the command.
See [std-process.command.env-set](spec/std/process.md#r-std-process.command.env-set).

<a id="Command.envs"></a>
### `Command.envs`

```hd
pub fn envs(*mut self, values: List[(string, string)]) -> *mut Command
```

Appends each environment setting in order and returns the same command reference.
See [std-process.command.envs](spec/std/process.md#r-std-process.command.envs).

<a id="Command.env_remove"></a>
### `Command.env_remove`

```hd
pub fn env_remove(*mut self, name: string) -> *mut Command
```

Removes a child environment variable, including an inherited value.
See [std-process.command.env-remove](spec/std/process.md#r-std-process.command.env-remove).

<a id="Command.env_clear"></a>
### `Command.env_clear`

```hd
pub fn env_clear(*mut self) -> *mut Command
```

Clears earlier edits and starts the child without inherited variables.
See [std-process.command.env-clear](spec/std/process.md#r-std-process.command.env-clear).

<a id="Command.current_dir"></a>
### `Command.current_dir`

```hd
pub fn current_dir(*mut self, dir: Path) -> *mut Command
```

Sets the directory the child starts in and returns the command.
See [std-process.command.current-dir-ref](spec/std/process.md#r-std-process.command.current-dir-ref).

<a id="Command.stdin"></a>
### `Command.stdin`

```hd
pub fn stdin(*mut self, text: string) -> *mut Command
```

Sets the text written to the child's standard input and returns the command.
See [std-process.command.stdin-ref](spec/std/process.md#r-std-process.command.stdin-ref).

<a id="Command.stdin_bytes"></a>
### `Command.stdin_bytes`

```hd
pub fn stdin_bytes(*mut self, bytes: List[u8]) -> *mut Command
```

Sets raw standard input, superseding the previous text or byte input.
See [std-process.command.stdin-bytes](spec/std/process.md#r-std-process.command.stdin-bytes).

<a id="Command.stdout"></a>
### `Command.stdout`

```hd
pub fn stdout(*mut self, to: Stdio) -> *mut Command
```

Sets the child's output destination and returns this command.
See [std-process.command.stdout-ref](spec/std/process.md#r-std-process.command.stdout-ref).

<a id="Command.stderr"></a>
### `Command.stderr`

```hd
pub fn stderr(*mut self, to: Stdio) -> *mut Command
```

Sets the child's error destination and returns this command.
See [std-process.command.stderr-ref](spec/std/process.md#r-std-process.command.stderr-ref).

<a id="Command.run"></a>
### `Command.run`

```hd
pub fn run!(&mut self) -> Result[ProcessOutput, ProcessError] $ Process
```

Starts the program through the covering `Process` provider, waits for it to exit, and returns its output.
See [std-process.command.run](spec/std/process.md#r-std-process.command.run).

<a id="Command.output_bytes"></a>
### `Command.output_bytes`

```hd
pub fn output_bytes!(&mut self) -> Result[ProcessOutputBytes, ProcessError] $ Process
```

Captures stdout and stderr exactly as bytes, preserving all other command behavior.
See [std-process.output-bytes.command](spec/std/process.md#r-std-process.output-bytes.command).

<a id="Command.input"></a>
### `Command.input`

```hd
pub fn input(*mut self, from: Stdio) -> *mut Command
```

Sets where `spawn!` connects the child's standard input and returns this command.
See [std-process.command.input](spec/std/process.md#r-std-process.command.input).

<a id="Command.spawn"></a>
### `Command.spawn`

```hd
pub fn spawn!(&mut self) -> Result[Child, ProcessError] $ Process
```

Starts the program through the covering provider and returns at once; unset streams are inherited.
See [std-process.spawn](spec/std/process.md#r-std-process.spawn).

<a id="Command.status"></a>
### `Command.status`

```hd
pub fn status!(&mut self) -> Result[i32, ProcessError] $ Process
```

Runs with the configured standard streams and returns the exit status.
See [std-process.command.status](spec/std/process.md#r-std-process.command.status).

<a id="Process"></a>
## `Process`

```hd
pub trait Process:
    fn id(&self) -> u32
    fn run!(&mut self, command: Command) -> Result[ProcessOutput, ProcessError]
    fn output_bytes!(&mut self, command: Command) -> Result[ProcessOutputBytes, ProcessError]
    fn status!(&mut self, command: Command) -> Result[i32, ProcessError]
    fn which!(&mut self, name: string) -> Result[Path?, ProcessError]
    fn spawn!(&mut self, command: Command) -> Result[*mut dyn ChildProcess, ProcessError]
```

The host capability to start a program, and wait for it to exit.
See [module.process.decl-struct](spec/lang/10-modules.md#r-module.process.decl-struct).

<a id="Process.id"></a>
### `Process.id`

```hd
fn id(&self) -> u32
```

The current process id, or the id supplied by a deterministic provider.
See [std-process.current-id.method](spec/std/process.md#r-std-process.current-id.method).

<a id="Process.output_bytes"></a>
### `Process.output_bytes`

```hd
fn output_bytes!(&mut self, command: Command) -> Result[ProcessOutputBytes, ProcessError]
```

The compatibility default encodes a text provider's output; hosts capture bytes directly.
See [std-process.output-bytes.provider](spec/std/process.md#r-std-process.output-bytes.provider).

<a id="Process.which"></a>
### `Process.which`

```hd
fn which!(&mut self, name: string) -> Result[Path?, ProcessError]
```

Resolves without starting; the compatibility default has no known program.
See [std-process.which.default](spec/std/process.md#r-std-process.which.default).

<a id="ChildProcess"></a>
## `ChildProcess`

```hd
pub trait ChildProcess:
    fn id(&mut self) -> u32
    fn kill(&mut self) -> void
    fn terminate(&mut self) -> void
    fn wait!(&mut self) -> Result[ProcessOutput, ProcessError]
    fn try_wait!(&mut self) -> Result[i32?, ProcessError]
    fn take_stdin(&mut self) -> (*mut dyn ChildStdin)?
    fn take_stdout(&mut self) -> (*mut dyn ChildOutput)?
    fn take_stderr(&mut self) -> (*mut dyn ChildOutput)?
    fn release(&mut self) -> void
```

The provider's handle of one started child, which `Child` owns.
See [std-process.child.provider](spec/std/process.md#r-std-process.child.provider).

<a id="ChildStdin"></a>
## `ChildStdin`

```hd
pub trait ChildStdin < Write:
    fn host_handle(&self) -> u64?
    fn close(&mut self) -> void
```

A child's standard input pipe: a `Write` sink; `close` ends the child's input.
See [std-process.pipe.stdin](spec/std/process.md#r-std-process.pipe.stdin).

<a id="ChildStdin.host_handle"></a>
### `ChildStdin.host_handle`

```hd
fn host_handle(&self) -> u64?
```

An opaque host resource id, not an operating-system descriptor; ordinary providers return None.
See [std-process.pipe.host-handle](spec/std/process.md#r-std-process.pipe.host-handle).

<a id="ChildOutput"></a>
## `ChildOutput`

```hd
pub trait ChildOutput < Read:
    fn host_handle(&self) -> u64?
```

A child's standard output or error pipe: a `Read` source, empty at the child's end of output.
See [std-process.pipe.output](spec/std/process.md#r-std-process.pipe.output).

<a id="ChildOutput.host_handle"></a>
### `ChildOutput.host_handle`

```hd
fn host_handle(&self) -> u64?
```

An opaque host resource id, not an operating-system descriptor; ordinary providers return None.
See [std-process.pipe.host-handle](spec/std/process.md#r-std-process.pipe.host-handle).

<a id="Child"></a>
## `Child`

```hd
pub struct Child:
    # private fields omitted
```

A running child process. Dropping it kills the child's process group; `wait!` consumes it.
See [std-process.child.decl](spec/std/process.md#r-std-process.child.decl).

<a id="Child.id"></a>
### `Child.id`

```hd
pub fn id(&self) -> u32
```

The operating system's process id, or the fake's number.
See [std-process.child.id](spec/std/process.md#r-std-process.child.id).

<a id="Child.take_stdin"></a>
### `Child.take_stdin`

```hd
pub fn take_stdin(&mut self) -> (*mut dyn ChildStdin)?
```

Takes the pipe of a child spawned with `input(.Piped)`, once.
See [std-process.child.take](spec/std/process.md#r-std-process.child.take).

<a id="Child.take_stdout"></a>
### `Child.take_stdout`

```hd
pub fn take_stdout(&mut self) -> (*mut dyn ChildOutput)?
```

Takes the pipe of a child spawned with `stdout(.Piped)`, once.
See [std-process.child.take](spec/std/process.md#r-std-process.child.take).

<a id="Child.take_stderr"></a>
### `Child.take_stderr`

```hd
pub fn take_stderr(&mut self) -> (*mut dyn ChildOutput)?
```

Takes the pipe of a child spawned with `stderr(.Piped)`, once.
See [std-process.child.take](spec/std/process.md#r-std-process.child.take).

<a id="Child.kill"></a>
### `Child.kill`

```hd
pub fn kill(&mut self) -> void
```

Sends the kill to the child's process group and returns without waiting.
See [std-process.child.kill](spec/std/process.md#r-std-process.child.kill).

<a id="Child.terminate"></a>
### `Child.terminate`

```hd
pub fn terminate(&mut self) -> void
```

Requests termination of the child group without waiting; Unix children may handle SIGTERM.
See [std-process.child.terminate](spec/std/process.md#r-std-process.child.terminate).

<a id="Child.try_wait"></a>
### `Child.try_wait`

```hd
pub fn try_wait!(&mut self) -> Result[i32?, ProcessError]
```

Polls exit status without closing input, collecting output, or consuming the child.
See [std-process.child.try-wait](spec/std/process.md#r-std-process.child.try-wait).

<a id="Child.wait"></a>
### `Child.wait`

```hd
pub fn wait!(self) -> Result[ProcessOutput, ProcessError]
```

Closes standard input, reads each pipe still attached to its end, waits for the exit, and returns the output.
See [std-process.child.wait](spec/std/process.md#r-std-process.child.wait).

<a id="status"></a>
## `status`

```hd
pub fn status!(command: Command) -> Result[i32, ProcessError] $ Process
```

Runs a command with its configured standard streams and returns its exit status.
See [std-process.command.status](spec/std/process.md#r-std-process.command.status).

<a id="id"></a>
## `id`

```hd
pub fn id() -> u32 $ Process
```

Returns the current process id through the covering Process provider.
See [std-process.current-id.helper](spec/std/process.md#r-std-process.current-id.helper).

<a id="which"></a>
## `which`

```hd
pub fn which!(name: string) -> Result[Path?, ProcessError] $ Process
```

Resolves a program through the covering Process provider without starting it.
See [std-process.which.helper](spec/std/process.md#r-std-process.which.helper).

<a id="run"></a>
## `run`

```hd
pub fn run!(command: Command) -> Result[ProcessOutput, ProcessError] $ Process
```

Runs a command and rejects a nonzero exit while preserving its complete output.
See [std-process.helper.run-checked](spec/std/process.md#r-std-process.helper.run-checked).

<a id="ScriptedProcess"></a>
## `ScriptedProcess`

```hd
pub struct ScriptedProcess:
    pub process_id: u32 = 0
    # private fields omitted
```

The deterministic `Process` provider: it answers each program from queued results and records each command, with no host access.
See [std-process.scripted.decl](spec/std/process.md#r-std-process.scripted.decl).

<a id="ScriptedProcess.process_id"></a>
### `ScriptedProcess.process_id`

```hd
pub process_id: u32 = 0
```

The deterministic id returned by this provider; zero by default.
See [std-process.current-id.scripted](spec/std/process.md#r-std-process.current-id.scripted).

<a id="ScriptedProcess.new"></a>
### `ScriptedProcess.new`

```hd
pub fn new() -> *mut ScriptedProcess
```

Returns a provider with no replies and no recorded commands.
See [std-process.scripted.empty-ref](spec/std/process.md#r-std-process.scripted.empty-ref).

<a id="ScriptedProcess.reply"></a>
### `ScriptedProcess.reply`

```hd
pub fn reply(&mut self, program: string, result: Result[ProcessOutput, ProcessError]) -> void
```

Queues `result` as the next answer for `program`; once the queue runs out, its last answer repeats.
See [std-process.scripted.reply-ref](spec/std/process.md#r-std-process.scripted.reply-ref).

<a id="ScriptedProcess.reply_status"></a>
### `ScriptedProcess.reply_status`

```hd
pub fn reply_status(&mut self, program: string, result: Result[i32, ProcessError]) -> void
```

Queues an inherited-stdio status answer, repeating the last answer.
See [std-process.scripted.status](spec/std/process.md#r-std-process.scripted.status).

<a id="ScriptedProcess.reply_spawn"></a>
### `ScriptedProcess.reply_spawn`

```hd
pub fn reply_spawn(&mut self, program: string, child: ScriptedChild) -> void
```

Queues `child` as the next one `spawn!` of `program` starts; once the queue runs out, its last child repeats.
See [std-process.scripted.spawn](spec/std/process.md#r-std-process.scripted.spawn).

<a id="ScriptedProcess.spawned"></a>
### `ScriptedProcess.spawned`

```hd
pub fn spawned(&self) -> List[SpawnRecord]
```

Every spawned child in order: its command, what it read, and how it ended.
See [std-process.scripted.spawned](spec/std/process.md#r-std-process.scripted.spawned).

<a id="ScriptedProcess.received_status"></a>
### `ScriptedProcess.received_status`

```hd
pub fn received_status(&self) -> List[Command]
```

The inherited-stdio commands, including failed starts, in call order.
See [std-process.scripted.status](spec/std/process.md#r-std-process.scripted.status).

<a id="ScriptedProcess.reply_which"></a>
### `ScriptedProcess.reply_which`

```hd
pub fn reply_which(&mut self, name: string, result: Result[Path?, ProcessError]) -> void
```

Queues a lookup answer, repeating its last value until more are supplied.

<a id="ScriptedProcess.received_which"></a>
### `ScriptedProcess.received_which`

```hd
pub fn received_which(&self) -> List[string]
```

The program names looked up, including missing and refused answers.

<a id="ScriptedProcess.received"></a>
### `ScriptedProcess.received`

```hd
pub fn received(&self) -> List[Command]
```

The commands the provider ran, in order, including those it answered with `NotFound`.
See [std-process.scripted.received-ref](spec/std/process.md#r-std-process.scripted.received-ref).

<a id="ScriptedChild"></a>
## `ScriptedChild`

```hd
pub struct ScriptedChild:
    pub stdout: string = ""
    pub stderr: string = ""
    pub status: i32 = 0
    pub runs_until_killed: bool = false
```

One scripted child for `spawn!`: what it writes to each pipe, then how it ends.
See [std-process.scripted.spawn](spec/std/process.md#r-std-process.scripted.spawn).

<a id="ScriptedChild.stdout"></a>
### `ScriptedChild.stdout`

```hd
pub stdout: string = ""
```

The bytes of its standard output, as text.

<a id="ScriptedChild.stderr"></a>
### `ScriptedChild.stderr`

```hd
pub stderr: string = ""
```

The bytes of its standard error, as text.

<a id="ScriptedChild.status"></a>
### `ScriptedChild.status`

```hd
pub status: i32 = 0
```

The status `wait!` reports when the child exits by itself.

<a id="ScriptedChild.runs_until_killed"></a>
### `ScriptedChild.runs_until_killed`

```hd
pub runs_until_killed: bool = false
```

A server that runs until it is killed, rather than exiting after its output.

<a id="ChildEnd"></a>
## `ChildEnd`

```hd
pub enum ChildEnd:
    Running
    Waited
    Killed
    Dropped
```

How a scripted child's life ended, as a test reads it back.
See [std-process.scripted.spawned](spec/std/process.md#r-std-process.scripted.spawned).

<a id="SpawnRecord"></a>
## `SpawnRecord`

```hd
pub struct SpawnRecord:
    pub command: Command
    pub stdin: string = ""
    pub ended: ChildEnd = ChildEnd.Running
```

What the fake saw of one spawned child: its command, the bytes written to its standard input, and how it ended.
See [std-process.scripted.spawned](spec/std/process.md#r-std-process.scripted.spawned).

Reference: [std.process](spec/std/process.md)
