// The host trait of the program `hd` (`selfhost/src/host.hd` `Launcher`),
// for a build of `hd` that runs it on Node. Node has no file locks, and the
// compiler's driver is in Rust, so `hd --launcher`
// (`crates/hd_command/src/launcher.rs`) locks and compiles for the program: it
// answers one JSON line for each asked of it, and gives every lock back when
// this process ends.
//
// Its workers are `worker_threads` threads, each with an instance of the
// program (`Crew`, `launcher-worker.ts`).
//
// cost: one process for a program that locks a file or compiles, and a line each way per
// call; one thread and one instance per worker, one compilation for all of
// them, and a message each way per job.
import type { ChildProcessByStdio } from "node:child_process";
import type { Readable, Writable } from "node:stream";
import type { MessagePort } from "node:worker_threads";
import type { RunConfig } from "./run-here.ts";

const { spawn } = process.getBuiltinModule("node:child_process");
const { createInterface } = process.getBuiltinModule("node:readline");
const { readFileSync } = process.getBuiltinModule("node:fs");
const { Worker, MessageChannel, isMainThread, workerData } =
  process.getBuiltinModule("node:worker_threads");
const { pathToFileURL } = process.getBuiltinModule("node:url");

/** `hd --launcher`, whose errors are this process's. */
type Child = ChildProcessByStdio<Writable, Readable, null>;

type Result = { ok: true; value: unknown } | { ok: false; error: string };
type Reply = { id: number; value?: unknown; error?: string };

/** What the program asks: a method's name, or its name and argument. */
type Ask = string | Record<string, unknown>;

/** The `hd` at `path`, whose process starts with the first thing asked. */
class Host {
  readonly #path: string;
  readonly #flags: string[];
  #process: Child | undefined;
  readonly #waiting = new Map<number, (result: Result) => void>();
  #asked = 0;

  constructor(path: string, flags: string[]) {
    this.#path = path;
    this.#flags = flags;
  }

  #start(): Child {
    const child = spawn(this.#path, ["--launcher", ...this.#flags], {
      stdio: ["pipe", "pipe", "inherit"],
    });
    createInterface({ input: child.stdout }).on("line", (line) => {
      const { id, value, error }: Reply = JSON.parse(line);
      this.#answer(id, error === undefined ? { ok: true, value } : { ok: false, error });
    });
    const ended = (why: string): void => {
      this.#process = undefined;
      for (const id of this.#waiting.keys()) {
        this.#answer(id, { ok: false, error: `hd --launcher: ${why}` });
      }
    };
    child.on("error", (error) => ended(error.message));
    child.on("exit", (code) => ended(`it ended with ${code}`));
    child.stdin.on("error", () => {});
    return child;
  }

  #answer(id: number, result: Result): void {
    const answer = this.#waiting.get(id);
    this.#waiting.delete(id);
    this.#hold(this.#waiting.size > 0);
    answer?.(result);
  }

  /** Keeps this process running while an answer is to come, and only then. */
  #hold(busy: boolean): void {
    const streams = [this.#process, this.#process?.stdin, this.#process?.stdout];
    for (const stream of streams as ({ ref(): void; unref(): void } | undefined)[]) {
      if (busy) {
        stream?.ref();
      } else {
        stream?.unref();
      }
    }
  }

  ask(ask: Ask, file?: number): Promise<Result> {
    this.#process ??= this.#start();
    const child = this.#process;
    const id = this.#asked++;
    return new Promise((answer) => {
      this.#waiting.set(id, answer);
      this.#hold(true);
      child.stdin.write(`${JSON.stringify({ id, file, ask })}\n`);
    });
  }

  /** The same, for an answer that is bytes. */
  async bytes(ask: Ask, file?: number): Promise<Result> {
    const read = await this.ask(ask, file);
    return read.ok ? { ok: true, value: Uint8Array.from(read.value as number[]) } : read;
  }

  /** The file that `ask` opens, as the program's `LockFile`; null for none. */
  async open(ask: Ask): Promise<Result> {
    const opened = await this.ask(ask);
    if (!opened.ok || opened.value === null) {
      return opened;
    }
    const file = opened.value as number;
    const unit = (result: Result): Result => (result.ok ? { ok: true, value: undefined } : result);
    return {
      ok: true,
      value: {
        lock: async (shared: boolean) => unit(await this.ask({ lock: shared }, file)),
        try_lock: (shared: boolean) => this.ask({ try_lock: shared }, file),
        unlock: async () => unit(await this.ask("unlock", file)),
        read: () => this.bytes("read", file),
        write: async (bytes: Uint8Array) =>
          unit(await this.ask({ write: Array.from(bytes) }, file)),
        dispose: async () => {
          await this.ask("dispose", file);
        },
      },
    };
  }
}

type Answer = (answer: Uint8Array | null) => void;

/**
 * The workers of a command, by number. The first job for a number starts its
 * thread; one that ended answers its open jobs with null, and the next job
 * starts another.
 */
class Crew {
  readonly #workers = new Map<number, { port: MessagePort; open: Answer[] }>();
  #module: Promise<WebAssembly.Module> | undefined;

  async #start(member: number): Promise<{ port: MessagePort; open: Answer[] }> {
    // `run.js MODULE CONFIG ARGS` runs the command.
    const [, , program, config] = process.argv;
    this.#module ??= WebAssembly.compile(readFileSync(program));
    const module = await this.#module;
    const started = this.#workers.get(member);
    if (started) {
      return started;
    }
    const { port1: port, port2 } = new MessageChannel();
    const {
      grants,
      hostProviders,
      program: name,
    }: RunConfig = JSON.parse(readFileSync(config, "utf8"));
    // Beside `run.js`, where the program's glue is.
    const thread = new Worker(new URL("./launcher-worker.js", pathToFileURL(process.argv[1])), {
      workerData: { module, port: port2, config: { grants, hostProviders, program: name } },
      transferList: [port2],
    });
    thread.unref();
    const worker = { port, open: [] as Answer[] };
    this.#workers.set(member, worker);
    port.on("message", (answer: Uint8Array) => {
      worker.open.shift()?.(answer);
      if (worker.open.length === 0) {
        port.unref();
      }
    });
    const ended = (): void => {
      if (this.#workers.get(member) === worker) {
        this.#workers.delete(member);
      }
      worker.open.splice(0).forEach((answer) => answer(null));
      port.close();
    };
    thread.on("error", (error: Error) => {
      process.stderr.write(`error: ${error.message}\n`);
      ended();
    });
    thread.on("exit", ended);
    return worker;
  }

  async send(member: number, job: Uint8Array): Promise<Uint8Array | null> {
    const { port, open } = await this.#start(member);
    return new Promise((answer) => {
      open.push(answer);
      port.ref();
      port.postMessage(job, [job.buffer as ArrayBuffer]);
    });
  }
}

/** A worker's side: the jobs it was sent, in order. */
class Jobs {
  readonly #port: MessagePort;
  readonly #jobs: Uint8Array[] = [];
  #waits: ((job: Uint8Array) => void) | undefined;
  #running = false;

  constructor(port: MessagePort) {
    this.#port = port;
    port.on("message", (job: Uint8Array) => {
      const waits = this.#waits;
      this.#waits = undefined;
      if (waits) {
        waits(job);
      } else {
        this.#jobs.push(job);
      }
    });
  }

  next(answer: Uint8Array): Promise<Uint8Array> {
    if (this.#running) {
      this.#port.postMessage(answer, [answer.buffer as ArrayBuffer]);
    }
    this.#running = true;
    const job = this.#jobs.shift();
    return job ? Promise.resolve(job) : new Promise((waits) => (this.#waits = waits));
  }
}

/**
 * The program's `Launcher`, of the `hd` at `path`, its version and its thread
 * count. `flags` go to `hd --launcher`.
 */
export function launcher(path: string, version: string, threads: number, flags: string[] = []) {
  const host = new Host(path, flags);
  const crew = new Crew();
  const jobs = isMainThread ? null : new Jobs(workerData.port);
  return {
    version: () => version,
    default_jobs: () => threads,
    compile: (job: Uint8Array) => host.bytes({ compile: Array.from(job) }),
    prompt: async () => ({ ok: false, error: "this build of hd has no line editor" }),
    send: (member: number, job: Uint8Array) => crew.send(member, job),
    next: async (answer: Uint8Array) => (jobs ? jobs.next(answer) : null),
    releases: () => "https://github.com/",
    // A build that runs programs on Node loads no C library, so nothing asks
    // which are granted.
    target: () => null,
    default_engine: () => "node",
    granted: async () => ({ ok: false, error: "this build of hd loads no C library" }),
    lock_file: (file: string) => host.open({ lock_file: file }),
    existing_lock_file: (file: string) => host.open({ existing_lock_file: file }),
  };
}
