# Module `std.process`

Processes: exit status, subprocesses through `Command`, and the test provider `ScriptedProcess`.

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

`impl ProcessOutput`

<h3 id="ProcessOutput.ok"><code>pub fn ok(self) -&gt; Result[ProcessOutput, ProcessError]</code></h3>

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

`impl Command`

<h3 id="Command.new"><code>pub fn new(program: string) -&gt; *mut Command</code></h3>

Returns a command for `program` with no arguments, no environment, the program's own directory, and no standard input.
See [std-process.command.new-ref](spec/std/process.md#r-std-process.command.new-ref).

<h3 id="Command.arg"><code>pub fn arg(*mut self, value: string) -&gt; *mut Command</code></h3>

Appends one argument and returns the command, so calls chain.
See [std-process.command.arg-ref](spec/std/process.md#r-std-process.command.arg-ref).

<h3 id="Command.args"><code>pub fn args(*mut self, values: List[string]) -&gt; *mut Command</code></h3>

Appends each of `values` as its own argument and returns the command.
See [std-process.command.args-ref](spec/std/process.md#r-std-process.command.args-ref).

<h3 id="Command.env"><code>pub fn env(*mut self, name: string, value: string) -&gt; *mut Command</code></h3>

Appends one environment pair and returns the command.
See [std-process.command.env-set](spec/std/process.md#r-std-process.command.env-set).

<h3 id="Command.envs"><code>pub fn envs(*mut self, values: List[(string, string)]) -&gt; *mut Command</code></h3>

Appends each environment setting in order and returns the same command reference.
See [std-process.command.envs](spec/std/process.md#r-std-process.command.envs).

<h3 id="Command.env_remove"><code>pub fn env_remove(*mut self, name: string) -&gt; *mut Command</code></h3>

Removes a child environment variable, including an inherited value.
See [std-process.command.env-remove](spec/std/process.md#r-std-process.command.env-remove).

<h3 id="Command.env_clear"><code>pub fn env_clear(*mut self) -&gt; *mut Command</code></h3>

Clears earlier edits and starts the child without inherited variables.
See [std-process.command.env-clear](spec/std/process.md#r-std-process.command.env-clear).

<h3 id="Command.current_dir"><code>pub fn current_dir(*mut self, dir: Path) -&gt; *mut Command</code></h3>

Sets the directory the child starts in and returns the command.
See [std-process.command.current-dir-ref](spec/std/process.md#r-std-process.command.current-dir-ref).

<h3 id="Command.stdin"><code>pub fn stdin(*mut self, text: string) -&gt; *mut Command</code></h3>

Sets the text written to the child's standard input and returns the command.
See [std-process.command.stdin-ref](spec/std/process.md#r-std-process.command.stdin-ref).

<h3 id="Command.stdin_bytes"><code>pub fn stdin_bytes(*mut self, bytes: List[u8]) -&gt; *mut Command</code></h3>

Sets raw standard input, superseding the previous text or byte input.
See [std-process.command.stdin-bytes](spec/std/process.md#r-std-process.command.stdin-bytes).

<h3 id="Command.stdout"><code>pub fn stdout(*mut self, to: Stdio) -&gt; *mut Command</code></h3>

Sets the child's output destination and returns this command.
See [std-process.command.stdout-ref](spec/std/process.md#r-std-process.command.stdout-ref).

<h3 id="Command.stderr"><code>pub fn stderr(*mut self, to: Stdio) -&gt; *mut Command</code></h3>

Sets the child's error destination and returns this command.
See [std-process.command.stderr-ref](spec/std/process.md#r-std-process.command.stderr-ref).

<h3 id="Command.run"><code>pub fn run!(&amp;mut self) -&gt; Result[ProcessOutput, ProcessError] $ Process</code></h3>

Starts the program through the covering `Process` provider, waits for it to exit, and returns its output.
See [std-process.command.run](spec/std/process.md#r-std-process.command.run).

<h3 id="Command.output_bytes"><code>pub fn output_bytes!(&amp;mut self) -&gt; Result[ProcessOutputBytes, ProcessError] $ Process</code></h3>

Captures stdout and stderr exactly as bytes, preserving all other command behavior.
See [std-process.output-bytes.command](spec/std/process.md#r-std-process.output-bytes.command).

<h3 id="Command.input"><code>pub fn input(*mut self, from: Stdio) -&gt; *mut Command</code></h3>

Sets where `spawn!` connects the child's standard input and returns this command.
See [std-process.command.input](spec/std/process.md#r-std-process.command.input).

<h3 id="Command.spawn"><code>pub fn spawn!(&amp;mut self) -&gt; Result[Child, ProcessError] $ Process</code></h3>

Starts the program through the covering provider and returns at once; unset streams are inherited.
See [std-process.spawn](spec/std/process.md#r-std-process.spawn).

<h3 id="Command.status"><code>pub fn status!(&amp;mut self) -&gt; Result[i32, ProcessError] $ Process</code></h3>

Runs with the configured standard streams and returns the exit status.
See [std-process.command.status](spec/std/process.md#r-std-process.command.status).

<a id="Child"></a>
## `Child`

```hd
pub struct Child:
    # private fields omitted
```

A running child process. Dropping it kills the child's process group; `wait!` consumes it.
See [std-process.child.decl](spec/std/process.md#r-std-process.child.decl).

`impl Child`

<h3 id="Child.id"><code>pub fn id(&amp;self) -&gt; u32</code></h3>

The operating system's process id, or the fake's number.
See [std-process.child.id](spec/std/process.md#r-std-process.child.id).

<h3 id="Child.take_stdin"><code>pub fn take_stdin(&amp;mut self) -&gt; (*mut dyn ChildStdin)?</code></h3>

Takes the pipe of a child spawned with `input(.Piped)`, once.
See [std-process.child.take](spec/std/process.md#r-std-process.child.take).

<h3 id="Child.take_stdout"><code>pub fn take_stdout(&amp;mut self) -&gt; (*mut dyn ChildOutput)?</code></h3>

Takes the pipe of a child spawned with `stdout(.Piped)`, once.
See [std-process.child.take](spec/std/process.md#r-std-process.child.take).

<h3 id="Child.take_stderr"><code>pub fn take_stderr(&amp;mut self) -&gt; (*mut dyn ChildOutput)?</code></h3>

Takes the pipe of a child spawned with `stderr(.Piped)`, once.
See [std-process.child.take](spec/std/process.md#r-std-process.child.take).

<h3 id="Child.kill"><code>pub fn kill(&amp;mut self) -&gt; void</code></h3>

Sends the kill to the child's process group and returns without waiting.
See [std-process.child.kill](spec/std/process.md#r-std-process.child.kill).

<h3 id="Child.terminate"><code>pub fn terminate(&amp;mut self) -&gt; void</code></h3>

Requests termination of the child group without waiting; Unix children may handle SIGTERM.
See [std-process.child.terminate](spec/std/process.md#r-std-process.child.terminate).

<h3 id="Child.try_wait"><code>pub fn try_wait!(&amp;mut self) -&gt; Result[i32?, ProcessError]</code></h3>

Polls exit status without closing input, collecting output, or consuming the child.
See [std-process.child.try-wait](spec/std/process.md#r-std-process.child.try-wait).

<h3 id="Child.wait"><code>pub fn wait!(self) -&gt; Result[ProcessOutput, ProcessError]</code></h3>

Closes standard input, reads each pipe still attached to its end, waits for the exit, and returns the output.
See [std-process.child.wait](spec/std/process.md#r-std-process.child.wait).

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

`impl ScriptedProcess`

<h3 id="ScriptedProcess.new"><code>pub fn new() -&gt; *mut ScriptedProcess</code></h3>

Returns a provider with no replies and no recorded commands.
See [std-process.scripted.empty-ref](spec/std/process.md#r-std-process.scripted.empty-ref).

<h3 id="ScriptedProcess.reply"><code>pub fn reply(&amp;mut self, program: string, result: Result[ProcessOutput, ProcessError]) -&gt; void</code></h3>

Queues `result` as the next answer for `program`; once the queue runs out, its last answer repeats.
See [std-process.scripted.reply-ref](spec/std/process.md#r-std-process.scripted.reply-ref).

<h3 id="ScriptedProcess.reply_status"><code>pub fn reply_status(&amp;mut self, program: string, result: Result[i32, ProcessError]) -&gt; void</code></h3>

Queues an inherited-stdio status answer, repeating the last answer.
See [std-process.scripted.status](spec/std/process.md#r-std-process.scripted.status).

<h3 id="ScriptedProcess.reply_spawn"><code>pub fn reply_spawn(&amp;mut self, program: string, child: ScriptedChild) -&gt; void</code></h3>

Queues `child` as the next one `spawn!` of `program` starts; once the queue runs out, its last child repeats.
See [std-process.scripted.spawn](spec/std/process.md#r-std-process.scripted.spawn).

<h3 id="ScriptedProcess.spawned"><code>pub fn spawned(&amp;self) -&gt; List[SpawnRecord]</code></h3>

Every spawned child in order: its command, what it read, and how it ended.
See [std-process.scripted.spawned](spec/std/process.md#r-std-process.scripted.spawned).

<h3 id="ScriptedProcess.received_status"><code>pub fn received_status(&amp;self) -&gt; List[Command]</code></h3>

The inherited-stdio commands, including failed starts, in call order.
See [std-process.scripted.status](spec/std/process.md#r-std-process.scripted.status).

<h3 id="ScriptedProcess.reply_which"><code>pub fn reply_which(&amp;mut self, name: string, result: Result[Path?, ProcessError]) -&gt; void</code></h3>

Queues a lookup answer, repeating its last value until more are supplied.

<h3 id="ScriptedProcess.received_which"><code>pub fn received_which(&amp;self) -&gt; List[string]</code></h3>

The program names looked up, including missing and refused answers.

<h3 id="ScriptedProcess.received"><code>pub fn received(&amp;self) -&gt; List[Command]</code></h3>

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

`impl Stdio`

<h3 id="Stdio.from"><code>pub fn from(source: &amp;dyn File) -&gt; Result[Stdio, IoError]</code></h3>

Routes an open host file; ordinary providers have no transferable host handle.
See [std-process.stdio.from](spec/std/process.md#r-std-process.stdio.from).

<h3 id="Stdio.from_stdin"><code>pub fn from_stdin(source: &amp;dyn ChildStdin) -&gt; Result[Stdio, IoError]</code></h3>

Routes a child input pipe as the new child's output destination.
See [std-process.stdio.from-stdin](spec/std/process.md#r-std-process.stdio.from-stdin).

<h3 id="Stdio.from_output"><code>pub fn from_output(source: &amp;dyn ChildOutput) -&gt; Result[Stdio, IoError]</code></h3>

Routes a child output pipe as the new child's input source.
See [std-process.stdio.from-output](spec/std/process.md#r-std-process.stdio.from-output).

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

<a id="Termination"></a>
## `Termination`

```hd
pub trait Termination:
    fn report(self) -> ExitCode
```

What a `main` may return: `void`, an `ExitCode`, or a `Result` whose error is reported.
See [module.entry.termination](spec/lang/10-modules.md#r-module.entry.termination).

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

<h3 id="Process.id"><code>fn id(&amp;self) -&gt; u32</code></h3>

The current process id, or the id supplied by a deterministic provider.
See [std-process.current-id.method](spec/std/process.md#r-std-process.current-id.method).

<h3 id="Process.output_bytes"><code>fn output_bytes!(&amp;mut self, command: Command) -&gt; Result[ProcessOutputBytes, ProcessError]</code></h3>

The compatibility default encodes a text provider's output; hosts capture bytes directly.
See [std-process.output-bytes.provider](spec/std/process.md#r-std-process.output-bytes.provider).

<h3 id="Process.which"><code>fn which!(&amp;mut self, name: string) -&gt; Result[Path?, ProcessError]</code></h3>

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

<h3 id="ChildStdin.host_handle"><code>fn host_handle(&amp;self) -&gt; u64?</code></h3>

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

<h3 id="ChildOutput.host_handle"><code>fn host_handle(&amp;self) -&gt; u64?</code></h3>

An opaque host resource id, not an operating-system descriptor; ordinary providers return None.
See [std-process.pipe.host-handle](spec/std/process.md#r-std-process.pipe.host-handle).

<a id="ExitCode"></a>
## `ExitCode`

```hd
pub type ExitCode(u8)
```

The exit status a `main` returns: a small integer the process exits with.
See [module.entry.exit-code](spec/lang/10-modules.md#r-module.entry.exit-code).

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

Reference: [std.process](spec/std/process.md)
