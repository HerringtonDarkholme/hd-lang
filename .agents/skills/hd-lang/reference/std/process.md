# Module `std.process`

Start other programs and wait for them, and the exit status a program
returns.

Use it to run a tool and read its output: `git`, a compiler, a converter.
Arguments are passed as a list, never through a shell, so there is no
quoting to get wrong.

## Choosing an API

Describe the program with a [`Command`], then:

- [`Command.run`] waits and returns its output; most programs need only this.
- [`Command.status`] lets the program use the terminal.
- [`Command.spawn`] keeps working while it runs, talking to it through pipes.

To find files, read the environment or talk to a server, use `std.fs`,
`std.host` or `std.net` instead of a subprocess.

## Effects and tests

A function that starts a program declares `$ Process`.

- A program run by `hd` gets the real thing, with permission to start each
  program.
- In a test, [`ScriptedProcess`] answers from replies you queue and records
  each command it was asked to run.

## Examples

```hd
use std.process.{Process, ProcessError, ProcessOutput, ScriptedProcess, Command}

fn current_branch!() -> Result[string, ProcessError] $ Process:
    output := Command::new("git").args(["rev-parse", "--abbrev-ref", "HEAD"]).run!()?.ok()?
    .Ok(output.stdout.trim())

git := ScriptedProcess::new()
git.reply("git", .Ok(ProcessOutput { stdout: "main\n" }))
$.with(Process=git):
    assert_equal(current_branch!(), .Ok("main"))
assert_equal(git.received().len(), 1)
```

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

What a finished program left behind: its output text, its exit status and
its name.

A program that started and exited with a non-zero status is still an `.Ok`
result from [`Command.run`]. Check [`status`], or call [`ProcessOutput.ok`] to turn a non-zero
status into an error. If a signal ended the program, `signal` holds it and
[`status`] is 128 plus the signal number. For output that may not be UTF-8,
use [`Command.output_bytes`].

### Examples

```hd
use std.process.ProcessOutput

output := ProcessOutput { stdout: "hello\n", status: 3, program: "tool" }
assert_equal(output.stdout.trim(), "hello")
assert(output.ok().is_err())
```

<a id="ProcessOutput.stdout"></a>
### `ProcessOutput.stdout`

```hd
pub stdout: string = ""
```

The text captured from the program's standard output.

<a id="ProcessOutput.stderr"></a>
### `ProcessOutput.stderr`

```hd
pub stderr: string = ""
```

The text captured from the program's standard error.

<a id="ProcessOutput.status"></a>
### `ProcessOutput.status`

```hd
pub status: i32 = 0
```

The status the program exited with; non-zero is still an ordinary `.Ok`; 128 plus the signal when a signal ended it.

<a id="ProcessOutput.signal"></a>
### `ProcessOutput.signal`

```hd
pub signal: i32? = .None
```

The signal that ended the program, or `.None` when it exited by itself.

<a id="ProcessOutput.program"></a>
### `ProcessOutput.program`

```hd
pub program: string = ""
```

The program named by the command, or empty for a literal without one.

`impl ProcessOutput`

<h3 id="ProcessOutput.ok"><code>pub fn ok(self) -&gt; Result[ProcessOutput, ProcessError]</code></h3>

Returns the output when the exit status is zero, or an error that
carries it.

Use it after [`Command.run`] when any non-zero exit means failure. The
error message includes the program name, the status and the last line of
its standard error.

#### Errors

#### Errors

Returns `.Err(.Exited(output))` for a non-zero status.

#### Examples

```hd
use std.process.{ProcessError, ProcessOutput}

good := ProcessOutput { stdout: "ok" }
bad := ProcessOutput { stderr: "boom\n", status: 1, program: "tool" }
assert_equal(good.ok().unwrap().stdout, "ok")
assert_equal(bad.ok(), .Err(ProcessError.Exited(bad)))
```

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

A finished program's output kept as raw bytes, not decoded as text.

Get one from [`Command.output_bytes`] when the program writes binary data,
such as an image or an archive.

### Examples

```hd
use std.process.ProcessOutputBytes

bytes := ProcessOutputBytes { stdout: [137, 80, 78, 71] }
assert_equal(bytes.stdout.len(), 4)
assert_equal(bytes.status, 0)
```

<a id="StdioSource"></a>
## `StdioSource`

```hd
pub struct StdioSource:
    # private fields omitted
```

An opaque routed host resource, constructed through Stdio.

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

A program to start, with its arguments, environment, working directory and
input.

Build one with `Command::new` and chain the setters, then run it. [`run!`]
starts the program, waits, and returns its captured output. [`status!`] lets
the program use the terminal and returns only its exit status. `spawn!`
returns at once with a [`Child`]. The program name is looked up on the search
path, and each argument is passed as it is, with no shell and no quoting.

### Examples

```hd
use std.process.{Command, Process, ProcessError, ProcessOutput, ScriptedProcess}

fn lines_in!(text: string) -> Result[string, ProcessError] $ Process:
    out := Command::new("wc").arg("-l").stdin(text).run!()?
    .Ok(out.stdout.trim())

procs := ScriptedProcess::new()
procs.reply("wc", .Ok(ProcessOutput { stdout: "2\n" }))
$.with(Process=procs):
    assert_equal(lines_in!("a\nb\n"), .Ok("2"))
seen := procs.received()
assert_equal(&seen[0].stdin, &"a\nb\n")
```

<a id="Command.program"></a>
### `Command.program`

```hd
pub program: string
```

The program to start.

<a id="Command.args"></a>
### `Command.args`

```hd
pub args: List[string] = []
```

The arguments, each one item with no shell.

<a id="Command.env"></a>
### `Command.env`

```hd
pub env: List[(string, string?)] = []
```

Ordered child environment edits: Some sets a variable and None removes it.

<a id="Command.current_dir"></a>
### `Command.current_dir`

```hd
pub current_dir: Path? = .None
```

The directory the child starts in, or `.None` for the program's own.

<a id="Command.stdin"></a>
### `Command.stdin`

```hd
pub stdin: string = ""
```

The text written to the child's standard input.

<a id="Command.stdout"></a>
### `Command.stdout`

```hd
pub stdout: Stdio? = .None
```

An output destination, or the terminal operation's default.

<a id="Command.stderr"></a>
### `Command.stderr`

```hd
pub stderr: Stdio? = .None
```

An error destination, or the terminal operation's default.

<a id="Command.input"></a>
### `Command.input`

```hd
pub input: Stdio? = .None
```

Where `spawn!` connects standard input; unset inherits it. [`run!`] and [`status!`] ignore it.

<a id="Command.env_cleared"></a>
### `Command.env_cleared`

```hd
pub env_cleared: bool = false
```

Whether this command starts without inheriting the caller's environment.

<a id="Command.stdin_bytes"></a>
### `Command.stdin_bytes`

```hd
pub stdin_bytes: List[u8]? = .None
```

Raw input overrides [`Command.stdin`] when present; either setter clears the other kind.

`impl Command`

<h3 id="Command.new"><code>pub fn new(program: string) -&gt; *mut Command</code></h3>

Returns a command for `program` with no arguments and no input.

The child inherits the parent's environment and working directory until
you change them.

#### Examples

```hd
use std.process.Command

command := Command::new("ls")
assert_equal(command.program, "ls")
assert(command.args.is_empty())
```

<h3 id="Command.arg"><code>pub fn arg(*mut self, value: string) -&gt; *mut Command</code></h3>

Adds one argument and returns the command, so calls chain.

Each call adds exactly one argument, even when it contains spaces.

#### Examples

```hd
use std.process.Command

command := Command::new("git").arg("commit").arg("-m").arg("fix the build")
assert_equal(&command.args, &["commit", "-m", "fix the build"])
```

<h3 id="Command.args"><code>pub fn args(*mut self, values: List[string]) -&gt; *mut Command</code></h3>

Adds each of `values` as its own argument and returns the command.

#### Examples

```hd
use std.process.Command

command := Command::new("ls").args(["-l", "-a"])
assert_equal(&command.args, &["-l", "-a"])
```

<h3 id="Command.env"><code>pub fn env(*mut self, name: string, value: string) -&gt; *mut Command</code></h3>

Sets an environment variable for the child and returns the command.

Later calls win over earlier ones. The parent's environment is not
changed.

#### Examples

```hd
use std.process.Command

command := Command::new("tool").env("RUST_LOG", "debug")
assert_equal(command.env.len(), 1)
```

<h3 id="Command.envs"><code>pub fn envs(*mut self, values: List[(string, string)]) -&gt; *mut Command</code></h3>

Sets several environment variables, in order, and returns the command.

#### Examples

```hd
use std.process.Command

command := Command::new("tool").envs([("A", "1"), ("B", "2")])
assert_equal(command.env.len(), 2)
```

<h3 id="Command.env_remove"><code>pub fn env_remove(*mut self, name: string) -&gt; *mut Command</code></h3>

Removes an environment variable from the child, even an inherited one.

#### Examples

```hd
use std.process.Command

command := Command::new("tool").env_remove("HOME")
assert_equal(command.env.len(), 1)
```

<h3 id="Command.env_clear"><code>pub fn env_clear(*mut self) -&gt; *mut Command</code></h3>

Starts the child with an empty environment.

Use it for a reproducible run, then add what the program needs with
[`Command.env`]. It drops any earlier [`Command.env`] and [`Command.env_remove`] calls.

#### Examples

```hd
use std.process.Command

command := Command::new("tool").env("A", "1").env_clear().env("B", "2")
assert(command.env_cleared)
assert_equal(command.env.len(), 1)
```

<h3 id="Command.current_dir"><code>pub fn current_dir(*mut self, dir: Path) -&gt; *mut Command</code></h3>

Sets the directory the child starts in and returns the command.

#### Examples

```hd
use std.path.Path
use std.process.Command

command := Command::new("make").current_dir(Path("build"))
assert_equal(command.current_dir, .Some(Path("build")))
```

<h3 id="Command.stdin"><code>pub fn stdin(*mut self, text: string) -&gt; *mut Command</code></h3>

Sets the text written to the child's standard input and returns the
command.

The input is sent in full, then the pipe is closed, so the child sees
the end of its input. For binary data, use [`Command.stdin_bytes`].

#### Examples

```hd
use std.process.Command

command := Command::new("sort").stdin("b\na\n")
assert_equal(command.stdin, "b\na\n")
```

<h3 id="Command.stdin_bytes"><code>pub fn stdin_bytes(*mut self, bytes: List[u8]) -&gt; *mut Command</code></h3>

Sets raw bytes as the child's standard input and returns the command.

It replaces any earlier text or byte input.

#### Examples

```hd
use std.process.Command

command := Command::new("gzip").stdin_bytes([1, 2, 3])
assert(command.stdin_bytes.is_some())
```

<h3 id="Command.stdout"><code>pub fn stdout(*mut self, to: Stdio) -&gt; *mut Command</code></h3>

Sets where the child's standard output goes and returns the command.

[`run!`] captures output by default. Use `.Null` to discard it, or
`.Append(path)` to add it to a file.

#### Examples

```hd
use std.process.{Command, Stdio}

command := Command::new("make").stdout(Stdio.Null)
assert_equal(command.stdout, .Some(Stdio.Null))
```

<h3 id="Command.stderr"><code>pub fn stderr(*mut self, to: Stdio) -&gt; *mut Command</code></h3>

Sets where the child's standard error goes and returns the command.

Use `.Stdout` to merge the error text into the output, so one string has
both in order.

#### Examples

```hd
use std.process.{Command, Stdio}

command := Command::new("make").stderr(Stdio.Stdout)
assert_equal(command.stderr, .Some(Stdio.Stdout))
```

<h3 id="Command.run"><code>pub fn run!(&amp;mut self) -&gt; Result[ProcessOutput, ProcessError] $ Process</code></h3>

Starts the program, waits for it to exit, and returns its captured
output.

Use it for a tool whose output you want to read. A non-zero exit is
still an `.Ok`: check [`status`], or call [`ProcessOutput.ok`] to turn it
into an error. The call suspends only this task, so other tasks keep
running.

#### Errors

Returns a [`ProcessError`] when the program cannot be started, such as
`.NotFound` or `.NotGranted`.

#### Examples

```hd
use std.process.{Command, Process, ProcessError, ProcessOutput, ScriptedProcess}

fn version!() -> Result[string, ProcessError] $ Process:
    out := Command::new("tool").arg("--version").run!()?
    .Ok(out.stdout.trim())

procs := ScriptedProcess::new()
procs.reply("tool", .Ok(ProcessOutput { stdout: "tool 1.2\n" }))
$.with(Process=procs):
    assert_equal(version!(), .Ok("tool 1.2"))
```

<h3 id="Command.output_bytes"><code>pub fn output_bytes!(&amp;mut self) -&gt; Result[ProcessOutputBytes, ProcessError] $ Process</code></h3>

Runs like [`run!`] but returns standard output and error as raw bytes.

Use it when the program writes binary data. [`run!`] decodes its output as
text.

#### Errors

Returns a [`ProcessError`] when the program cannot be started.

#### Examples

```hd
use std.process.{Command, Process, ProcessError, ProcessOutput, ScriptedProcess}

fn png!() -> Result[usize, ProcessError] $ Process:
    out := Command::new("render").output_bytes!()?
    .Ok(out.stdout.len())

procs := ScriptedProcess::new()
procs.reply("render", .Ok(ProcessOutput { stdout: "abc" }))
$.with(Process=procs):
    assert_equal(png!(), .Ok(3))
```

<h3 id="Command.input"><code>pub fn input(*mut self, from: Stdio) -&gt; *mut Command</code></h3>

Sets where [`Command.spawn`] connects the child's standard input and returns the
command.

Use `.Piped` to write to the child yourself through [`Child.take_stdin`].
[`run!`] and [`status!`] ignore it, since they send [`Command.stdin`] instead.

#### Examples

```hd
use std.process.{Command, Stdio}

command := Command::new("cat").input(Stdio.Piped)
assert_equal(command.input, .Some(Stdio.Piped))
```

<h3 id="Command.spawn"><code>pub fn spawn!(&amp;mut self) -&gt; Result[Child, ProcessError] $ Process</code></h3>

Starts the program and returns at once with a [`Child`] that you control.

Use it for a long-running program, or to feed it input while reading its
output. Streams you do not set are inherited. Dropping the [`Child`] kills
the program and its process group, so call `wait!` to let it finish.

#### Errors

Returns a [`ProcessError`] when the program cannot be started.

#### Examples

```hd
use std.process.{Command, Process, ProcessError, ScriptedChild, ScriptedProcess, Stdio}

fn first_line!() -> Result[string, ProcessError] $ Process:
    child := Command::new("tool").stdout(Stdio.Piped).spawn!()?
    out := child.wait!()?
    .Ok(out.stdout.trim())

procs := ScriptedProcess::new()
procs.reply_spawn("tool", ScriptedChild { stdout: "ready\n" })
$.with(Process=procs):
    assert_equal(first_line!(), .Ok("ready"))
```

<h3 id="Command.status"><code>pub fn status!(&amp;mut self) -&gt; Result[i32, ProcessError] $ Process</code></h3>

Runs the program with its streams as configured and returns the exit
status.

Use it when the program should talk to the terminal, such as an editor,
and you only need to know how it ended. Streams you do not set are
inherited.

#### Errors

Returns a [`ProcessError`] when the program cannot be started.

#### Examples

```hd
use std.process.{Command, Process, ProcessError, ScriptedProcess}

fn build!() -> Result[i32, ProcessError] $ Process:
    Command::new("make").arg("all").status!()

procs := ScriptedProcess::new()
procs.reply_status("make", .Ok(0))
$.with(Process=procs):
    assert_equal(build!(), .Ok(0))
```

<a id="Child"></a>
## `Child`

```hd
pub struct Child:
    # private fields omitted
```

A running child process, returned by [`Command.spawn`].

Use it to write to the child, read its output, ask whether it has exited, or
stop it. Call `wait!` to close its input, collect its output and get the
exit status. Dropping a `Child` kills its process group, so a child never
outlives the code that started it.

### Examples

```hd
use std.process.{Command, Process, ScriptedChild, ScriptedProcess, Stdio}

procs := ScriptedProcess::new()
procs.reply_spawn("job", ScriptedChild { stdout: "done\n", status: 0 })
$.with(Process=procs):
    child := Command::new("job").stdout(Stdio.Piped).spawn!().unwrap()
    out := child.wait!().unwrap()
    assert_equal(out.stdout, "done\n")
```

`impl Child`

<h3 id="Child.id"><code>pub fn id(&amp;self) -&gt; u32</code></h3>

Returns the child's process id.

#### Examples

```hd
use std.process.{Command, Process, ScriptedChild, ScriptedProcess}

procs := ScriptedProcess::new()
procs.reply_spawn("job", ScriptedChild {})
$.with(Process=procs):
    child := Command::new("job").spawn!().unwrap()
    assert(child.id() > 0)
```

<h3 id="Child.take_stdin"><code>pub fn take_stdin(&amp;mut self) -&gt; (*mut dyn ChildStdin)?</code></h3>

Takes the child's input pipe, once.

It is there only if the command was built with `input(.Piped)`. Write to
it, then close it so the child sees the end of its input.

#### Examples

```hd
use std.process.{Command, Process, ScriptedChild, ScriptedProcess, Stdio}

procs := ScriptedProcess::new()
procs.reply_spawn("cat", ScriptedChild {})
$.with(Process=procs):
    let mut child = Command::new("cat").input(Stdio.Piped).spawn!().unwrap()
    assert(child.take_stdin().is_some())
    assert(child.take_stdin().is_none())
```

<h3 id="Child.take_stdout"><code>pub fn take_stdout(&amp;mut self) -&gt; (*mut dyn ChildOutput)?</code></h3>

Takes the child's output pipe, once.

It is there only if the command was built with `stdout(.Piped)`. Read it
while the child runs, for output you want line by line.

#### Examples

```hd
use std.process.{Command, Process, ScriptedChild, ScriptedProcess, Stdio}

procs := ScriptedProcess::new()
procs.reply_spawn("tool", ScriptedChild { stdout: "x" })
$.with(Process=procs):
    let mut child = Command::new("tool").stdout(Stdio.Piped).spawn!().unwrap()
    assert(child.take_stdout().is_some())
```

<h3 id="Child.take_stderr"><code>pub fn take_stderr(&amp;mut self) -&gt; (*mut dyn ChildOutput)?</code></h3>

Takes the child's error pipe, once.

It is there only if the command was built with `stderr(.Piped)`.

#### Examples

```hd
use std.process.{Command, Process, ScriptedChild, ScriptedProcess, Stdio}

procs := ScriptedProcess::new()
procs.reply_spawn("tool", ScriptedChild { stderr: "warn" })
$.with(Process=procs):
    let mut child = Command::new("tool").stderr(Stdio.Piped).spawn!().unwrap()
    assert(child.take_stderr().is_some())
```

<h3 id="Child.kill"><code>pub fn kill(&amp;mut self) -&gt; void</code></h3>

Stops the child and its process group at once, without waiting for it.

Use it to end a program that will not finish. Call [`Child.wait`] afterwards if
you need to know it has gone.

#### Examples

```hd
use std.process.{ChildEnd, Command, Process, ScriptedChild, ScriptedProcess}

procs := ScriptedProcess::new()
procs.reply_spawn("server", ScriptedChild { runs_until_killed: true })
$.with(Process=procs):
    let mut child = Command::new("server").spawn!().unwrap()
    child.kill()
assert_equal(procs.spawned()[0].ended, ChildEnd.Killed)
```

<h3 id="Child.terminate"><code>pub fn terminate(&amp;mut self) -&gt; void</code></h3>

Asks the child's process group to stop, without waiting for it.

On Unix this sends `SIGTERM`, which the program can catch to clean up.
Use it before [`Child.kill`].

#### Examples

```hd
use std.process.{ChildEnd, Command, Process, ScriptedChild, ScriptedProcess}

procs := ScriptedProcess::new()
procs.reply_spawn("server", ScriptedChild { runs_until_killed: true })
$.with(Process=procs):
    let mut child = Command::new("server").spawn!().unwrap()
    child.terminate()
assert_equal(procs.spawned()[0].ended, ChildEnd.Killed)
```

<h3 id="Child.try_wait"><code>pub fn try_wait!(&amp;mut self) -&gt; Result[i32?, ProcessError]</code></h3>

Checks whether the child has exited, without waiting for it.

It returns `.Some(status)` when it has, and `.None` while it is still
running. It does not close the input, collect output or use up the
[`Child`].

#### Errors

Returns a [`ProcessError`] when the status cannot be read.

#### Examples

```hd
use std.process.{Command, Process, ScriptedChild, ScriptedProcess}

procs := ScriptedProcess::new()
procs.reply_spawn("server", ScriptedChild { runs_until_killed: true })
$.with(Process=procs):
    let mut child = Command::new("server").spawn!().unwrap()
    assert_equal(child.try_wait!(), .Ok(.None))
```

<h3 id="Child.wait"><code>pub fn wait!(self) -&gt; Result[ProcessOutput, ProcessError]</code></h3>

Closes the child's input, collects its output and waits for it to exit.

Use it to finish a spawned child. A non-zero status is still an `.Ok`.

#### Errors

#### Errors

Returns a [`ProcessError`] when waiting fails.

#### Examples

```hd
use std.process.{Command, Process, ScriptedChild, ScriptedProcess}

procs := ScriptedProcess::new()
procs.reply_spawn("job", ScriptedChild { stdout: "out", status: 3 })
$.with(Process=procs):
    child := Command::new("job").spawn!().unwrap()
    out := child.wait!().unwrap()
    assert_equal(out.status, 3)
```

<a id="ScriptedProcess"></a>
## `ScriptedProcess`

```hd
pub struct ScriptedProcess:
    pub process_id: u32 = 0
    # private fields omitted
```

The test [`Process`] provider: it answers from queued replies and records
every command.

Install it with `$.with(Process=procs)`. Queue an answer per program with
[`ScriptedProcess.reply`], [`ScriptedProcess.reply_status`], [`ScriptedProcess.reply_spawn`] or [`ScriptedProcess.reply_which`]. When a queue runs
out, the last answer repeats. A program with no reply is `NotFound`. Read
back what was asked with [`ScriptedProcess.received`], [`ScriptedProcess.received_status`], [`ScriptedProcess.received_which`] and
[`ScriptedProcess.spawned`]. Nothing is started, so tests are fast and need no real tools.

### Examples

```hd
use std.process.{Command, Process, ProcessError, ProcessOutput, ScriptedProcess}

fn greet!() -> Result[string, ProcessError] $ Process:
    out := Command::new("echo").arg("hi").run!()?
    .Ok(out.stdout)

procs := ScriptedProcess::new()
procs.reply("echo", .Ok(ProcessOutput { stdout: "hi\n" }))
$.with(Process=procs):
    assert_equal(greet!(), .Ok("hi\n"))
seen := procs.received()
assert_equal(&seen[0].args, &["hi"])
```

<a id="ScriptedProcess.process_id"></a>
### `ScriptedProcess.process_id`

```hd
pub process_id: u32 = 0
```

The deterministic id returned by this provider; zero by default.

`impl ScriptedProcess`

<h3 id="ScriptedProcess.new"><code>pub fn new() -&gt; *mut ScriptedProcess</code></h3>

Returns a provider with no replies and no recorded commands.

#### Examples

```hd
use std.process.ScriptedProcess

procs := ScriptedProcess::new()
assert(procs.received().is_empty())
```

<h3 id="ScriptedProcess.reply"><code>pub fn reply(&amp;mut self, program: string, result: Result[ProcessOutput, ProcessError]) -&gt; void</code></h3>

Queues `result` as the next answer for `program`.

Each [`run!`] of that program takes the next answer. Once the queue is
empty, the last answer repeats. Queue an `.Err(.NotFound(..))` to test a
missing tool.

#### Examples

```hd
use std.process.{Command, Process, ProcessOutput, ScriptedProcess}

procs := ScriptedProcess::new()
procs.reply("tool", .Ok(ProcessOutput { stdout: "one" }))
procs.reply("tool", .Ok(ProcessOutput { stdout: "two" }))
$.with(Process=procs):
    first := Command::new("tool").run!().unwrap().stdout
    second := Command::new("tool").run!().unwrap().stdout
    third := Command::new("tool").run!().unwrap().stdout
    assert_equal((first, second, third), ("one", "two", "two"))
```

<h3 id="ScriptedProcess.reply_status"><code>pub fn reply_status(&amp;mut self, program: string, result: Result[i32, ProcessError]) -&gt; void</code></h3>

Queues an answer for [`status!`] of `program`.

As with [`ScriptedProcess.reply`], the last answer repeats once the queue is empty.

#### Examples

```hd
use std.process.{Command, Process, ScriptedProcess}

procs := ScriptedProcess::new()
procs.reply_status("make", .Ok(2))
$.with(Process=procs):
    assert_equal(Command::new("make").status!(), .Ok(2))
```

<h3 id="ScriptedProcess.reply_spawn"><code>pub fn reply_spawn(&amp;mut self, program: string, child: ScriptedChild) -&gt; void</code></h3>

Queues a scripted child for the next `spawn!` of `program`.

Describe what the child writes and how it ends with a [`ScriptedChild`].
Once the queue is empty, the last child is used again.

#### Examples

```hd
use std.process.{Command, Process, ScriptedChild, ScriptedProcess, Stdio}

procs := ScriptedProcess::new()
procs.reply_spawn("server", ScriptedChild { stdout: "listening\n", status: 0 })
$.with(Process=procs):
    child := Command::new("server").stdout(Stdio.Piped).spawn!().unwrap()
    out := child.wait!().unwrap()
    assert_equal(out.stdout, "listening\n")
```

<h3 id="ScriptedProcess.spawned"><code>pub fn spawned(&amp;self) -&gt; List[SpawnRecord]</code></h3>

Returns every spawned child, in order, with its command, input and how
it ended.

Use it to check that a program was started with the right arguments and
was waited for or killed.

#### Examples

```hd
use std.process.{ChildEnd, Command, Process, ScriptedChild, ScriptedProcess}

procs := ScriptedProcess::new()
procs.reply_spawn("job", ScriptedChild {})
$.with(Process=procs):
    child := Command::new("job").arg("run").spawn!().unwrap()
    _ := child.wait!().unwrap()
records := procs.spawned()
assert_equal(&records[0].command.args, &["run"])
assert_equal(records[0].ended, ChildEnd.Waited)
```

<h3 id="ScriptedProcess.received_status"><code>pub fn received_status(&amp;self) -&gt; List[Command]</code></h3>

Returns the commands run with [`status!`], including ones that failed to
start, in order.

#### Examples

```hd
use std.process.{Command, Process, ScriptedProcess}

procs := ScriptedProcess::new()
procs.reply_status("make", .Ok(0))
$.with(Process=procs):
    _ := Command::new("make").arg("test").status!()
seen := procs.received_status()
assert_equal(&seen[0].args, &["test"])
```

<h3 id="ScriptedProcess.reply_which"><code>pub fn reply_which(&amp;mut self, name: string, result: Result[Path?, ProcessError]) -&gt; void</code></h3>

Queues an answer for a [`which!`] lookup of `name`.

The last answer repeats. A name with no reply is reported as not found.

#### Examples

```hd
use std.path.Path
use std.process.{Process, ScriptedProcess, which}

procs := ScriptedProcess::new()
procs.reply_which("node", .Ok(.Some(Path("/usr/bin/node"))))
$.with(Process=procs):
    assert_equal(which!("node"), .Ok(.Some(Path("/usr/bin/node"))))
    assert_equal(which!("other"), .Ok(.None))
```

<h3 id="ScriptedProcess.received_which"><code>pub fn received_which(&amp;self) -&gt; List[string]</code></h3>

Returns the program names looked up with [`which!`], in order.

#### Examples

```hd
use std.process.{Process, ScriptedProcess, which}

procs := ScriptedProcess::new()
$.with(Process=procs):
    _ := which!("git")
assert_equal(procs.received_which(), ["git"])
```

<h3 id="ScriptedProcess.received"><code>pub fn received(&amp;self) -&gt; List[Command]</code></h3>

Returns the commands run with [`run!`], in order, including those answered
with `NotFound`.

Use it to check the arguments, environment and input your code built.

#### Examples

```hd
use std.process.{Command, Process, ScriptedProcess}

procs := ScriptedProcess::new()
$.with(Process=procs):
    _ := Command::new("git").arg("status").run!()
seen := procs.received()
assert_equal(&seen[0].program, &"git")
assert_equal(&seen[0].args, &["status"])
```

<a id="ScriptedChild"></a>
## `ScriptedChild`

```hd
pub struct ScriptedChild:
    pub stdout: string = ""
    pub stderr: string = ""
    pub status: i32 = 0
    pub runs_until_killed: bool = false
```

One scripted child for [`ScriptedProcess.reply_spawn`].

Set what it writes to standard output and standard error and the status it
exits with. Set `runs_until_killed` for a server that never exits by itself,
so a test can check that your code kills it.

### Examples

```hd
use std.process.ScriptedChild

child := ScriptedChild { stdout: "ready\n", status: 0, runs_until_killed: true }
assert(child.runs_until_killed)
```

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

What the test provider saw of one spawned child.

It holds the [`Command`], the text written to the child's standard input, and
how the child ended. Read it from [`ScriptedProcess.spawned`].

### Examples

```hd
use std.process.{ChildEnd, Command, Process, ScriptedChild, ScriptedProcess}

procs := ScriptedProcess::new()
procs.reply_spawn("job", ScriptedChild {})
$.with(Process=procs):
    child := Command::new("job").spawn!().unwrap()
    _ := child.wait!().unwrap()
records := procs.spawned()
assert_equal(&records[0].command.program, &"job")
assert_equal(&records[0].ended, &ChildEnd.Waited)
```

<a id="ProcessError"></a>
## `ProcessError`

```hd
@error
pub enum ProcessError:
    @error("program not found: ${program}")
    NotFound(program: string)
    @error("permission denied: ${program}")
    PermissionDenied(program: string)
    @error("program not granted")
    NotGranted
    @error("$message")
    Other(message: string)
    @error("${exited_message(output)}")
    Exited(output: ProcessOutput)
    @error("output path not granted: ${path}")
    OutputNotGranted(path: string)
```

Why a program could not run, or why a run counts as failed.

`NotFound` and `PermissionDenied` name the program. `NotGranted` means the
program was not given permission to start programs. `Exited` carries the
output of a program that ended with a non-zero status, and appears when you
call [`ProcessOutput.ok`] or the free function [`run!`]. `Other` carries any
other reason as a message.

### Examples

```hd
use std.process.{Command, Process, ProcessError, ScriptedProcess}

fn try_tool!() -> bool $ Process:
    match Command::new("no-such-tool").run!():
        .Err(.NotFound(_)) => true
        _ => false

procs := ScriptedProcess::new()
$.with(Process=procs):
    assert(try_tool!())
```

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

Where a child's standard stream goes, or where its input comes from.

`Inherit` shares the parent's stream, `Null` discards or empties it,
`Append` adds to a file, `Piped` gives you a pipe to read or write, and
`Stdout` (for standard error only) merges the two. Set one with
[`Command.stdout`], [`Command.stderr`] or [`Command.input`].

### Examples

```hd
use std.process.{Command, Stdio}

command := Command::new("tool").stdout(Stdio.Null).stderr(Stdio.Stdout)
assert_equal(command.stdout, .Some(Stdio.Null))
assert_equal(command.stderr, .Some(Stdio.Stdout))
```

`impl Stdio`

<h3 id="Stdio.from"><code>pub fn from(source: &amp;dyn File) -&gt; Result[Stdio, IoError]</code></h3>

Routes an open host file; ordinary providers have no transferable host handle.

<h3 id="Stdio.from_stdin"><code>pub fn from_stdin(source: &amp;dyn ChildStdin) -&gt; Result[Stdio, IoError]</code></h3>

Routes a child input pipe as the new child's output destination.

<h3 id="Stdio.from_output"><code>pub fn from_output(source: &amp;dyn ChildOutput) -&gt; Result[Stdio, IoError]</code></h3>

Routes a child output pipe as the new child's input source.

<a id="ChildEnd"></a>
## `ChildEnd`

```hd
pub enum ChildEnd:
    Running
    Waited
    Killed
    Dropped
```

How a scripted child ended, as a test reads it back from [`SpawnRecord`].

`Waited` means `wait!` finished it, `Killed` means `kill` or `terminate`
ended it, `Dropped` means the [`Child`] was dropped without waiting, and
`Running` means it is still going.

### Examples

```hd
use std.process.ChildEnd

assert(ChildEnd.Waited != ChildEnd.Killed)
```

<a id="Termination"></a>
## `Termination`

```hd
pub trait Termination:
    fn report(self) -> ExitCode
```

What a `main` may return: `void`, an [`ExitCode`], or a `Result` whose error is reported.

You rarely name it. Write `fn main() -> Result[void, MyError]` and the
error is printed and the program exits with a failure status.


<h3 id="Termination.report"><code>fn report(self) -&gt; ExitCode</code></h3>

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

The capability to start programs and wait for them.

A function that starts a program declares `$ Process`. Most code uses
[`Command`] and the free functions, which call the installed provider.
Implement the trait only to provide a different way to run programs.

### Examples

```hd
use std.process.{Command, Process, ProcessOutput, ScriptedProcess}

fn today!() -> string $ Process:
    Command::new("date").run!().unwrap().stdout

procs := ScriptedProcess::new()
procs.reply("date", .Ok(ProcessOutput { stdout: "monday" }))
$.with(Process=procs):
    assert_equal(today!(), "monday")
```

<h3 id="Process.id"><code>fn id(&amp;self) -&gt; u32</code></h3>

The current process id, or the id supplied by a deterministic provider.

<h3 id="Process.run"><code>fn run!(&amp;mut self, command: Command) -&gt; Result[ProcessOutput, ProcessError]</code></h3>

<h3 id="Process.output_bytes"><code>fn output_bytes!(&amp;mut self, command: Command) -&gt; Result[ProcessOutputBytes, ProcessError]</code></h3>

The compatibility default encodes a text provider's output; hosts capture bytes directly.

<h3 id="Process.status"><code>fn status!(&amp;mut self, command: Command) -&gt; Result[i32, ProcessError]</code></h3>

<h3 id="Process.which"><code>fn which!(&amp;mut self, name: string) -&gt; Result[Path?, ProcessError]</code></h3>

Resolves without starting; the compatibility default has no known program.

<h3 id="Process.spawn"><code>fn spawn!(&amp;mut self, command: Command) -&gt; Result[*mut dyn ChildProcess, ProcessError]</code></h3>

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

The provider's handle to one started child, which [`Child`] owns.

Implement it only when writing a [`Process`] provider.

<h3 id="ChildProcess.id"><code>fn id(&amp;mut self) -&gt; u32</code></h3>

<h3 id="ChildProcess.kill"><code>fn kill(&amp;mut self) -&gt; void</code></h3>

<h3 id="ChildProcess.terminate"><code>fn terminate(&amp;mut self) -&gt; void</code></h3>

<h3 id="ChildProcess.wait"><code>fn wait!(&amp;mut self) -&gt; Result[ProcessOutput, ProcessError]</code></h3>

<h3 id="ChildProcess.try_wait"><code>fn try_wait!(&amp;mut self) -&gt; Result[i32?, ProcessError]</code></h3>

<h3 id="ChildProcess.take_stdin"><code>fn take_stdin(&amp;mut self) -&gt; (*mut dyn ChildStdin)?</code></h3>

<h3 id="ChildProcess.take_stdout"><code>fn take_stdout(&amp;mut self) -&gt; (*mut dyn ChildOutput)?</code></h3>

<h3 id="ChildProcess.take_stderr"><code>fn take_stderr(&amp;mut self) -&gt; (*mut dyn ChildOutput)?</code></h3>

<h3 id="ChildProcess.release"><code>fn release(&amp;mut self) -&gt; void</code></h3>

<a id="ChildStdin"></a>
## `ChildStdin`

```hd
pub trait ChildStdin < Write:
    fn host_handle(&self) -> u64?
    fn close(&mut self) -> void
```

A child's input pipe, a [`Write`] sink.

Close it to end the child's input.

<h3 id="ChildStdin.host_handle"><code>fn host_handle(&amp;self) -&gt; u64?</code></h3>

An opaque host resource id, not an operating-system descriptor; ordinary providers return None.

<h3 id="ChildStdin.close"><code>fn close(&amp;mut self) -&gt; void</code></h3>

<a id="ChildOutput"></a>
## `ChildOutput`

```hd
pub trait ChildOutput < Read:
    fn host_handle(&self) -> u64?
```

A child's output or error pipe, a [`Read`] source that ends when the child closes it.

<h3 id="ChildOutput.host_handle"><code>fn host_handle(&amp;self) -&gt; u64?</code></h3>

An opaque host resource id, not an operating-system descriptor; ordinary providers return None.

<a id="ExitCode"></a>
## `ExitCode`

```hd
pub type ExitCode(u8)
```

The exit status a `main` returns: a small number the process ends with.

By convention `0` means success and any other value means failure. Return it
from `main` to choose the status. Returning `void` exits with `0`, and
returning an error from a `Result` exits with a failure status.

### Examples

```hd
use std.process.{ExitCode, Termination}

fn check(ok: bool) -> ExitCode:
    if ok: ExitCode(0) else: ExitCode(2)

assert_equal(check(true), ExitCode(0))
assert_equal(check(false), ExitCode(2))
```

<a id="status"></a>
## `status`

```hd
pub fn status!(command: Command) -> Result[i32, ProcessError] $ Process
```

Runs `command` with its streams as configured and returns the exit status.

It is the function form of `Command.status!`.

### Errors

Returns a [`ProcessError`] when the program cannot be started.

### Examples

```hd
use std.process.{Command, Process, ProcessError, ScriptedProcess, status}

fn check!() -> Result[i32, ProcessError] $ Process:
    status!(Command { program: "true" })

procs := ScriptedProcess::new()
procs.reply_status("true", .Ok(0))
$.with(Process=procs):
    assert_equal(check!(), .Ok(0))
```

<a id="id"></a>
## `id`

```hd
pub fn id() -> u32 $ Process
```

Returns the id of the current process.

Use it for log lines or temporary file names. A [`ScriptedProcess`] returns
the `process_id` it was given, zero by default.

### Examples

```hd
use std.process.{Process, ScriptedProcess, id}

fn who!() -> u32 $ Process:
    id()

procs := ScriptedProcess::new()
procs.process_id = 4242
$.with(Process=procs):
    assert_equal(who!(), 4242)
```

<a id="which"></a>
## `which`

```hd
pub fn which!(name: string) -> Result[Path?, ProcessError] $ Process
```

Looks up a program on the search path without starting it.

Use it to check that a tool is installed before you depend on it. It returns
`.None` when no such program is found.

### Errors

Returns a [`ProcessError`] when the lookup is not allowed.

### Examples

```hd
use std.path.Path
use std.process.{Process, ProcessError, ScriptedProcess, which}

fn has_git!() -> bool $ Process:
    which!("git").unwrap().is_some()

procs := ScriptedProcess::new()
procs.reply_which("git", .Ok(.Some(Path("/usr/bin/git"))))
$.with(Process=procs):
    assert(has_git!())
```

<a id="run"></a>
## `run`

```hd
pub fn run!(command: Command) -> Result[ProcessOutput, ProcessError] $ Process
```

Runs `command` and treats a non-zero exit as an error, keeping the whole
output.

Use it when failure of the tool means failure of your function.

### Errors

Returns a [`ProcessError`] when the program cannot be started, or
`.Exited(output)` for a non-zero status.

### Errors

Unlike [`Command.run`], which returns `.Ok` for any exit status, this returns
`.Err(.Exited(output))`, and the output is inside the error.

### Examples

```hd
use std.process.{Command, Process, ProcessError, ProcessOutput, ScriptedProcess, run}

fn compile!() -> Result[string, ProcessError] $ Process:
    out := run!(Command { program: "cc" })?
    .Ok(out.stdout)

procs := ScriptedProcess::new()
procs.reply("cc", .Ok(ProcessOutput { stderr: "bad\n", status: 1, program: "cc" }))
$.with(Process=procs):
    assert(compile!().is_err())
```

Reference: [std.process](https://herringtondarkholme.github.io/hd-lang/std/process.html)
