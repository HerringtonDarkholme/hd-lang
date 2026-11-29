# Process And Fs Host APIs, The hd Way

Status: accepted by the owner, 2026-11-28; domain: `std.process`, `std.fs`,
`std.io` (stdlib tier). It answers the core-lane groups of #2474. Built on
2026-11-29 (5dc62943d): `std.io.Write` and file writers, `stat!`/`lstat!`,
links, `canonicalize!`, modes, `signal`, `write_atomic!` and `spawn!` with
`Child`. Also built since (#2474): `which!` with one PATH/PATHEXT resolver
(54f0f4244), host-dialect `Path` methods and `Entry.name` (54f0f4244),
`path.absolute` through a `Sys` host operation (03ce5793f), `spawn!` of a test
package's named tasks (d62cfcc36, #2483), and `copy_dir_all!`, which preserves
links, including a linked root, without traversal; see
[Copying Trees](../../spec/std/fs.md#copying-trees).

## Owner Decisions

1. `Child` is an owned value; dropping it kills the process group, and
   `wait!` consumes it (option B).
2. `stat!` follows symlinks; a new `lstat!` reports the link itself; `walk!`
   and `glob!` move to `lstat!`.
3. On Windows, `Entry.mode` is synthesized as Go and Node do, and
   `set_permissions!` toggles only the read-only flag (`0o200`).
4. A child's byte output comes through a piped `Child`
   (`read_to_end!`); there is no `run_bytes!`.
5. `ProcessOutput.signal: i32?` is added beside `status`, which keeps
   128 + signal.
6. `std.io.Write` is added now; files and a child's stdin implement it.
7. `copy!`, `create_dir_all!` and `remove_dir_all!` stay provider
   primitives; every other fs operation is hd code over the traits.
8. Scoped `Dir` handles (cap-std) come later.
9. `MemoryFs.canonicalize!` returns a normalized relative path for a
   relative input.
10. No `cmd"…"` command literal for now; the `Command` builder covers it.
11. No `process.exit`: `main` returns a `Termination` value.
12. `process.which!` is the host's own spawn lookup (#2474), so it never
    disagrees with `run!`.
13. Shared filesystem helpers join and compare paths using the host dialect,
    without a dialect parameter or provider path-construction operation
    ([#2474 approval](https://github.com/HerringtonDarkholme/hd-lang/issues/2474#issuecomment-7256685129)).

## The Proposal

- **Exit status:** no `process.exit`. `main` already returns an
  `ExitCode`, or any `Termination` type (Rust's shape, in the spec today).
  The only change is to drop `process.exit` from #2474.
- **`Command.spawn!() -> Child`.** `Child` is an owned value, not `Copy`.
  Moving it hands the process on. Dropping it kills the child's process
  group at once, without waiting, and the host reaps it. `wait!(self)`
  consumes it. Pipes are counted handles that implement `std.io.Read` and
  a new `std.io.Write`.
- **`ProcessOutput.signal: i32?`**; `status` keeps `128 + signal`. Bytes
  come through a piped `Child` and `read_to_end!`, with no second output type.
- **Fs:** `canonicalize!`, `lstat!`, `read_link!` (`FsRead`) and `symlink!`,
  `set_permissions!` (`FsWrite`), and `Entry.mode`. `stat!` starts
  following symlinks; today's `stat!` behaviour becomes `lstat!`.
  `MemoryFs` gains symlinks and modes.
- **Composability:** the provider traits hold only primitives, and higher
  operations are free functions over them. `read_text!`, `write_text!` and
  `append_text!` leave the traits.

```text
fn recent_commits!(rev: string, count: usize) -> Result[List[string], ProcessError] $ Process:
    let mut git = Command::new("git").args(["log", "--oneline", rev]).stdout(.Piped).spawn!()?
    out := git.take_stdout().expect("stdout is piped")
    let mut lines = BufReader::new(out).lines()
    let mut found: List[string] = []
    while found.len() < count:
        match lines.next!():
            .Some(.Ok(line)) => found.push(line.trim())
            .Some(.Err(error)) => return .Err(.Other("${error}"))
            .None => break
    .Ok(found)   # `git` drops here and is killed, as `| head -n 5` would end it
```

The signature package from design PR #2476 is in
git history at 0238d30bf, `docs/future-work/std-process-fs/`.

## Open Questions

1. **`stat!` follows symlinks, `lstat!` does not?** Today `stat!` is lstat on both hosts.
   **Recommendation:** yes. Python, Rust and Go all follow by default. `walk!` and `glob!` switch to `lstat!`.
2. **Windows modes: a made-up mode or `.None`?** **Recommendation:** made up, as Go and Node do:
   `0o444` or `0o666`, plus `0o111` on a directory. `set_permissions!` uses only `0o200` there.
3. **Bytes output: a piped `Child` plus `read_to_end!`, or a new `run_bytes!` returning `ByteOutput`?**
   **Recommendation:** the `Child`. It adds no type, no provider method and no fake method.
4. **`signal` beside `status`, with `status` still `128 + signal`?** **Recommendation:** yes.
   On Windows, `signal` is `.Some(9)` only when hd itself killed the child.
5. **Add `std.io.Write`, with child pipes as counted handles like `File`?** **Recommendation:** yes, now.
   Moving `TcpStream` onto `Read`/`Write` waits for tier 2 compression, since its error type changes.
6. **Keep `copy!`, `create_dir_all!` and `remove_dir_all!` as primitives?** **Recommendation:** keep them.
   As free functions they would need `FsRead` in their rows, and `remove_dir_all!` would lose its race safety.
7. **Scoped capability handles (cap-std's `Dir`)?** **Recommendation:** later, as a plain-hd provider wrapper
   (`Scoped` in the package), not a handle type. It needs `canonicalize!` first.
8. **`MemoryFs.canonicalize!` of a relative path?** **Recommendation:** keep it relative and normalized,
   as `MemoryFs` keys are today. The fake has no working directory.
9. **A command prefix for scripts, `cmd"git log ${rev}"`?** **Recommendation:** not now. The
   builder covers the same scripts, and the prefix can come later as one std function.

## Problems It Solves

| Program | Today | With the proposal |
| --- | --- | --- |
| `fmt --check` that exits 1 on changes, 2 on bad usage | works: `main` returns `ExitCode`; a deep `process.exit` would skip `using!` cleanup and has no fake | unchanged, and the issue's `exit` item is dropped. The package's `Outcome` implements `Termination` |
| a test that starts a dev server, waits for `listening`, then stops it | impossible: `run!` waits for the exit | `spawn!`, read lines until the banner. Leaving scope kills the server on every path, cancellation included |
| `git log \| head -n 5`, `git show HEAD:logo.png` | whole output only, decoded lossily as UTF-8 | stream lines and drop the child; read raw bytes with `read_to_end!` |
| a child killed by SIGKILL against one that exits 137 | both read `status == 137` | `signal == .Some(9)` tells them apart |
| dedupe project roots; `chmod +x` a generated script; find dangling links | none of these exist | `canonicalize!`, `set_permissions!` with `Entry.mode`, `lstat!` against `stat!` |
| test the above without a host | `MemoryFs` has no links or modes; `ScriptedProcess` has no child | `MemoryFs.symlink!` and modes; `ScriptedProcess.reply_spawn` and `spawned()` |

## How It Works

**Exit.** `main` returns a `Termination` value; the host prints an `.Err`
and exits with `report()`'s code ([`module.entry.exit-report`](../../spec/lang/10-modules.md#r-module.entry.exit-report)).
A code picked deep inside returns as an `@error` variant, and `main` maps
it, or a `Termination` type of the program's own maps it. Exiting from
inside a function cannot run `using!` disposal, since hd has no unwinding
([`flow.using.panic.v2`](../../spec/lang/06-control-flow.md#r-flow.using.panic.v2)).
A fake for it could not return either.

**Child.** The `Child` decision is in the table below.

| Event | What happens |
| --- | --- |
| `spawn!` | starts the program; each unset stream is inherited, as Rust's `spawn` does; `stdin` text is ignored, as `status!` ignores it |
| `take_stdin` / `take_stdout` / `take_stderr` | returns the pipe of a stream set to `.Piped`, once |
| `kill(&mut self)` | sends the kill to the group and returns; no `!`, since sending does not wait |
| `wait!(self)` | closes stdin, reads every pipe still attached, waits, and returns a `ProcessOutput`; no deadlock on a full stderr pipe |
| drop, by scope exit, `?`, cancellation, or the last owner ending | one synchronous host call kills the group; the host reaps in the background, as tokio's `kill_on_drop` does |
| a panic | no drop runs; the host kills every live child group of the poisoned instance |
| moved into another task | that task owns it; the mover gets `use-of-moved-value` on any later use (checked) |

`Child` is a std struct with `impl !Copy` and a `std.rt.Drop` hook (std
only). Its drop checks `std.rt.cycle.marking()` and does nothing while the
collector traces ([`module.rt.drop.trace`](../../spec/lang/10-modules.md#r-module.rt.drop.trace)).
A pipe is a `*mut dyn ChildOutput` or `*mut dyn ChildStdin`, a counted host
handle as `std.fs.File` is. Releasing the last reference closes it.
`std.io.Read` requires `Copy` of its implementers (probe:
`missing-supertrait-implementation` on an owned pipe), so pipes cannot be
owned values. That fits: closing a pipe does not wait, so it is no `using!` resource either.

**The fake.** `ScriptedProcess.reply_spawn(program, ScriptedChild)` queues
the lines a child prints and its status, or `runs_until_killed` for a server.
`spawned()` returns a `SpawnRecord` per child: its command, the stdin it
read, and its `ChildEnd`: `Waited`, `Killed`, `Dropped` or `Running`.
A dropped fake child records `Dropped`; a later `wait!` would see status 137 and signal 9.

**Fs primitives.** One host call each; the grant row is the trait.

| Primitive | Trait | Grant checked | `MemoryFs` | Windows |
| --- | --- | --- | --- | --- |
| `canonicalize!` | `FsRead` | the resolved path | normalizes the key, following links; a relative path stays relative | plain `C:\...`, not `\\?\`, unless the path needs it |
| `stat!` (now follows) / `lstat!` | `FsRead` | the path | `lstat!` reports `Symlink`; `stat!` resolves | symlinks and junctions report `Symlink` |
| `read_link!` | `FsRead` | the link | the stored target; `.None` for a non-link | as Unix |
| `symlink!` | `FsWrite` | the link, not the target | stores a link entry | needs Developer Mode, else `PermissionDenied` |
| `set_permissions!` | `FsWrite` | the path | stores the mode | only `0o200`, the read-only attribute |
| `Entry.mode` | (data) | | `0o644` files, `0o755` dirs, unless set | synthesized, question 2 |

`set_permissions!` takes `require("a mode holds permission bits only"): mode <= 0o7777`.
No new `FsError` variant is needed. A loop of links is `Other`, as Go and
Python report it. A non-link for `read_link!` is `.None`, as `stat!` answers a missing path.

**Composability.** Providers implement primitives; everything else is a
free function over them, with one implementation for the host and the fake.
The audit deletes little, since today's traits are mostly primitives already.
The gain is that new operations (`copy_dir_all!`, `write_atomic!`) need no host or fake code.

| Kind | Items |
| --- | --- |
| `FsRead` primitives | `read_bytes!`, `list_dir!`, `stat!`, `lstat!`, `read_link!`, `canonicalize!`, `open!` (a default body) |
| `FsWrite` primitives | `write_bytes!`, `append_bytes!`, `create_dir_all!`, `remove!`, `rename!`, `copy!`, `symlink!`, `set_permissions!`, `create_temp_dir!`, `remove_dir_all!` |
| free functions | `read_text!`, `write_text!`, `append_text!`, `walk!`, `glob!`, `copy_dir_all!`, `write_atomic!`, `temp_dir!` / `TempDir` |
| stream pair (`std.io`) | `Read` (exists), `Write` (new), `read_to_end!`, `copy!` (Go's `io.Copy`) |

Three stay primitives for stated reasons. `copy!` keeps file bytes out of the
program, as a host clone. `create_dir_all!` would need `FsRead` to tell a file
from a directory. `remove_dir_all!` would need `FsRead`, and the wasmtime host
removes through directory handles. A walk by path lets a swapped symlink
redirect the removal (Rust's CVE-2022-21658).

**Streams.** Files, child pipes and stdin implement `std.io.Read`. Child stdin
implements `Write`; a writable file handle and `TcpStream` follow later.
Then `gzip` and hashing take `R < Read` and `W < Write` once.
`count_lines!` in the package runs on a `Cursor`, a `File` and a pipe alike.

**Scripting, optional.** `run!(*cmd"git log --oneline ${rev}")` against
`run!(*Command::new("git").args(["log", "--oneline", rev]))`. `cmd` is one
`@str_prefix` std function over today's `Template`: each `${...}` is one
argument, and no shell runs. It needs no syntax. Question 9.

## Cost

| Component | Change | Run-time cost |
| --- | --- | --- |
| `lib/std/process.hd` | about +150 lines: `Child`, pipes, `Stdio.Piped`, `input`, `signal`, fake | one host call per `spawn!`, `kill`, drop; one per pipe chunk |
| hosts (Node, wasmtime) | about +120 lines each: spawn table, pipes, kill on drop, reaper | the reaper is per child, never per program |
| `lib/std/fs.hd` | +6 primitives and helpers, about +60 lines; `MemoryFs` links and modes, about +80 | one host call each; walk and glob unchanged |
| removals | the text methods leave `MemoryFs` (7 lines), Node (11) and wasmtime (10): about −28 lines; `append_text!` becomes `append_bytes!` | none |
| `lib/std/io.hd` | `Write`, `read_to_end!`, `copy!`, about +30 lines | O(bytes), one call per chunk |
| `MemoryFs` lookups | empty `links` costs one `is_empty` test per lookup | with links: O(path components) map lookups |
| programs that never spawn | `Child`'s drop glue and host imports exist only where `Child` is named; to verify in phase 1 | zero |
| `ProcessOutput` | one `i32?` field | every `run!` copies it |

Web compiler gzip: std grows by about 300 lines, far under the 2 MB cap.

## Appendix A. Stress Test

| Case | Result | Design response |
| --- | --- | --- |
| a `Child` inside a `box` cycle | killed only when the cycle collector frees it, so late | std docs say: keep a `Child` in a local or a struct field, not in a cycle |
| the collector traces a `Child`'s glue | drop runs every pass | the hook checks `marking()`, by [`module.rt.drop.trace`](../../spec/lang/10-modules.md#r-module.rt.drop.trace) |
| a panic with live children | no drop runs | the host kills every recorded child group when the instance is poisoned |
| `xdg-open URL` meant to outlive hd | dropping the `Child` kills the launcher | use `status!`, which waits for the launcher; detaching waits for a real need |
| reading stdout while stderr fills its pipe | the child blocks, as in Rust and Go | `wait!` drains every attached pipe; a program that takes both reads them in `join!` |
| `Scoped` wrapper and `lstat!` of a link | a first draft canonicalized the link itself, following it | `link_inside!` resolves the parent only (fixed in the package) |
| `write_atomic!` across devices | rename fails | the staging file is a sibling, on the same device |
| `copy_dir_all!` of a link to a directory | must not recurse | it lists with `lstat!` kinds and recreates the link |
| `create_dir_all!` as a free function | its row needs `FsRead` | kept as a primitive (question 6) |
| `std.io.Read` on an owned pipe | `missing-supertrait-implementation`: `Read` needs `Copy` | pipes are counted handles |
| the package's own `impl Drop for Child` | `std-only-use`: `std.rt` is std-only | the package comments the hook; std writes it |

## Appendix B. Prior Art

**Rust** `std::process` ([Child](https://doc.rust-lang.org/std/process/struct.Child.html)):
"There is no implementation of Drop for child processes". `exit` runs no destructors.

```rust
let mut child = Command::new("git").arg("log").stdout(Stdio::piped()).spawn()?;
let out = child.stdout.take().unwrap();
for line in BufReader::new(out).lines().take(5) { println!("{}", line?); }
child.kill()?; let status = child.wait()?;   // status.signal() on Unix
```

**tokio** [`kill_on_drop(true)`](https://docs.rs/tokio/latest/tokio/process/struct.Command.html#method.kill_on_drop):
the kill is synchronous, and the runtime reaps on a best-effort basis. hd takes this as the only mode.

**Go** [`os/exec`](https://pkg.go.dev/os/exec): `CommandContext` kills on cancel; `os.Exit` runs no defers.

```go
cmd := exec.CommandContext(ctx, "git", "log")
out, _ := cmd.StdoutPipe(); cmd.Start()
sc := bufio.NewScanner(out); for i := 0; i < 5 && sc.Scan(); i++ { fmt.Println(sc.Text()) }
cmd.Wait()   // ProcessState.ExitCode() is -1 after a signal
```

**Python** [`subprocess`](https://docs.python.org/3/library/subprocess.html): `with Popen` waits on exit and does not kill;
`returncode` is `-N` after a signal; `sys.exit` raises `SystemExit`, so `finally` runs.

```python
with Popen(["git", "log"], stdout=PIPE, text=True) as p:
    for line in islice(p.stdout, 5): print(line, end="")
    p.kill()
```

**Deno** [`Deno.Command`](https://docs.deno.com/api/deno/~/Deno.Command): `--allow-run=git` grants by program, as hd's `Process` grant does.

```ts
const child = new Deno.Command("git", { args: ["log"], stdout: "piped" }).spawn();
const { code, signal } = await child.status;   // signal is null when it exited
```

**Fs.** Rust `fs::canonicalize`, `symlink_metadata`, `set_permissions(Permissions)`;
`canonicalize` returns `\\?\` paths on Windows. Go `filepath.EvalSymlinks`, `os.Lstat`,
and `os.Chmod`, which uses only `0o200` on Windows. Python `Path.resolve()`, `lstat()` and `chmod()`.
Deno `realPath` (`--allow-read`) and `chmod` (`--allow-write`), which can only change read and write on Windows.

```python
p = Path("bin/tool"); p.chmod(p.stat().st_mode | 0o111)
if p.is_symlink() and not p.exists(): print("dangling")
```

**cap-std** [`Dir`](https://docs.rs/cap-std/latest/cap_std/fs/struct.Dir.html): every operation is relative to a directory handle.
hd's wasmtime host already enforces grants with it. Question 7 puts the
program-level form behind a provider, not a new handle type.

| Concern | Rust | Go | Python | Deno | hd |
| --- | --- | --- | --- | --- | --- |
| exit | `ExitCode`, or `exit` without destructors | `os.Exit`, no defers | `SystemExit`, unwinds | `Deno.exit` | `main` returns `Termination`; no exit call |
| dropped child | detaches (tokio: opt-in kill) | detaches | `with` waits | runs on | kills the group, host reaps |
| kill | `kill(&mut)`, sync | `Process.Kill` | `kill()` | `kill(signo)` | `kill(&mut)`, no `!` |
| signal | `ExitStatusExt::signal` | `WaitStatus.Signal` | `-N` | `signal` | `signal: i32?`, `status` stays `128+N` |
| capability | none | none | none | `--allow-run` | `$ Process`, grant by program |
| follow links | `metadata` | `Stat` | `stat` | `stat` | `stat!` (question 1) |
| no follow | `symlink_metadata` | `Lstat` | `lstat` | `lstat` | `lstat!` |
| realpath | `canonicalize` | `EvalSymlinks` | `resolve` | `realPath` | `canonicalize!` |
| modes on Windows | `readonly()` only | made up, `0o200` used | made up | `mode` null | made up, `0o200` used |

**Names.** Rust names, except four. `lstat!` is Python's, since hd's `stat!`
is Python's too. `input(Stdio)` stands for Rust's `stdin(Stdio)`, which
hd's `stdin(text)` already takes. `kill` has no `!`, since sending does not
wait. `set_permissions!` takes Python's mode bits, since `Entry.mode` is a number and needs no `Permissions` type.

## Appendix C. Alternatives Considered

**Exit.** An `Exit` capability, `$ Exit` with `exit(code) -> never`. A fake
cannot return from `never`, so a test must panic. Disposal is skipped as Go's
defers are. Rejected.

**Child lifetime** (decided (B) by the owner; kept as background):

| Option | Cancelled holder | Moved to a task | Long-running server | Cost |
| --- | --- | --- | --- | --- |
| (A) `using!`: `dispose!` kills and waits | the cancel waits for the child | disposed at its own scope's exit, so a moved child needs another rule | must sit in one scope | an await per child at scope exit; a kill does not need to wait |
| (B) owned, drop kills (chosen) | killed at unwind; the host reaps | ownership moves, checked | lives with its owner, a field included | one host call per drop |
| (C) drop detaches (Rust, Go) | the child keeps running | free | free | leaks children on every early exit and `?` |
| (D) must be consumed | a cancel point would need a consumer | moves only | must reach `wait!` | a linear-type rule hd lacks |

**Bytes.** `ProcessOutput.stdout_bytes` beside `stdout` doubles memory for
every `run!`. `run_bytes!` adds a type, a provider method and a fake method.

**Higher fs operations as default-bodied trait methods.** That keeps host
overrides but gives each provider two places to change. Used only for `open!`, as today.

## Appendix D. hd Before This Design (2026-11-28)

What the design started from; the status line above says what is built now.

- `ExitCode`, `Termination`, `main -> Result[ExitCode, E]`:
  [Exit Status](../../spec/lang/10-modules.md#exit-status), `lib/std/process.hd:12`.
- `run!` captures text that Node decodes lossily (`host/process.ts:205`).
  A signal reads as `128 + N` ([`std-process.child.signal`](../../spec/std/process.md#r-std-process.child.signal)).
  A cancel kills the group ([`std-process.cancel`](../../spec/std/process.md#r-std-process.cancel)).
- #2472 adds `Stdio { Inherit, Null, Append(path) }` and `Command.stdout`/`stderr`.
- `stat!` is lstat on both hosts (`host/node-files.ts:386`, `crates/hd_run_wasmtime/src/fs/ops.rs:61`).
  [`std-fs.read.stat`](../../spec/std/fs.md#r-std-fs.read.stat) does not say which.
- `MemoryFs` has no links (`std-fs.memory.entry`: "No entry is a `Symlink`") and no modes.
- `std.io` has `Read`, `Cursor`, `BufReader`, `Lines`, and no `Write`.
  `TcpStream` has its own `read!`/`write!` with `NetError` (`lib/std/net.hd:71`).
- `TempDir` and `File` are `using!` resources. Under the owner's test, disposal
  that must wait, `TempDir` stays: removing a tree waits. Pipes and `Child` are not resources.

## Appendix E. Details

**The hd-way checklist, per API.** Cost is zero for a program that does not call the API.

| API | Capability | Fake | `@error` | `!` | `using!` | Name |
| --- | --- | --- | --- | --- | --- | --- |
| exit status | none: `main`'s result | `report()` is a pure call a test makes | the program's own enum | no | no | Rust's `ExitCode`, `Termination` |
| `Command.spawn!` | `$ Process`, granted by program | `ScriptedProcess.reply_spawn` | `ProcessError`, as `run!` | yes: it starts a process | no | Rust's |
| `Child.wait!` | the child's | the scripted status | `ProcessError.Other` | yes | no: consumes | Rust's |
| `Child.kill`, drop | the child's | records `Killed`, `Dropped` | none | no: sending waits for nothing | no: an owned value (owner's choice) | Rust's `kill` |
| pipes `read!`, `write!` | the child's | scripted lines, recorded stdin | `IoError` | yes: a pipe may be empty or full | no: last release closes | Rust's `Read`/`Write` |
| `ProcessOutput.signal` | data | a scripted field | none | no | no | Rust's `signal()` |
| `canonicalize!` | `FsRead` | `MemoryFs` | `FsError` | yes | no | Rust's |
| `stat!` / `lstat!` | `FsRead` | `MemoryFs` | `FsError` | yes | no | Python's, question 1 |
| `read_link!` | `FsRead` | `MemoryFs` | `FsError`; a non-link is `.None` | yes | no | Rust's |
| `symlink!` | `FsWrite` | `MemoryFs` | `FsError` | yes | no | Rust's `unix::fs::symlink` |
| `set_permissions!`, `Entry.mode` | `FsWrite` | `MemoryFs` | `FsError`; a bad mode fails `require` | yes | no | Rust's name, Python's mode bits |
| `copy_dir_all!` | `FsRead + FsWrite` | every provider, with host-dialect helper paths | `CopyTreeError`: filesystem failure or destination inside source | yes | no | `copy_dir_all` follows `create_dir_all` |
| `write_atomic!` | `FsWrite` | every provider | `FsError` | yes | no | sibling file then rename |
| `std.io.Write`, `read_to_end!`, `io.copy!` | none | `Cursor`, any provider | `IoError` | yes | no | Rust's, Go's `io.Copy` |

- **Spec rules:** new rules in `spec/std/process.md` for spawning, `Child` and the
  output signal; in `spec/std/io.md` for `Write`; and in `spec/std/fs.md` for
  canonicalize, lstat, modes and `MemoryFs` symlinks. The language tier is unchanged.
- **Host parity:** Node uses `spawn` with `detached` and kills `-pid`, as today.
  Wasmtime uses `std::process` with `process_group(0)` and a reaper thread.
  Windows uses the existing Job and `TerminateJobObject`.
- **Grants:** `spawn!` checks the program as `run!` does. `canonicalize!` checks
  the resolved path, so a link out of the grant is `NotGranted`.
- **Phases** (about one hour each, each with conformance cases on both hosts):
  1. `std.io.Write`, `read_to_end!` and `copy!`, against `Cursor`.
  2. `stat!` follows; add `lstat!`; move `walk!` and `glob!`.
  3. `canonicalize!` and `read_link!`, with `MemoryFs` links.
  4. `symlink!`, `set_permissions!` and `Entry.mode`, with `MemoryFs` modes.
  5. Text helpers become free functions; delete the provider copies.
  6. `signal` field.
  7. `Child`, pipes and `spawn!` on Node, then on wasmtime, with drop and cancel tests.
  8. `ScriptedProcess.reply_spawn` and `spawned()`.
