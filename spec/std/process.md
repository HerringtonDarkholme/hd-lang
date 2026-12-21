# Process

Status: standard library specification draft.

This chapter defines the part of `std.process` that `lib/std` writes in
ordinary hd over the language tier:

- the `Display` text of `ProcessError`;
- the traits of `ExitCode` and `ProcessOutput`;
- the builder `Command` and its terminal `run!`;
- the test provider `ScriptedProcess`;
- the status a signal leaves, and what cancelling `run!` does.

The language tier keeps what the compiler and the test runner name:

| Item | Why it stays in the language tier |
| --- | --- |
| `ExitCode`, `Termination` | lang items that an entry point's result reports through ([Exit Status](../lang/10-modules.md#exit-status)) |
| `Process`, `Command`, `ProcessOutput`, `ProcessError` | the host capability trait that the test runner binds, and the values it takes and returns ([Processes](../lang/10-modules.md#processes)) |

## Process Errors

`ProcessError` says why a program did not start:

```text complete std/process/process-errors/process-error-display.hd
use std.process.ProcessError

fn explain(error: ProcessError) -> string:
    "cannot run the tool: ${error}"
```

| Rule | Variant | `Display` text |
| --- | --- | --- |
| r[std-process.error.display.not-found-named] Not found | `NotFound(program)` | `program not found: PROGRAM` |
| r[std-process.error.display.permission-named] Permission | `PermissionDenied(program)` | `permission denied: PROGRAM` |
| r[std-process.error.display.not-granted.plain] Not granted | `NotGranted` | `program not granted` |
| r[std-process.error.display.output-not-granted] Output path | `OutputNotGranted(path)` | `output path not granted: PATH` |
| r[std-process.error.display.other] Other | `Other(message)` | `message`, as written |
| r[std-process.error.display.exited-output] Exited | `Exited(output)` | `program PROGRAM exited with status STATUS`, with the stderr suffix below |

1. r[std-process.error.debug-output-fields] Its `Debug` writes the qualified variant and its argument, as `ProcessError.NotFound(program="git")` and `ProcessError.Other(message="x")`, `ProcessError.Exited(output=ProcessOutput { stdout: "", stderr: "boom", status: 2, program: "git" })`, and `NotGranted` alone, by [`std-format.debug.std-types.calls`](format.md#r-std-format.debug.std-types.calls).
2. r[std-process.error.equal] Two `ProcessError` values are equal when they are the same variant and their arguments, if any, are equal.
3. r[std-process.error.error] `ProcessError` implements `std.error.Error`, as [Standard Error Types](error.md#standard-error-types) requires.

> **Why.** `Exited` follows `Other`, so the host's variant tags keep their
> numbers. Hosts report every completed status as data; `ok()` performs
> the explicit check and retains the complete output. The host's message is the whole text of
> `Other`, as `FsError` keeps it. `NotFound` and `PermissionDenied` name the program, as
> `FsError.NotFound(path)` names its path, so a message such as
> `program not found: git` needs no caller to add the name.

## Exit Data

`ExitCode` and `ProcessOutput` are plain values, so they compare and print
like other std values:

```text complete std/process/exit-data/process-exit-data-eq.hd
use std.process.{ExitCode, ProcessOutput}

fn clean(output: ProcessOutput) -> bool:
    output == ProcessOutput { stdout: "", stderr: "", status: 0 }

fn same(left: ExitCode, right: ExitCode) -> bool:
    left == right
```

1. r[std-process.exit-code.eq] `ExitCode` implements `Eq`; two codes are equal when their `u8` values are.
2. r[std-process.output.eq-program] `ProcessOutput` implements `Eq`; two outputs are equal when `stdout`, `stderr`, `status`, and `program` are each equal.
3. r[std-process.debug-text] `ExitCode` and `ProcessOutput` implement `Debug`, by [`std-format.debug.std-types`](format.md#r-std-format.debug.std-types). An `ExitCode` writes its constructor call, as `ExitCode(0)`.

## Checking Output

```hd complete
use std.process.{ProcessError, ProcessOutput}

fn checked(output: ProcessOutput) -> Result[ProcessOutput, ProcessError]:
    output.ok()  # A nonzero status preserves the output in Exited
```

1. r[std-process.output.ok] `ProcessOutput.ok(self) -> Result[ProcessOutput, ProcessError]` returns `.Ok(self)` when `status` is zero.
2. r[std-process.output.ok-nonzero] For a nonzero status, it returns `.Err(ProcessError.Exited(self))` with every output field preserved.
3. r[std-process.error.exited-output] `ProcessError.Exited(output: ProcessOutput)` carries the complete output whose explicit check failed.
4. r[std-process.error.exited-last-line] Its `Display` appends `: LINE` when the last line of `output.stderr.lines()` is nonempty.
5. r[std-process.error.exited-empty-line] When that last line is empty or absent, the `Display` text has no stderr suffix.
6. r[std-process.error.exited-unnamed] An empty `output.program` omits `PROGRAM` and its following space from the message.
7. r[std-process.error.exited-no-args] The message never adds command arguments.
8. r[std-process.helper.run-checked] `pub fn run!(command: Command) -> Result[ProcessOutput, ProcessError] $ Process` calls the covering provider's `run!` and then checks its output with `ok()`.
9. r[std-process.helper.start-error] A provider's `.Err` passes through the free `run!` unchanged.

> **Why.** A status-neutral method lets a caller inspect an expected status
> directly. The explicit check and free helper retain failed output without
> storing command arguments in the error.

## Command

`Command` is the builder that `run!` starts a program from. It is a
struct that `Command::new` returns behind `*mut`. Each setter takes
`*mut self` and returns the reference, so calls chain on the one object,
and the one terminal `run!` starts the program:

```text type-fragment
use std.path.Path
use std.process.{Command, Process, ProcessError}

fn commit!(repo: Path) -> Result[string, ProcessError] $ Process:
    output := Command::new("git").args(["rev-parse", "--short", "HEAD"]).current_dir(repo).run!()?
    .Ok(output.stdout.trim())
```

1. r[std-process.command.decl-struct] `Command` is the struct type that [`module.process.decl-struct`](../lang/10-modules.md#r-module.process.decl-struct) declares, with public fields `program`, `args`, `env`, `current_dir`, and `stdin`. `std.process` gives it the methods below.
2. r[std-process.command.new-ref] `Command::new(program: string) -> *mut Command` returns a new object holding a command for `program` with no arguments, no environment edits, no `current_dir`, and an empty `stdin`.
3. r[std-process.command.arg-ref] `arg(*mut self, value: string) -> *mut Command` appends `value` to `args` as one item and returns the reference it was called through.
4. r[std-process.command.args-ref] `args(*mut self, values: List[string]) -> *mut Command` appends each item of `values` to `args`, in order, as its own item and returns the reference.
5. r[std-process.command.env-set] `env(*mut self, name: string, value: string) -> *mut Command` appends `(name, .Some(value))` to `env` and returns the reference.
6. r[std-process.command.current-dir-ref] `current_dir(*mut self, dir: Path) -> *mut Command` sets `current_dir` to `.Some(dir)`, replacing an earlier directory, and returns the reference.
7. r[std-process.command.stdin-ref] `stdin(*mut self, text: string) -> *mut Command` sets `stdin` to `text`, replacing an earlier text, and returns the reference. A command that gets no `stdin` call passes the empty string.
8. r[std-process.command.run] `run!(&mut self) -> Result[ProcessOutput, ProcessError] $ Process` passes `self.clone()` to `run!` on the covering `Process` provider, so a program need not write `$.use(Process)`. Its row is exactly `Process`, and it is a bang function, as the method it calls is.
9. r[std-process.stdin.unread] When the child exits or closes its standard input before reading all of `stdin`, the rest is dropped. The call still returns `.Ok` with the child's output and status.
10. r[std-process.stdin.start-failure] A failure to start the child returns `.Err`, even when `stdin` is nonempty.
11. r[std-process.command.eq-stdio] `Command` implements `Eq`; two commands are equal when every field, including `stdout` and `stderr`, is equal.
12. r[std-process.command.debug] `Command` implements `Debug`, by [`std-format.debug.std-types`](format.md#r-std-format.debug.std-types).
13. r[std-process.command.compare-ref] Two commands that `Command::new` returned are two counted references, so `==` between them is an error by [`ref.identity.no-equality`](../lang/13-values-and-references.md#r-ref.identity.no-equality). A program compares their values with `*left == *right`.
14. r[std-process.command.env-field] `Command.env` has type `List[(string, string?)]` and defaults to `[]`.
15. r[std-process.command.env-clear-field] `Command` has the public field `env_cleared: bool`, defaulting to `false`.
16. r[std-process.command.env-remove] `env_remove(*mut self, name: string) -> *mut Command` appends `(name, .None)` to `env` and returns the reference.
17. r[std-process.command.env-clear] `env_clear(*mut self) -> *mut Command` empties `env`, sets `env_cleared` to `true`, and returns the reference.
18. r[std-process.command.env-name-comparison] Environment names compare case-insensitively on Windows and exactly on other operating systems.
19. r[std-process.command.env-parent] A command's environment edits and clearing affect only its child, never its caller's environment.
20. r[std-process.command.envs] `envs(*mut self, values: List[(string, string)]) -> *mut Command` appends each pair as `(name, .Some(value))`, in order, and returns the same reference.
21. r[std-process.command.envs-edits] `envs` retains prior edits and `env_cleared`; an empty list leaves the command unchanged.

> **Why.** Rust's `Command` and Go's `exec.Cmd` carry the arguments, the
> environment, and the directory beside the program, so no call fixes one
> combination of them. Go's `exec.Command(...).Output()` and Python's
> `subprocess.run` take no stdin by default. A non-zero status stays `.Ok`,
> as [`module.process.nonzero-ok`](../lang/10-modules.md#r-module.process.nonzero-ok)
> says. `arg` and `env` append in place, in O(1), and the output text
> passes on without a copy. Removals and the clear flag follow Rust's
> `CommandEnv`: inherited and explicit settings share one edit model.

## Standard output destinations

A command can send its output straight to a log without buffering it in hd:

```text complete
use std.path.Path
use std.process.{Command, Process, ProcessError}

fn logged!(program: string, log: Path) -> Result[i32, ProcessError] $ Process:
    Command::new(program).stdout(.Append(log)).stderr(.Append(log)).status!()
```

1. r[std-process.stdio.output-destinations] `std.process.Stdio` is an `Eq` and `Debug` enum with variants `Inherit`, `Null`, `Append(path: Path)`, `Piped`, `Stdout`, and `Handle(source: StdioSource)`.
2. r[std-process.command.stdio-fields] `Command` has public fields `stdout: Stdio?` and `stderr: Stdio?`, each defaulting to `.None`.
3. r[std-process.command.stdout-ref] `stdout(*mut self, to: Stdio) -> *mut Command` replaces `stdout` with `.Some(to)` and returns the command reference.
4. r[std-process.command.stderr-ref] `stderr(*mut self, to: Stdio) -> *mut Command` replaces `stderr` with `.Some(to)` and returns the command reference.
5. r[std-process.stdio.run-default] The host's `run!` captures each output stream whose destination is unset.
6. r[std-process.stdio.inherit] `Inherit` sends the selected stream to the parent's corresponding stream.
7. r[std-process.stdio.null] `Null` discards the selected stream.
8. r[std-process.stdio.append] `Append(path)` opens `path` for append before starting the child and creates the file when missing.
9. r[std-process.stdio.append-live] Each child write reaches the append destination while the child runs, without buffering the stream in `ProcessOutput`.
10. r[std-process.stdio.shared-append] When both streams append to the same file, each write appends at the file's current end.
11. r[std-process.stdio.redirected-empty] A redirected stream, including `Inherit` and `Null`, has an empty corresponding string in `run!`'s `ProcessOutput`.
12. r[std-process.stdio.output-not-granted] An append path outside the program's `FsWrite` grant returns `.Err(ProcessError.OutputNotGranted(path))`, carrying the supplied path's text.
13. r[std-process.stdio.grant-before-open] Both output grants are checked before either destination is opened or the child starts.
14. r[std-process.stdio.refusal-order] When both append paths are ungranted, the error names the stdout path.
15. r[std-process.stdio.open-error] Other failures to open an output destination return `.Err(ProcessError.Other(message))` with a message naming the path, before the child starts.
16. r[std-process.stdio.piped] `Piped` hands the stream to the program as a pipe of the `Child` that `spawn!` returns. `run!` captures a `Piped` output as it captures an unset one, and `status!` ignores it.
16. r[std-process.scripted.stdio-recording] `ScriptedProcess` records each command's `stdout` and `stderr` destinations with its other fields.

> **Why.** Rust's `Stdio::inherit`, `Stdio::null`, and file-backed streams
> supply these destinations. Append paths complement existing-resource routing.
> Separate append-mode descriptors preserve the log and write at its current end.
> For a fresh log, truncate it explicitly with `write_text!` before starting the command.

## Scripted Process

`ScriptedProcess` is the deterministic `Process` provider. A test queues
the answers it needs, runs the code under test, and reads back the
commands that code started:

```text complete std/process/scripted-process/scripted-process.hd|std/process/scripted-process/process-scripted-received.hd
use std.process.{Command, Process, ProcessOutput, ScriptedProcess}

fn version!() -> string $ Process:
    match Command::new("git").arg("--version").run!():
        .Ok(output) => output.stdout
        .Err(_) => "no git"

tests:
    use std.testing.assert_equal

    it("answers the scripted program and records its arguments"):
        process := ScriptedProcess::new()
        process.reply("git", .Ok(ProcessOutput { stdout: "git 2.0" }))
        $.with(Process=process):
            assert_equal(version!(), "git 2.0", reason="git is scripted")
        assert_equal(&process.received()[0].args, &["--version"], reason="the arguments")
```

1. r[std-process.scripted.decl] `std.process` declares `ScriptedProcess`, which implements `Process` and `Debug`, with private fields. Code imports it, as in `use std.process.ScriptedProcess`.
2. r[std-process.scripted.empty-ref] `ScriptedProcess::new() -> *mut ScriptedProcess` returns a new object holding a provider with no replies and no recorded commands. Installing it as `Process=process` shares the object, so the test reads back what the code under test ran.
3. r[std-process.scripted.reply-ref] `reply(&mut self, program: string, result: Result[ProcessOutput, ProcessError]) -> void` queues `result` as an answer for `program`, after the answers already queued for it.
4. r[std-process.scripted.answer-program] `run!(command)` records `command` before serving its answer.
5. r[std-process.scripted.next-answer] It returns the first answer queued for `command.program` that no earlier run of that program has taken.
6. r[std-process.scripted.repeat-last] When every queued answer is taken, it returns the last one again.
7. r[std-process.scripted.command-independent] The arguments, environment, directory, and stdin do not change the selected answer.
8. r[std-process.scripted.output-program] An `.Ok` output has `program` set to the command's program before it is returned.
9. r[std-process.scripted.unqueued] For a program that has no queued answer, `run!` returns `.Err(ProcessError.NotFound(program))`.
10. r[std-process.scripted.received-ref] `received(&self) -> List[Command]` returns every command that `run!` received, in order, including those answered with `NotFound`.
11. r[std-process.scripted.no-host] A `ScriptedProcess` starts no host program.

> **Why.** Every host capability trait has a deterministic provider
> beside it, so a test never touches the host. A queue per program with a
> repeating last answer is how Python's `responses` library serves them.
> `received` lets a test check the arguments, which a table of outputs
> could not. A constructor keeps the fields private, as `MemoryConsole::new`
> and `ManualClock::new` do.

## Child Processes

A program that `run!` starts on the host is a child of the program that
calls it:

```hd complete
use std.process.{Command, Process, ProcessError}

fn killed!(tool: string) -> Result[bool, ProcessError] $ Process:
    output := Command::new(tool).run!()?
    .Ok(output.signal == .Some(9))   # SIGKILL ended the tool; status is 137
```

1. r[std-process.child.signal] When a signal ends a child, its `status` is 128 plus the signal number.
2. r[std-process.output.signal] `ProcessOutput.signal` is `.Some(n)` when signal `n` ended the child, and `.None` when it exited by itself, so an exit of 137 is told from SIGKILL.
3. r[std-process.output.signal.windows] On Windows, `signal` is `.Some(9)` only for a child that hd itself killed; any other end is `.None`.
4. r[std-process.cancel] Cancelling the suspension of `run!` kills the child and its process group.

> **Why.** 128 plus the signal number is the shell's convention, so a
> status reads the same in hd and in a shell script. `signal` is Rust's
> `ExitStatusExt::signal` and Deno's `signal`, for the one case the
> status cannot tell apart.

See also: [Processes](../lang/10-modules.md#processes),
[Running Executables](testing.md#running-executables).

### Spawning

`spawn!` starts a child and returns at once, so a program can stream its
output, feed its input, and end it early:

```text complete std/process/child-processes/scripted-spawn.hd
use std.io.BufReader
use std.process.{Child, Command, Process, ProcessError}

fn first_line!(rev: string) -> Result[string?, ProcessError] $ Process:
    let mut git = Command::new("git").args(["log", "--oneline", rev]).stdout(.Piped).spawn!()?
    let .Some(out) = git.take_stdout() else:
        return .Ok(.None)
    match BufReader::new(out).lines().next!():
        .Some(.Ok(line)) => .Ok(.Some(line.trim()))
        _ => .Ok(.None)
    # `git` drops here, which kills it, as `| head -n 1` would end it
```

```text type-fragment
pub trait Process:
    fn spawn!(&mut self, command: Command) -> Result[*mut dyn ChildProcess, ProcessError]

pub struct Child
pub trait ChildStdin < Write
pub trait ChildOutput < Read
```

1. r[std-process.spawn] `Command.spawn!(&mut self) -> Result[Child, ProcessError] $ Process` starts the program through the covering provider's `spawn!` and returns at once. It refuses what `run!` refuses, with the same errors.
2. r[std-process.spawn.streams] Each stream whose destination is unset is inherited, as Rust's `spawn` does. `spawn!` ignores `Command.stdin` text.
3. r[std-process.command.input] `Command` has the public field `input: Stdio?`, defaulting to `.None`, which `input(*mut self, from: Stdio)` sets. `spawn!` connects standard input by it, and refuses `Append` as `Other`. `run!` and `status!` ignore it.
4. r[std-process.child.decl] `std.process` declares `Child`, an owned value that is not `Copy`, with private fields. Moving it hands the child on.
5. r[std-process.child.id] `id(&self) -> u32` returns the operating system's process id.
6. r[std-process.child.take] `take_stdin`, `take_stdout`, and `take_stderr` return the pipe of a stream set to `Piped`, the first time; otherwise `.None`.
7. r[std-process.child.kill] `kill(&mut self)` sends the kill to the child's process group and returns without waiting. It is no bang call.
8. r[std-process.child.wait] `wait!(self)` closes standard input, reads each pipe still attached to its end, waits for the exit, and returns the `ProcessOutput`. A full pipe the program did not take cannot stall the child.
9. r[std-process.child.drop] Dropping a `Child` that was not waited for kills its process group at once, without waiting; the host reaps it. While the cycle collector traces a holder, the drop does nothing.
10. r[std-process.child.panic] When the program ends, a panic included, the host kills the group of every child still live.
11. r[std-process.child.provider] A provider's `spawn!` returns the handle trait `ChildProcess`, which `Child` owns. Its `wait!` ends the handle, so the `Child` releases nothing after it.
12. r[std-process.pipe.stdin] A `ChildStdin` is a `Write` sink. `close` ends the child's input; after it, a write is `IoError.Closed`.
13. r[std-process.pipe.output] A `ChildOutput` is a `Read` source whose end is the child's end of that stream. A read waits for bytes and lets other tasks run.
14. r[std-process.spawn.windows] On Windows, the Wasmtime host kills the child's Job, and the Node host kills the child itself.
15. r[std-process.scripted.spawn] `ScriptedProcess.reply_spawn(&mut self, program: string, child: ScriptedChild)` queues a child for `spawn!` of `program`, repeating the last. An unscripted program is `NotFound`.
16. r[std-process.scripted.child] A scripted child's pipes hold its `stdout` and `stderr` text, then end. `wait!` of one with `runs_until_killed` that was not killed is `Other`; a killed one reports status 137 and signal 9.
17. r[std-process.scripted.spawned] `spawned(&self) -> List[SpawnRecord]` returns each child's command, the text written to its input, and its `ChildEnd`: `Running`, `Waited`, `Killed`, or `Dropped`.

18. r[std-process.child.try-wait] `Child.try_wait!(&mut self) -> Result[i32?, ProcessError]` returns `.Ok(.None)` while running and `.Ok(.Some(status))` after exit.
19. r[std-process.child.try-wait-status] The status uses the `status!` convention, including `128 + signal` for signal termination, and repeats on subsequent polls.
20. r[std-process.child.try-wait-pipes] `try_wait!` neither closes standard input nor consumes the child or its pipes; it does not wait for output to end.
21. r[std-process.child.try-wait-then-wait] A subsequent `wait!` collects the remaining output and reports the same exit status.
22. r[std-process.child.try-wait-provider] `ChildProcess.try_wait!(&mut self) -> Result[i32?, ProcessError]` implements the poll for a provider.
23. r[std-process.scripted.try-wait] A scripted child's poll returns `.None` while `runs_until_killed` and not killed, status 137 after killing, and its scripted status otherwise.

> **Why.** Dropping kills, as tokio's `kill_on_drop` does, so leaving a
> scope, a `?` or a cancellation ends the child on every path (owner
> decision 1). `Result.expect` needs a `Copy` value, so a `Child` is
> taken out of a `Result` with `?` or a `match`.

## Inherited standard streams

```hd complete
use std.process.{Command, Process, ProcessError}

fn status!(command: &mut Command) -> Result[i32, ProcessError] $ Process:
    command.status!()
```

1. r[std-process.command.status] `Command.status!(&mut self) -> Result[i32, ProcessError] $ Process` calls the covering provider's `status!(&mut self, command: Command) -> Result[i32, ProcessError]` method.
2. r[std-process.status.helper] `pub fn status!(command: Command) -> Result[i32, ProcessError] $ Process` passes the command to the covering provider’s `status!`.
3. r[std-process.status.default-streams] The host's `status!` inherits standard input, ignoring `Command.stdin`, and inherits each output stream whose destination is unset.
4. r[std-process.status.result] Its result uses `ProcessOutput.status`'s convention: a nonzero exit is `.Ok`, and signal termination is `128 + signal`.
5. r[std-process.status.controls] `status!` uses `run!`'s arguments, environment, working directory, grants, start errors, and cancellation rules.
6. r[std-process.scripted.status] `ScriptedProcess.reply_status(&mut self, program: string, result: Result[i32, ProcessError]) -> void` queues status answers independently of `run!` answers, consuming them in order and repeating the last.
7. r[std-process.scripted.status-recording] `received_status(&self) -> List[Command]` returns every command received by `status!`, in call order, including unqueued commands answered with `.Err(ProcessError.NotFound(program))`.

8. r[std-process.status.node-launcher] A standalone Node embedding supplies its `processLauncher` path for inherited-stdio calls, as for Windows captured calls; the CLI supplies its own executable.

> **Why.** Editors and pagers need the user's streams rather than captured
> output; Rust's `Command::status` provides the same inherited-stream operation.

## Executable lookup

```hd complete
use std.process.{Process, ScriptedProcess, which}
use std.path.Path

tests:
    it("looks up without running"):
        script := ScriptedProcess::new()
        script.reply_which("hd", .Ok(.Some(Path("bin/hd"))))
        $.with(Process=script):
            assert_equal(which!("hd"), .Ok(.Some(Path("bin/hd"))))
        assert_equal(script.received(), [])
```

1. r[std-process.which.helper] `which!(name: string) -> Result[Path?, ProcessError] $ Process` calls the covering provider's `which!(&mut self, name: string) -> Result[Path?, ProcessError]` without starting a program.
2. r[std-process.which.absent] A missing or empty name returns `.Ok(.None)`; a found executable returns `.Ok(.Some(path))`.
3. r[std-process.which.grant] The host checks the supplied name's `Process` grant before lookup and returns `NotGranted` when refused.
4. r[std-process.which.errors] A NUL-containing name or another lookup failure returns `Other`; exhausted permission-denied candidates return `PermissionDenied(name)`.
5. r[std-process.which.default] The default trait method returns `.Ok(.None)` for providers that do not implement lookup.
6. r[std-process.which.search] Default OS providers share executable selection across lookup, `Command.run!`, `status!` and `spawn!`.
7. r[std-process.which.direct] A name containing a directory is checked directly, relative to the command's working directory or the caller's directory for `which!`.
8. r[std-process.which.path-order] Other names search `PATH` directories in order and stop at the first executable, skipping missing and permission-denied candidates.
9. r[std-process.which.path-empty] An unset or empty `PATH` supplies no candidates; an empty entry within a nonempty `PATH` names the working directory.
10. r[std-process.which.no-implicit-search] Selection adds no application, system, current-directory or platform-default search locations and no `ErrDot` restriction.
11. r[std-process.which.windows] Windows selection checks an already-extended name directly first, then tries the supplied `PATHEXT` extensions in order; empty extensions check the bare name.
12. r[std-process.which.command-env] Selection uses the environment passed to the child, including the command's ordered `PATH` and `PATHEXT` overrides.
13. r[std-process.which.named-tests] A package-test provider recognizes its named test programs without searching host programs and returns their names as paths.
14. r[std-process.scripted.which] `reply_which(&mut self, name: string, result: Result[Path?, ProcessError])` queues lookup answers independently of run, status and spawn answers.
15. r[std-process.scripted.which-repeat] Lookup consumes queued answers in order, repeats the last, and consumes newly appended answers after repeated reads; an unconfigured name is absent.
16. r[std-process.scripted.which-received] `received_which(&self) -> List[string]` returns every requested name in order, including missing and refused answers.

17. r[std-process.which.windows-env] Windows selection matches environment variable names without ASCII case distinctions.
18. r[std-process.which.path-components] `PATH` uses colon separators on POSIX and semicolons on Windows; Windows double quotes protect semicolons and are removed from entries.

> **Why.** Explicit ordered search makes lookup and execution agree across hosts.
> The algorithm follows Go's ordered candidate probes, while the owner excludes
> Go's `ErrDot` check and Windows' implicit search locations.

## Current Process

```hd complete
use std.process.{Process, id}

fn current() -> u32 $ Process:
    id()  # No child starts
```

1. r[std-process.current-id.method] `Process` declares `fn id(&self) -> u32` for its current process identity.
2. r[std-process.current-id.helper] `std.process.id() -> u32 $ Process` returns `id()` of the covering provider without starting a child.
3. r[std-process.current-id.host] A host provider returns its operating-system process id, stable for that process's lifetime.
4. r[std-process.current-id.scripted] `ScriptedProcess` has the public field `process_id: u32`, defaulting to zero; its `id` method returns that field.

> **Why.** Rust's `std::process::id` queries the current process without spawning one.
> The provider makes the same read deterministic in tests.

## Raw Process Output

```hd complete
use std.process.{Command, Process, ProcessError}

fn bytes!(command: &mut Command) -> Result[List[u8], ProcessError] $ Process:
    output := command.output_bytes!()?
    .Ok(output.stdout)
```

1. r[std-process.output-bytes.decl] `ProcessOutputBytes` has public `stdout: List[u8]`, `stderr: List[u8]`, `status: i32`, `signal: i32?`, and `program: string` fields, defaulting to empty lists, zero, `.None`, and an empty string.
2. r[std-process.output-bytes.command] `Command.output_bytes!(&mut self) -> Result[ProcessOutputBytes, ProcessError] $ Process` calls the covering provider's `output_bytes!` with the command.
3. r[std-process.output-bytes.preserve] Host byte capture preserves every stdout and stderr byte without UTF-8 decoding, including invalid UTF-8 and NUL bytes.
4. r[std-process.output-bytes.behavior] Byte capture uses the same command validation, grants, environment, directory, destinations, exit status, signal, and cancellation behavior as text capture.
5. r[std-process.output-bytes.provider] The default `Process.output_bytes!` uses `run!` and encodes the text provider's stdout and stderr as UTF-8. It preserves the remaining result fields. Hosts override it to capture bytes directly.
6. r[std-process.command.stdin-bytes] `Command.stdin_bytes(*mut self, bytes: List[u8]) -> *mut Command` sets its public `stdin_bytes: List[u8]?` field, defaulting to `.None`, and clears its text input.
7. r[std-process.command.stdin-last-setter] `stdin(text)` clears `stdin_bytes`; the last text or byte setter supplies input to text and byte capture.
8. r[std-process.command.stdin-bytes-field] A command with `stdin_bytes = .Some(bytes)` supplies those bytes; otherwise it supplies the UTF-8 bytes of `stdin`.
9. r[std-process.command.stdin-stream-operations] `status!` and `spawn!` ignore both stored input forms and keep their existing inherited or configured input stream behavior.

## Requested Termination

```hd complete
use std.process.Child

fn request_stop(child: &mut Child) -> void:
    child.terminate()  # Returns without waiting
```

1. r[std-process.child.terminate] `Child.terminate(&mut self) -> void` requests termination of the child's process group and returns without waiting.
2. r[std-process.child.terminate-unix] On Unix, termination sends `SIGTERM`, which the child may handle; `kill` continues to send uncatchable `SIGKILL`.
3. r[std-process.child.terminate-windows] On Windows, termination forcibly ends the owned process tree, as `kill` does, because Windows has no catchable `SIGTERM`.
4. r[std-process.child.terminate-live] Requesting termination does not consume the child or its pipes, and later `try_wait!` and `wait!` report its actual completion.
5. r[std-process.child.terminate-completed] Requesting termination after completion has been observed does nothing and never targets a reused process identifier.
6. r[std-process.child.terminate-provider] `ChildProcess` includes `terminate(&mut self) -> void`; `Child.terminate` delegates to that provider method.
7. r[std-process.child.terminate-scripted] `ScriptedProcess` models an unhandled termination as `ChildEnd.Killed`, with signal 15 on Unix and signal 9 on Windows.
8. r[std-process.child.terminate-isolated] A named test child owns its signal waits independently of its parent and siblings, including when the host embeds its execution.

> **Why.** A termination request permits orderly shutdown on Unix without
> weakening the existing kill and drop guarantees. Embedded test children
> use the same signal broker with separate ownership, matching separate processes.

## Merged Standard Error

```hd complete
use std.process.{Command, Stdio}

fn combined() -> *mut Command:
    Command::new("tool").stderr(.Stdout)
```

1. r[std-process.stdio.merge] `stderr(Stdio.Stdout)` sends the child's standard error to the same destination as its standard output.
2. r[std-process.stdio.merge-operations] Merging applies to `run!`, `output_bytes!`, `status!`, and `spawn!`.
3. r[std-process.stdio.merge-order] Both streams share one output endpoint before capture, preserving the order of writes to that endpoint.
4. r[std-process.stdio.merge-capture] Captured merged bytes appear in `stdout`, and the corresponding `stderr` is empty; text decoding occurs after merging.
5. r[std-process.stdio.merge-spawn] A merged child with piped stdout exposes only its stdout pipe; `take_stderr()` returns `.None`.
6. r[std-process.stdio.merge-routing] When stdout is inherited, discarded, or appended, merged standard error follows that same destination.
7. r[std-process.stdio.merge-scripted] Scripted providers merge queued stdout followed by stderr because they have no write timeline; real hosts preserve actual write order.
8. r[std-process.stdio.merge-position] The host returns `ProcessError.Other` before starting a child with `Stdout` configured for stdout or spawned standard input.

> **Why.** This follows Python's `subprocess.STDOUT`: both descriptors share
> a destination before reading, so write order and bytes spanning the streams
> are retained. Existing rules still make `run!` and `status!` ignore stored input.

## Existing Standard Streams

Existing host files and child pipes can supply child standard streams without reopening their paths.

```hd complete
use std.fs.File
use std.io.IoError
use std.process.Stdio

fn destination(file: &dyn File) -> Result[Stdio, IoError]:
    Stdio::from(file)
```

1. r[std-process.stdio.source] `StdioSource` is an opaque `Eq` and `Debug` value with private fields, created by the `Stdio` constructors.
2. r[std-process.stdio.from] `Stdio::from(source: &dyn File) -> Result[Stdio, IoError]` returns `Handle` for an existing host file.
3. r[std-process.stdio.from-stdin] `Stdio::from_stdin(source: &dyn ChildStdin) -> Result[Stdio, IoError]` returns `Handle` for an existing child input pipe.
4. r[std-process.stdio.from-output] `Stdio::from_output(source: &dyn ChildOutput) -> Result[Stdio, IoError]` returns `Handle` for an existing child output pipe.
5. r[std-process.pipe.host-handle] `ChildStdin` and `ChildOutput` provide `host_handle(&self) -> u64?`, defaulting to `.None`; generated host wrappers return their resource id.
6. r[std-process.stdio.opaque-id] A host resource id identifies a resource in the current host instance and is not an operating-system descriptor.
7. r[std-process.stdio.non-host] A constructor whose source returns `.None` fails immediately with `IoError.Other("stdio source has no host handle")`.
8. r[std-process.stdio.constructor-borrow] A successful constructor records the source without closing or transferring it until the command starts.
9. r[std-process.stdio.transfer] Starting a host command transfers each routed resource to that child; reads and writes through aliases of its former handle return `IoError.Closed`.
10. r[std-process.stdio.stale] The host rejects a closed or previously transferred source with `ProcessError.Other("stdio source is closed or already moved")` before the child starts.
11. r[std-process.stdio.cursor] A routed file retains its selected access mode and current cursor, including when its original path no longer names that file.
12. r[std-process.stdio.remaining-pipe] A routed pipe transfers all remaining bytes, including bytes already buffered by the host, with streaming backpressure.
13. r[std-process.stdio.same-child] Reusing one source in several slots of the same host command shares that resource rather than claiming it again.
14. r[std-process.stdio.scripted-source] `ScriptedProcess` accepts routed destinations and records their source in the corresponding command fields.

> **Why.** Rust transfers existing file and child-pipe resources directly.
> Host buffers require streaming adapters that retain unread bytes rather than reopening paths or collecting the stream in memory.
