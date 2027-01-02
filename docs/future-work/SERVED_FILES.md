# Files Of Recorded Runs In hd

**Recommendation: not yet.** Keep the files of durable runs, REPL sessions, test
cases and Wasm programs in the host (`crates/hd_host/src/fs`) until `std` has files of its
own on Windows. Then move them in one step, without a second thread, and delete the
host's.

A plain native run on Linux or macOS makes its own file calls (`OsReader`, `OsWriter` and
`OsFile` of `lib/std/fs.hd`). The other kinds of run may not, and for sockets and HTTP the
host gives their calls to a second program on a thread of its own
([crates/hd_host/DESIGN.md §17.2](../../crates/hd_host/DESIGN.md#172-import-shapes)).
Should that program take file calls too?

## What A Call Costs

Microseconds a call, in release builds on Linux x86-64 with 4 cores, for a file of 16
bytes. The last column is a call of the second program that waits for nothing
(`UdpSocket.local_address`), so the thread alone.

| Run | `stat!` | `read_text!` | `append_text!` | `File.read!` | By the thread |
| --- | --- | --- | --- | --- | --- |
| native, hd's own calls | 0.5 | 1.5 | 1.4 | 0.2 | - |
| test case, the host's | 1.5 | 2.7 | 2.5 | 0.6 | + 32 |
| wasm32, the host's | 1.6 | 2.6 | 2.5 | 0.5 | + 32 |
| durable, the host's | 182 | 186 | 262 | not measured | + 32 |

A socket's call waits for a network, and a durable call for two syncs of the journal, so
32 µs are little there. A call on a regular file waits for nothing. By the thread it would
take 12 to 60 times as long, which a test suite or a build tool of many small files would
feel. The program also starts for each run or test case that makes a call, in about 1 ms,
and is compiled the first time, in two to three seconds (DESIGN.md's figures).

**Without the thread.** The program could run on the caller's thread, as it waits for
nothing: the host puts the message in its queue, polls it once and takes the reply. A whole
turn of an instance, which starts a wait, ends, is woken and is polled, takes 0.6 µs (20,000
sleeps of 1 ns), so a call would cost about 1 to 2 µs more than now. That is an estimate:
nothing is built. Only a special file waits, and its calls are the host's in a plain native
run too.

## Who Syncs, And Who Probes

- **Syncs.** The host syncs a file, and the directory of a new or renamed name, after the
  call and before its result is recorded (`fs/durable.rs`). Only who holds the open file
  can sync it, so this would move with the calls: the first message says that the run is
  durable, and a reply comes after the sync. The order of the journal stays. The test that
  reads the order of syncs (`resume/power_loss.rs`) needs them told to the host.
- **Probes.** The durable engine looks at a path before an intent and on resume
  ([The File Check](../compiler/durable-runs.md#the-file-check)). It does so with the
  runtime's authority, not the program's grants. The second program has the program's
  grants alone, and should have no more, so probes, and the name of a temporary directory
  that is drawn before the intent, stay in the host.

## How It Learns A Test Case's Directory

A test case's relative paths start at a directory of its own. Cases run side by side in one
process, so the process's own directory cannot be it. The first message would name it, and
hd's provider would start there, as it now starts at the process's for a limited grant. A
full grant would need the same, since its calls now take relative paths as they are.

## Whether Containment Stays As Strict

It would. Both providers open one directory at a time below a granted one and follow no
link at the last name (`fs/sandbox.rs`, `lib/std/fs_sandbox_internal.hd`), and the second
program has the run's own grants. Two checks say that they agree today:

- `crates/hd_command/tests/command/tests/files.hd` runs its programs on Node, natively, as
  durable runs and for wasm32: what a grant refuses, and a directory that becomes a link and
  back while the program works below it.
- 25 file programs of `spec/conformance/std/fs` and `std/io` were run in the same four ways,
  with full and with limited grants. All 50 results were the same.

The first check found one fault, which is fixed: a durable run with a limited `FsWrite`
failed at the first name that it made, since the host synced a handle that only names a
directory.

## What Would Be Gained

The reason to move is to have one provider instead of two. Today the move deletes nothing:
Windows, an embedder that offers no second program, special files and the probes all keep
the 3,500 lines of `crates/hd_host/src/fs`. It would add a third path through them, and its
tests. Results agree already.

Once `std` has Windows files, the same work ends with one provider. What is left in the host
is then special files, the probes and the drawing of a temporary name. So:

1. Give `std` its files on Windows, beside `lib/std/rt/file.hd`.
2. Serve the file calls of these runs on the caller's thread, with the run's directory and
   whether it is durable in the first message.
3. Delete the providers of `FsRead` and `FsWrite` in `crates/hd_host/src/fs`.

Prior art: Node's `fs.statSync` and its kind run on the caller's thread, and only the
asynchronous calls go to libuv's pool of threads.
