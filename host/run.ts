// `hd run` on V8 (Node): one instance of the program, `hd.init` then
// `hd.poll` to completion (core.ts); its status is the process's.
// `argv[3]`, when it ends in `.json`, is the run's configuration that `hd`
// writes: the program's `Args.program` (`program`), its capability grant
// (`grants`), its `--time-limit` in milliseconds (`timeLimitMs`), the file
// where the host records the run end (endFile).
// The program's arguments follow (`cli.args.pass`). An `hd` that starts Node
// before it has compiled the program gives a pipe in place of both files, and
// then says through it in which directory they are (`awaited`). The conformance
// runner's configuration may name a fixture's runtime `profile` instead,
// whose providers profiles.ts holds.
//
// A run with a time limit (cli.limit.time) runs the instance in a worker
// thread. The host cuts its own waits at the deadline and reports the
// `time-limit` panic after flushing the program's output. A Wasm loop, or
// a read the host cannot cut, never returns to the host, so this main
// thread stops a worker still running a little past the deadline. Only
// this thread writes the timeout diagnostic: a worker that reaches its own
// deadline sends a typed report instead of writing it. A worker blocked
// in a system call, such
// as a read of a FIFO with no writer, does not stop, and Node cannot exit
// while it runs, so once the run has ended this thread kills the process
// if the worker has not exited soon after (node.ts `exitPast`). Standard
// input belongs to the input provider's I/O worker in both profiles.
//
// A signal no `Signals` wait takes ends this process by its default
// action, whether the program computes or waits (cli.cancel.kill), and
// `hd` then ends by the same signal.
//
// The CLI's signalFile retains original signal kinds; SIGUSR2 is only its
// wake hint. The `Signals` waits' source is in signals.ts.
import { runStatus } from "./gen/run-status.ts";
import { awaited } from "./node-lifetime.ts";
import { configureSignalRelay, connectSignals, serveSignals } from "./signals.ts";
import { createOutput } from "./output.ts";
import { runHere } from "./run-here.ts";
import { exitPast, PROGRAM_STACK, PROGRAM_TIME_LIMIT, reportIn } from "./run-support.ts";
import { panicOfReport } from "./startup.ts";
import type { RunResult, Sink } from "./core.ts";
import type { RunConfig } from "./run-here.ts";

type Dynamic = ReturnType<typeof JSON.parse>;
type DynamicRecord = Record<string, Dynamic>;

// Builtins come from `process.getBuiltinModule`, which skips the ESM
// facade an `import` builds (node.ts).
const { readFileSync, writeFileSync } = process.getBuiltinModule("node:fs");
const { isMainThread, MessageChannel, receiveMessageOnPort, Worker, workerData } =
  process.getBuiltinModule("node:worker_threads");

// How long past the deadline the main thread waits for the host to end
// the run on its own before it stops the worker.
const GRACE_MS = 50;

// The wall clock, comparable across threads.
const now = () => performance.timeOrigin + performance.now();

// Runs `module` in a worker until its deadline, `limit` milliseconds from
// now, and returns the status: the program's, or 3 for a worker it stopped.
function supervise({
  module,
  config,
  args,
  limit,
  output,
}: {
  module: WebAssembly.Module;
  config: RunConfig;
  args: string[];
  limit: number;
  output: DynamicRecord;
}): Promise<RunResult> {
  return new Promise((resolve, fail) => {
    const { port1: port, port2 } = new MessageChannel();
    const { port1: signals, port2: workerSignals } = new MessageChannel();
    const signalFlag = new Int32Array(new SharedArrayBuffer(4));
    const releaseSignals = serveSignals(signals, signalFlag);
    const outputConnection = output.connection();
    const worker = new Worker(new URL(import.meta.url), {
      workerData: {
        module,
        config,
        args,
        limit,
        port: port2,
        outputConnection,
        signals: workerSignals,
        signalFlag,
      },
      transferList: [port2, outputConnection.port, workerSignals],
      resourceLimits: PROGRAM_STACK,
      trackUnmanagedFds: false,
    });
    let result: RunResult | null = null;
    let ended = false;
    // Whether this thread has written the timeout diagnostic.
    let reported = false;
    // The deadline's timer, once the worker has started the program.
    let timer: ReturnType<typeof setTimeout> | undefined;
    // The label of the facts body the worker runs, or null: a time limit
    // that stops it names its facts (annot.fact.eval.panic-runtime).
    let fact: string | null = null;
    // A message is a timeout report, the facts body, or the program's status.
    const take = (message: Dynamic): void => {
      if (message.started !== undefined) {
        arm(message.started);
      } else if (message.fact !== undefined) {
        fact = message.fact;
      } else if (message.timeLimit !== undefined) {
        if (!reported) {
          reported = true;
          output.err(message.timeLimit);
        }
      } else {
        result = message.result;
      }
    };
    const end = (value: RunResult): void => {
      if (ended) {
        return;
      }
      ended = true;
      clearTimeout(timer);
      releaseSignals();
      port.close();
      output.drain().then(() => {
        exitPast([worker]);
        resolve(value);
      }, fail);
    };
    // What the worker sent before the deadline is written first; a worker
    // that ended the run itself is not stopped. The limit counts from when
    // the worker starts the program (`started`, its deadline), not from
    // its spawn: a loaded machine can take most of a short limit to boot
    // a worker, which then ran out of time before the program's first line.
    function arm(deadline: number): void {
      if (ended || timer !== undefined) {
        return;
      }
      timer = setTimeout(
        () => {
          for (let received; result === null && (received = receiveMessageOnPort(port));) {
            take(received.message);
          }
          if (result !== null) {
            return end(result);
          }
          worker.terminate();
          if (!reported) {
            output.err(reportIn(fact, PROGRAM_TIME_LIMIT));
          }
          const panic = panicOfReport(reportIn(fact, PROGRAM_TIME_LIMIT).slice("panic: ".length));
          end({ status: runStatus("Panic"), panic, trapped: true });
        },
        Math.max(0, deadline - now()) + GRACE_MS,
      );
    }
    port.on("message", (message) => {
      if (!ended) {
        take(message);
      }
    });
    worker.on("error", (error: Error) => {
      if (ended) {
        return;
      }
      ended = true;
      clearTimeout(timer);
      releaseSignals();
      port.close();
      fail(error);
    });
    worker.on("exit", () => {
      for (let received; !ended && (received = receiveMessageOnPort(port));) {
        take(received.message);
      }
      end(result ?? { status: 1, trapped: false });
    });
  });
}

// What `hd` reads of the end (`Record` of selfhost/src/unified/node.hd): the
// status (cli.exit.program), and the frames of a panic, which it names.
function runEnd({ panic, frames, cancelled, trapped, status }: RunResult) {
  if (panic) {
    return { status: 3, frames: frames ?? [] };
  }
  if (cancelled) {
    return { status: 130, frames: [] };
  }
  return { status: trapped ? 3 : status & 255, frames: [] };
}

if (isMainThread) {
  // Whether this process ever had another thread.
  let threads = false;
  process.on("worker", () => {
    threads = true;
  });
  const site = awaited();
  if (site !== null) {
    process.argv.splice(2, 0, `${site}/main.wasm`, `${site}/config.json`);
  }
  const bytes = readFileSync(process.argv[2]);
  const spec = process.argv[3] ?? "";
  const config: RunConfig = spec.endsWith(".json") ? JSON.parse(readFileSync(spec, "utf8")) : {};
  const args = process.argv.slice(spec.endsWith(".json") ? 4 : 3);
  const limit = config.timeLimitMs ?? null;
  const releaseRelay = configureSignalRelay(config.signalFile);
  const output = createOutput();
  // A supervised run shares the writer thread with its worker, and on
  // Windows every write uses it, so there it boots while the module
  // compiles. Otherwise writes go direct and a full pipe starts it.
  if (limit !== null || output.threaded()) {
    output.start();
  }
  try {
    const result =
      limit === null
        ? await runHere({ module: bytes, config, args, sink: output as Sink })
        : await supervise({
            module: await WebAssembly.compile(bytes),
            config,
            args,
            limit,
            output,
          });
    // The supervisor alone publishes the result, including a deadline
    // that won the race with a worker completing the guest.
    if (config.endFile) {
      writeFileSync(config.endFile, JSON.stringify(runEnd(result)));
    }
    process.exitCode = result.status;
  } finally {
    releaseRelay();
    await output.close();
  }
  // The program has ended, and its output is written: with nobody else here,
  // the end need not wait for V8 to take its heap apart, 4 ms. A thread may
  // be blocked in a system call, which `exitPast` waits for.
  if (!threads) {
    process.exit();
  }
} else {
  const { module, config, args, limit, port, outputConnection, signals, signalFlag } = workerData;
  const releaseSignals = connectSignals(signals, signalFlag);
  const output = createOutput(outputConnection);
  // The program's time starts now (`supervise`'s `arm`).
  const deadline = now() + limit;
  port.postMessage({ started: deadline });
  const result = await runHere({
    module,
    config,
    args,
    sink: {
      out: output.out,
      write: output.write,
      write_bytes: output.write_bytes,
      err: output.err,
      programTimeLimit: (text: string) => port.postMessage({ timeLimit: text }),
      fact: (label: string | null) => port.postMessage({ fact: label }),
    },
    deadline,
  });
  releaseSignals();
  port.postMessage({ result });
  port.close();
}
