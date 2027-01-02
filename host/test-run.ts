// The case loop of `hd test` on V8 (Node), shared by `test.ts` and the
// driver conformance worker (`conformance-worker.ts`): the cases run in
// a worker thread that the caller's thread supervises, so a body that
// overruns its timeout or `--time-limit` is stopped (see `test.ts`).
// The supervising thread owns the process's signal source and serves it
// to each worker, as `run.ts` does for a supervised program, so a granted
// `Signals` waits on the same source (signals.ts).
import { runStatus } from "./gen/run-status.ts";
import { readFileSync } from "node:fs";
import { MessageChannel, parentPort, Worker, workerData } from "node:worker_threads";
import { runCases } from "./cases.ts";
import { PROGRAM_STACK } from "./run-support.ts";
import { connectSignals, serveSignals } from "./signals.ts";
import type { Worker as WorkerType } from "node:worker_threads";
import {
  createHost,
  nodeFiles,
  panicOfReport,
  PROGRAM_TIME_LIMIT,
  reportIn,
  timeLimitReport,
} from "./node.ts";

type Dynamic = ReturnType<typeof JSON.parse>;
type DynamicRecord = Record<string, Dynamic>;

// How long past a deadline the supervisor waits for a body to end on its
// own before it stops the worker.
const GRACE_MS = 50;

// The wall clock, comparable across threads.
const now = () => performance.timeOrigin + performance.now();
// Without a configuration file, `argv[3]` lists the cases alone, as
// `test:init:kind` (export indices and the registration function)
// separated by commas, which run with no arguments, no temporary
// directory and no grant limit.
const plain = (list: string): DynamicRecord => ({
  program: "",
  args: [],
  // A property case's engine (std.testing.engine), which the harness built.
  engine: process.env.HD_TEST_ENGINE ?? null,
  cases: list
    .split(",")
    .filter((item) => item !== "")
    .map((item) => {
      const [test, init, kind] = item.split(":");
      return {
        test: Number(test),
        init: Number(init),
        kind: kind ?? "it",
        tempDir: null,
        seed: null,
        grants: {},
      };
    }),
});
export function configOf(spec: string): Dynamic {
  return spec.endsWith(".json") ? JSON.parse(readFileSync(spec, "utf8")) : plain(spec);
}

// A worker that has loaded this module and waits for the run it is posted
// (`{ module, config, start }`), or null. A thread loads the host in about
// 40-60 ms, so a caller starts one ahead (`prestart`) while it compiles the
// program or builds the next one. It runs one program and is never reused,
// so each program still gets a fresh thread. Unreferenced while it waits,
// so it never keeps the process alive.
let spare: { worker: WorkerType; exited: boolean } | null = null;

function startWorker(): { worker: WorkerType; exited: boolean } {
  const worker = new Worker(new URL(import.meta.url), {
    workerData: { hdTestRun: true },
    resourceLimits: PROGRAM_STACK,
    trackUnmanagedFds: false,
  });
  const started = { worker, exited: false };
  worker.once("exit", () => {
    started.exited = true;
  });
  return started;
}

// Starts the next run's worker now, unless one already waits.
export function prestart(): void {
  if (spare === null || spare.exited) {
    spare = startWorker();
    spare.worker.unref();
    // A spare that fails to load is replaced when it is taken; the run's
    // own worker reports a failure that happens again.
    spare.worker.on("error", () => {});
  }
}

// The waiting worker, or a new one, given its run and its own port to
// this thread's signal source. Returns the worker and the release of the
// signal waits it holds, which the caller calls once the worker has ended.
// cost: one channel and a 4-byte flag per worker start, never per case.
function takeWorker(run: DynamicRecord): { worker: WorkerType; releaseSignals: () => void } {
  const taken = spare !== null && !spare.exited ? spare : startWorker();
  spare = null;
  taken.worker.ref();
  const { port1, port2 } = new MessageChannel();
  const signalFlag = new Int32Array(new SharedArrayBuffer(4));
  const releaseSignals = serveSignals(port1, signalFlag);
  taken.worker.postMessage({ ...run, signals: port2, signalFlag }, [port2]);
  return { worker: taken.worker, releaseSignals };
}

// Runs the cases in a worker from `start` (a case index, and for a table
// resumed after a stopped row, its next row and its row count), restarting
// it after each run it stops for overrunning its timeout. Each result
// line goes to `writeOut`. Returns the workers it stopped.
export async function supervise(
  module: WebAssembly.Module,
  config: Dynamic,
  writeOut: (text: string) => void,
): Promise<WorkerType[]> {
  let start = { case: 0, row: 0, rows: 0 };
  const stoppedWorkers: WorkerType[] = [];
  while (start.case < config.cases.length) {
    start = await new Promise((next, fail) => {
      const { worker, releaseSignals } = takeWorker({ module, config, start });
      // What the worker runs: its case, the row of a table and its count,
      // and the current run's timeout.
      let at = { ci: start.case, row: start.row > 0 ? start.row : null, rows: start.rows || null };
      let timer: NodeJS.Timeout | null = null;
      let stopped = false;
      // When the case's or row's `--time-limit` ends, and the current
      // run's timeout (`at`, `ms`); the earlier of the two stops the run.
      let limitAt: number | null = null;
      let timeout: { at: number; ms: number } | null = null;
      // The label of the facts body the run is in, or null: a stop names
      // its facts (annot.fact.eval.panic-runtime).
      let fact: string | null = null;
      // The best counterexample of the property being shrunk, which a stop
      // reports instead of the timeout (std-testing.prop.shrink-timeout).
      let best: Dynamic = null;
      // The formatted input of the property case currently running its body,
      // sent by `show` before the body starts (std-testing.prop.failure-input).
      let input: string | null = null;
      const clear = () => {
        if (timer !== null) {
          clearTimeout(timer);
        }
        timer = null;
      };
      const arm = () => {
        clear();
        const program = limitAt !== null && (timeout === null || limitAt <= timeout.at);
        const target = program ? limitAt : timeout?.at;
        if (target === undefined || target === null) {
          return;
        }
        timer = setTimeout(
          () => stop(program ? null : timeout!.ms),
          Math.max(0, target - now()) + GRACE_MS,
        );
      };
      // `ms` is the timeout that ran out, or null for the program's
      // `--time-limit`.
      const stop = (ms: number | null) => {
        stopped = true;
        worker.terminate();
        stoppedWorkers.push(worker);
        const context = config.cases[at.ci];
        if (best !== null) {
          if (best.regression !== null) {
            nodeFiles.write(best.regression.file, best.regression.text);
          }
          writeOut(JSON.stringify(best.record) + "\n");
          next({ case: at.ci + 1, row: 0, rows: 0 });
          return;
        }
        const shown = ms ?? config.timeLimitMs;
        const report = reportIn(fact, ms === null ? PROGRAM_TIME_LIMIT : timeLimitReport(ms));
        const line = {
          test: context.test,
          status: runStatus("Panic"),
          trapped: true,
          stdout: "",
          stderr: report,
          ...panicOfReport(report.slice("panic: ".length)),
          ...(input !== null ? { input } : {}),
          us: Math.round((shown + GRACE_MS) * 1000),
        };
        if (at.row !== null && at.rows !== null) {
          writeOut(JSON.stringify({ ...line, row: at.row, rows: at.rows }) + "\n");
          next(
            at.row + 1 < at.rows
              ? { case: at.ci, row: at.row + 1, rows: at.rows }
              : { case: at.ci + 1, row: 0, rows: 0 },
          );
        } else {
          writeOut(JSON.stringify(line) + "\n");
          next({ case: at.ci + 1, row: 0, rows: 0 });
        }
      };
      worker.on("message", (message: Dynamic) => {
        if (stopped) {
          return;
        }
        if (message.type === "line") {
          // A result ends the case or row being watched, so nothing is
          // left to stop until the next one begins. A stop between this
          // result and the worker's next message, or its exit, would
          // report the same case or row a second time.
          limitAt = null;
          timeout = null;
          best = null;
          input = null;
          clear();
          writeOut(message.text);
        } else if (message.type === "case") {
          limitAt = null;
          timeout = null;
          best = null;
          input = null;
          arm();
          at = { ci: message.ci, row: null, rows: null };
        } else if (message.type === "rows") {
          at.rows = message.rows;
          if (at.row === null) {
            at.row = 0;
          }
        } else if (message.type === "row") {
          limitAt = null;
          timeout = null;
          input = null;
          arm();
          at.row = message.row;
        } else if (message.type === "limit") {
          limitAt = message.at;
          arm();
        } else if (message.type === "deadline") {
          timeout = { at: message.at, ms: message.ms };
          arm();
        } else if (message.type === "done") {
          timeout = null;
          fact = null;
          input = null;
          arm();
        } else if (message.type === "fact") {
          fact = message.label;
        } else if (message.type === "input") {
          input = message.text;
        } else if (message.type === "best") {
          best = message;
        }
      });
      worker.on("error", fail);
      worker.on("exit", () => {
        clear();
        releaseSignals();
        if (!stopped) {
          next({ case: config.cases.length, row: 0, rows: 0 });
        }
      });
    });
  }
  return stoppedWorkers;
}

// The worker of a run's cases. Its rejection is the worker's `error` event.
async function caseWorker(): Promise<void> {
  // The run arrives once the supervisor takes this worker (`takeWorker`).
  const run: Dynamic = await new Promise((resolve) => parentPort!.once("message", resolve));
  const releaseSignals = connectSignals(run.signals, run.signalFlag);
  // A conformance fixture's runtime profile; `hd` never names one.
  const profile = run.config.profile ? await import("./profiles.ts") : null;
  await runCases(
    {
      module: run.module,
      // The property engine's module (std.testing.engine), compiled once
      // per worker.
      engine: run.config.engine ? new WebAssembly.Module(readFileSync(run.config.engine)) : null,
      config: run.config,
      createHost: (sink, env) => {
        env.module = run.module;
        if (run.config.nativeExecutable !== undefined) {
          env.nativeExecutable = run.config.nativeExecutable;
        }
        if (profile !== null) {
          env.providers = (io: DynamicRecord) => profile.providers(run.config.profile, io);
        }
        return createHost(sink, env);
      },
      files: nodeFiles,
      notify: (message) => parentPort!.postMessage(message),
      emit: (record) =>
        parentPort!.postMessage({ type: "line", text: JSON.stringify(record) + "\n" }),
    },
    run.start,
  );
  releaseSignals();
}

if (workerData?.hdTestRun === true) {
  void caseWorker();
}
