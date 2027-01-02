// `hd test` on V8 (Node): test programs are compiled once, and the
// shared case loop (cases.ts) runs each case in its own fresh instance
// (docs/compiler/engines-and-test-runner.md §19.3). `argv[3]` is the run's
// configuration, a `.json` file that `hd test` writes: the program's
// `Args.program` and `args` (Test Environments), the package's executables
// and tasks that its `Process` provider starts by name (`programs`,
// cli.test.process), then per case its `test` and `init` export indices,
// its registration function's name as `kind`, its own `tempDir`, the base `seed` of a property test, its `grants`, its
// `snapshot` files, and its `regression` file. Standard input is closed
// (cli.test.env.stdin).
//
// This file keeps what needs Node: the files of the temporary directories,
// snapshots and regression streams on disk, the worker thread the cases
// run in, its supervision, and standard output.
//
// A case's `timeout` (`TestRunner.report_timeout`, std-testing.runner.timeout)
// fails a body that runs longer: the host checks it at the end of the run
// and cuts a wait at it, and since a Wasm loop never returns to the host,
// the cases run in a worker thread that this file's main thread
// supervises. When a body is still running a little past its deadline,
// the supervisor stops the worker, reports the run as a `time-limit`
// panic, and starts a new worker at the next row or case.
//
// A `--time-limit` (`timeLimitMs`, cli.limit.test) gives each case, and each
// row of a table, its own deadline, which the host cuts its waits at
// (core.ts `env.deadline`). A body still running past it is stopped the
// same way, with the report of a program that ran past its time limit.
// A worker stopped while blocked in a system call, such as a read of a FIFO
// with no writer, keeps running, and Node cannot exit while it does, so
// after the last case the supervisor kills the process if such a worker
// has not exited soon after (node.ts `exitPast`).
//
// One JSON line per result record (cases.ts) goes to standard output.
import { readFileSync } from "node:fs";
import { awaited } from "./node-lifetime.ts";
import { exitPast } from "./node.ts";
import { writeWhole } from "./pipe.ts";
import { configureSignalRelay } from "./signals.ts";
import { configOf, prestart, supervise } from "./test-run.ts";

type Dynamic = ReturnType<typeof JSON.parse>;

function writeOut(text: string): void {
  writeWhole(1, Buffer.from(text));
}

// The exit status of a Node older than the run's `node`, the repository
// package.json's `engines.node`, which `hd test` reports as it is
// (`Batch.failure` of `selfhost/src/command/node.hd`).
const OLD_NODE = 78;

// Whether Node `have` (`process.versions.node`, `major.minor.patch`) is
// older than `need`, compared as numbers part by part.
function olderThan(have: string, need: string): boolean {
  const ours = have.split(".").map(Number);
  const least = need.split(".").map(Number);
  for (let part = 0; part < least.length; part++) {
    if ((ours[part] ?? 0) !== least[part]) {
      return (ours[part] ?? 0) < least[part];
    }
  }
  return false;
}

// A batch shares compiled modules across worker chunks and uses one global
// job budget. Workers, instances and each case's host state remain fresh.
async function runBatch(batch: ReturnType<typeof JSON.parse>) {
  if (!Number.isSafeInteger(batch.jobs) || batch.jobs < 1) {
    throw new Error("the test batch needs a positive integer job count");
  }
  const tasks: {
    module: WebAssembly.Module;
    config: ReturnType<typeof JSON.parse>;
    program: number;
  }[] = [];
  const configs = batch.programs.map((entry: Dynamic) => configOf(entry.config));
  // The programs compile at once; V8 compiles each function lazily.
  const modules = await Promise.all(
    batch.programs.map((entry: Dynamic, program: number) =>
      configs[program].cases.length === 0 ? null : WebAssembly.compile(readFileSync(entry.wasm)),
    ),
  );
  // Each program's share of the job budget, by its share of the cases, and
  // at least one: a worker thread per share, so a test program split into
  // chunks (docs/compiler/engines-and-test-runner.md §19.1) starts about
  // `jobs` workers, plus one per chunk, not `jobs` per chunk.
  const total = configs.reduce((sum: number, config: Dynamic) => sum + config.cases.length, 0);
  for (let program = 0; program < batch.programs.length; program++) {
    const config = configs[program];
    const module = modules[program];
    if (module === null) {
      continue;
    }
    const share = Math.ceil((batch.jobs * config.cases.length) / total);
    const workers = Math.min(share, config.cases.length);
    const parts = Array.from({ length: workers }, () => [] as Dynamic[]);
    for (let index = 0; index < config.cases.length; index++) {
      parts[index % workers].push(config.cases[index]);
    }
    for (const cases of parts) {
      tasks.push({ module, config: { ...config, cases }, program });
    }
  }
  const stopped: Awaited<ReturnType<typeof supervise>> = [];
  let next = 0;
  await Promise.all(
    Array.from({ length: Math.min(batch.jobs, tasks.length) }, async () => {
      while (next < tasks.length) {
        const task = tasks[next++];
        const ended = await supervise(task.module, task.config, (text) =>
          writeOut(`${task.program}\t${text}`),
        );
        for (const worker of ended) {
          stopped.push(worker);
        }
      }
    }),
  );
  return stopped;
}

function needsNode(oldest: unknown): void {
  if (typeof oldest === "string" && olderThan(process.versions.node, oldest)) {
    process.stderr.write(
      `hd test runs on Node ${oldest} or newer, and \`node\` is ${process.versions.node}\n`,
    );
    process.exit(OLD_NODE);
  }
}

// An `hd` that still compiles the cases gives the oldest Node beside its
// pipe, and then says through that in which directory `batch.json` is.
const site = awaited(() => {
  needsNode(process.argv[2]);
  prestart();
});
if (site !== null) {
  process.argv.splice(2, 1, "--batch", `${site}/batch.json`);
}
const batch = process.argv[2] === "--batch" ? configOf(process.argv[3] ?? "") : null;
const config = batch ?? configOf(process.argv[3] ?? "");
needsNode(config.node);
// Each signal `hd` hears comes through its relay (`cli.cancel.test`).
configureSignalRelay(config.signalFile, true);
// The cases' worker loads the host while the program compiles.
prestart();
// Every result is written; `hd` reads the results, not the status.
if (batch !== null) {
  exitPast(await runBatch(batch));
} else {
  const compiled = await WebAssembly.compile(readFileSync(process.argv[2]));
  exitPast(await supervise(compiled, config, writeOut));
}
