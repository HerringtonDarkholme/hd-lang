// `Process.spawn!` on the Node host (std-process.spawn, owner decision 1
// of #2474): the children a program spawned, owned by the process worker
// (process.ts), which answers these control calls. Each child leads a
// process group of its own (`detached`), so a kill or a release kills the
// group at once; the worker's `close`, which the host makes when the
// instance ends, a panic included, kills every child still live
// (std-process.child.panic).
//
// A pipe's bytes arrive on Node's event loop and wait in a queue until the
// program reads them; a taken pipe pauses past PAUSE_AT bytes, so a child
// that writes more than the program reads blocks, as with Rust's pipes.
// `wait` closes the input and waits for the exit and for each pipe still
// attached to end (std-process.child.wait), so a full untaken pipe cannot
// stall the child. cost: one control call per spawn, kill, take or
// release, and one operation per pipe chunk or wait.
import { ioError } from "./node-io.ts";
import { spawn } from "node:child_process";
import { closeSync, openSync } from "node:fs";
import { constants } from "node:os";
import type { ChildProcess } from "node:child_process";
import type { Readable } from "node:stream";

type Destination =
  | { tag: "Inherit" }
  | { tag: "Null" }
  | { tag: "Append"; path: string }
  | { tag: "Piped" };

export interface SpawnRequest {
  op: "spawn";
  program: string;
  args: string[];
  cwd: string;
  env: NodeJS.ProcessEnv;
  input: Destination | null;
  stdout: Destination | null;
  stderr: Destination | null;
}

export type SpawnControl =
  | SpawnRequest
  | { op: "child_kill" | "child_terminate" | "child_release" | "child_close_stdin"; child: number }
  | { op: "child_take"; child: number; stream: "stdin" | "stdout" | "stderr" }
  | { op: "child_read_start"; child: number; stream: "stdout" | "stderr"; max: number }
  | { op: "child_write_start"; child: number; bytes: Uint8Array }
  | { op: "child_wait_start" | "child_try_wait"; child: number };

// An operation's state, in the worker's table: `result` is set once.
export interface Pending {
  result: unknown;
  abort: () => void;
}

interface Pipe {
  stream: Readable;
  chunks: Buffer[];
  size: number;
  ended: boolean;
  failed: Error | null;
  taken: boolean;
  readers: { max: number; state: Pending }[];
}

interface Spawned {
  id: number;
  // Set once `wait` ends the handle: the entry goes when the wait does.
  waited: boolean;
  child: ChildProcess;
  exit: { status: number; signal: number | null } | null;
  stdinTaken: boolean;
  pipes: { stdout: Pipe | null; stderr: Pipe | null };
  waits: Pending[];
}

// The most a taken pipe holds before it pauses its child's writes.
const PAUSE_AT = 1 << 16;
const children = new Map<number, Spawned>();
let nextChild = 1;

const message = (error: unknown): string =>
  error instanceof Error ? error.message : String(error);

// The bytes `max` asks for, from the front of `pipe`'s queue.
const takeBytes = (pipe: Pipe, max: number): Buffer => {
  const parts: Buffer[] = [];
  let left = max;
  while (left > 0 && pipe.chunks.length > 0) {
    const head = pipe.chunks[0]!;
    if (head.length <= left) {
      parts.push(head);
      pipe.chunks.shift();
      left -= head.length;
    } else {
      parts.push(head.subarray(0, left));
      pipe.chunks[0] = head.subarray(left);
      left = 0;
    }
  }
  const bytes = parts.length === 1 ? parts[0]! : Buffer.concat(parts);
  pipe.size -= bytes.length;
  if (pipe.taken && pipe.size < PAUSE_AT) {
    pipe.stream.resume();
  }
  return bytes;
};

// Answers the readers waiting on `pipe`, oldest first.
const serveReaders = (pipe: Pipe): void => {
  while (pipe.readers.length > 0 && (pipe.size > 0 || pipe.ended || pipe.failed)) {
    const { max, state } = pipe.readers.shift()!;
    if (pipe.size > 0) {
      state.result = { ok: true, value: takeBytes(pipe, max) };
    } else if (pipe.failed) {
      state.result = {
        ok: false,
        error: ioError(pipe.failed, `read: ${pipe.failed.message}`),
      };
    } else {
      state.result = { ok: true, value: new Uint8Array(0) };
    }
  }
};

const settleWaits = (spawned: Spawned): void => {
  const { stdout, stderr } = spawned.pipes;
  const drained = (pipe: Pipe | null) => pipe === null || pipe.taken || pipe.ended;
  if (spawned.exit === null || !drained(stdout) || !drained(stderr)) {
    return;
  }
  const text = (pipe: Pipe | null) =>
    pipe === null || pipe.taken ? "" : Buffer.concat(pipe.chunks).toString("utf8");
  for (const state of spawned.waits.splice(0)) {
    state.result = {
      ok: true,
      value: { stdout: text(stdout), stderr: text(stderr), ...spawned.exit },
    };
  }
  if (spawned.waited) {
    children.delete(spawned.id);
  }
};

const pipeOf = (spawned: Spawned, stream: Readable | null): Pipe | null => {
  if (stream === null) {
    return null;
  }
  const pipe: Pipe = {
    stream,
    chunks: [],
    size: 0,
    ended: false,
    failed: null,
    taken: false,
    readers: [],
  };
  stream.on("data", (bytes: Buffer) => {
    pipe.chunks.push(bytes);
    pipe.size += bytes.length;
    if (pipe.taken && pipe.size >= PAUSE_AT) {
      stream.pause();
    }
    serveReaders(pipe);
  });
  stream.on("end", () => {
    pipe.ended = true;
    serveReaders(pipe);
    settleWaits(spawned);
  });
  stream.on("error", (error) => {
    pipe.failed = error;
    pipe.ended = true;
    serveReaders(pipe);
    settleWaits(spawned);
  });
  return pipe;
};

const stdioOf = (
  to: Destination | null,
  opened: number[],
): number | "pipe" | "inherit" | "ignore" => {
  if (to === null || to.tag === "Inherit") {
    return "inherit";
  }
  if (to.tag === "Null") {
    return "ignore";
  }
  if (to.tag === "Piped") {
    return "pipe";
  }
  const fd = openSync(to.path, "a");
  opened.push(fd);
  return fd;
};

// Signals the owned group; on Windows both operations use forced termination.
const signalGroup = (spawned: Spawned, signal: NodeJS.Signals): void => {
  const { child } = spawned;
  if (spawned.exit !== null || !child.pid) {
    return;
  }
  try {
    if (process.platform === "win32") {
      child.kill("SIGKILL");
    } else {
      process.kill(-child.pid, signal);
    }
  } catch {
    // Already gone.
  }
};

const killGroup = (spawned: Spawned): void => signalGroup(spawned, "SIGKILL");

const start = (request: SpawnRequest): unknown => {
  const opened: number[] = [];
  let child: ChildProcess;
  try {
    child = spawn(request.program, request.args, {
      cwd: request.cwd,
      env: request.env,
      detached: process.platform !== "win32",
      stdio: [
        stdioOf(request.input, opened),
        stdioOf(request.stdout, opened),
        stdioOf(request.stderr, opened),
      ],
      windowsHide: true,
    });
  } catch (error) {
    return { error: { code: (error as NodeJS.ErrnoException).code, message: message(error) } };
  } finally {
    for (const fd of opened) {
      closeSync(fd);
    }
  }
  if (child.pid === undefined) {
    // The spawn failed; its error event names why.
    return new Promise((resolve) => {
      child.once("error", (error: NodeJS.ErrnoException) =>
        resolve({ error: { code: error.code, message: error.message } }),
      );
    });
  }
  const id = nextChild++;
  const spawned: Spawned = {
    id,
    waited: false,
    child,
    exit: null,
    stdinTaken: false,
    pipes: { stdout: null, stderr: null },
    waits: [],
  };
  spawned.pipes = { stdout: pipeOf(spawned, child.stdout), stderr: pipeOf(spawned, child.stderr) };
  child.stdin?.on("error", () => {
    // A child that closed its input; a write reports it.
  });
  child.on("exit", (status, signal) => {
    const number = signal === null ? null : (constants.signals[signal] ?? null);
    spawned.exit = { status: status ?? 128 + (number ?? 0), signal: number };
    settleWaits(spawned);
  });
  children.set(id, spawned);
  return { ok: id, pid: child.pid };
};

const pending = (): Pending => ({ result: null, abort: () => {} });

type Started = (state: Pending) => unknown;
type Handler = (request: Dynamic, spawned: Spawned | undefined, started: Started) => unknown;
type Dynamic = ReturnType<typeof JSON.parse>;

const take = (request: Dynamic, spawned: Spawned | undefined): unknown => {
  if (!spawned) {
    return { ok: false };
  }
  if (request.stream === "stdin") {
    const ok = spawned.child.stdin !== null && !spawned.stdinTaken;
    spawned.stdinTaken = true;
    return { ok };
  }
  const pipe = spawned.pipes[request.stream as "stdout" | "stderr"];
  const ok = pipe !== null && !pipe.taken;
  if (pipe) {
    pipe.taken = true;
  }
  return { ok };
};

const readStart: Handler = (request, spawned, started) => {
  const state = pending();
  const pipe = spawned?.pipes[request.stream as "stdout" | "stderr"];
  if (pipe) {
    pipe.readers.push({ max: request.max, state });
    state.abort = () => {
      pipe.readers = pipe.readers.filter((reader) => reader.state !== state);
    };
    serveReaders(pipe);
  } else {
    state.result = { ok: false, error: { tag: "Closed" } };
  }
  return started(state);
};

const writeStart: Handler = (request, spawned, started) => {
  const state = pending();
  const stdin = spawned?.child.stdin;
  if (!stdin || stdin.writableEnded || stdin.destroyed) {
    state.result = { ok: false, error: { tag: "Closed" } };
  } else {
    stdin.write(request.bytes, (error) => {
      state.result = error
        ? { ok: false, error: ioError(error, `write: ${error.message}`) }
        : { ok: true, value: null };
    });
  }
  return started(state);
};

const waitStart: Handler = (_request, spawned, started) => {
  const state = pending();
  if (spawned) {
    spawned.child.stdin?.end();
    spawned.waited = true;
    spawned.waits.push(state);
    settleWaits(spawned);
  } else {
    state.result = { ok: false, error: { tag: "Other", message: "the child was released" } };
  }
  return started(state);
};

const handlers: Record<string, Handler> = {
  // One cached status lookup; no stdin close, output drain, or handle removal.
  child_try_wait: (_request, spawned) =>
    spawned
      ? { ok: true, value: spawned.exit?.status ?? null }
      : { ok: false, error: { tag: "Other", message: "the child was released" } },
  child_kill: (_request, spawned) => {
    if (spawned) {
      killGroup(spawned);
    }
    return { ok: null };
  },
  child_terminate: (_request, spawned) => {
    if (spawned) {
      signalGroup(spawned, "SIGTERM");
    }
    return { ok: null };
  },
  child_release: (request, spawned) => {
    if (spawned) {
      killGroup(spawned);
      spawned.child.stdin?.destroy();
      children.delete(request.child);
    }
    return { ok: null };
  },
  child_close_stdin: (_request, spawned) => {
    spawned?.child.stdin?.end();
    return { ok: null };
  },
  child_take: (request, spawned) => take(request, spawned),
  child_read_start: readStart,
  child_write_start: writeStart,
  child_wait_start: waitStart,
};

// Answers one spawn control call; `started` files a pending operation.
export function spawnControl(request: SpawnControl, started: Started): unknown {
  if (request.op === "spawn") {
    return start(request);
  }
  const handler = handlers[request.op];
  if (!handler) {
    throw new Error("unknown spawn control call");
  }
  return handler(request, children.get(request.child), started);
}

// The worker's close: every child still live is killed.
export function closeSpawned(): void {
  for (const spawned of children.values()) {
    killGroup(spawned);
  }
  children.clear();
}
