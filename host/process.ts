// A child's I/O belongs to this worker, so a synchronous hd:rt.block can
// keep polling sibling tasks. As with Net, control calls only start, probe,
// commit or cancel an operation; completion never posts unsolicited replies.
import { killChildGroup, recordGroup } from "./child-groups.ts";
import type { Readable } from "node:stream";
import {
  closeFileRoutes,
  closeUnrelayed,
  fileRouteConnection,
  routedStdio,
} from "./process-routing.ts";
import type { RoutedStdio } from "./process-routing.ts";
import { outputStdio } from "./process-stdio.ts";
import type { Destination, OutputStdio } from "./process-stdio.ts";
import { serve, notifyResult } from "./worker-control.ts";
import { closeSpawned, spawnControl } from "./process-spawn.ts";
import { executableSearch } from "./process-path.ts";
import type { Pending, SpawnControl, SpawnRequest } from "./process-spawn.ts";
import type { Flag } from "./worker-control.ts";
import { createServer } from "node:net";
import { randomUUID } from "node:crypto";
import { spawn } from "node:child_process";
import { openSync, closeSync } from "node:fs";
import { constants } from "node:os";
import { workerData } from "node:worker_threads";
import type { ChildProcess, StdioOptions } from "node:child_process";
import type { MessagePort } from "node:worker_threads";

interface SystemError extends Error {
  code?: string;
}

interface ProcessOutput {
  stdout: string | Uint8Array;
  stderr: string | Uint8Array;
  status: number;
  // The signal that ended the child (std-process.output.signal); a
  // Windows launcher's result has none.
  signal?: number | null;
}

type ProcessResult =
  | { timeout: true }
  | { error: { code?: string; message: string } }
  | { ok: ProcessOutput };

type OutputDestination = Destination;

interface ProcessStartRequest {
  op: "wait_start";
  launcher: string | null;
  // The file of the live child groups (child-groups.ts), or null.
  groups?: string | null;
  program: string;
  args: string[];
  cwd: string;
  env: NodeJS.ProcessEnv;
  input: string | Uint8Array;
  capture_bytes?: boolean;
  inherit?: boolean;
  stdout?: OutputDestination | null;
  stderr?: OutputDestination | null;
  timeout: number;
}

type ProcessControlRequest =
  | ProcessStartRequest
  | Exclude<SpawnControl, SpawnRequest>
  | (Omit<SpawnRequest, "op"> & { op: "spawn_start" })
  | { op: "which_start"; program: string; cwd: string; env: NodeJS.ProcessEnv }
  | { op: "wait_poll" | "wait_finish" | "wait_abort"; operation: number }
  | { op: "file_route_connect"; routePort: MessagePort }
  | { op: "close" };

interface ProcessState {
  result: ProcessResult | null;
  child: ChildProcess | null;
  timer: NodeJS.Timeout | null;
  closed: Promise<void>;
  abort: () => void;
}

interface WindowsStatus {
  timeout: boolean;
  error: SystemError | null;
  aborted: boolean;
}

interface ProcessWorkerData {
  port: MessagePort;
  flag: Flag;
  reactor?: Flag;
}

const systemError = (error: unknown): SystemError =>
  error instanceof Error ? (error as SystemError) : new Error(String(error));
const record = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null;
const clearTimer = (state: ProcessState): void => {
  if (state.timer !== null) {
    clearTimeout(state.timer);
  }
};
const detached = (): boolean => process.platform !== "win32";

const operations = new Map<number, ProcessState | Pending>();
// Aborted operations still own child reaping until the close event.
const children = new Set<ProcessState>();
let nextOperation = 1;
const brokenInput = new Set(["EPIPE", "ECONNRESET", "ENOTCONN", "EOF"]);
const MAX_BUFFER = 1 << 30;
const failure = (error: unknown): ProcessResult => {
  const detail = systemError(error);
  return { error: { code: detail.code, message: detail.message } };
};

function windowsResult(
  output: readonly Buffer[],
  status: WindowsStatus,
  captureBytes: boolean,
): ProcessResult {
  if (status.timeout) {
    return { timeout: true };
  }
  if (status.error) {
    return failure(status.error);
  }
  if (status.aborted) {
    return failure(new Error("process cancelled"));
  }
  const result: unknown = JSON.parse(Buffer.concat(output).toString("utf8"));
  const ok = record(result) ? result.ok : undefined;
  const captured = windowsOutput(ok, captureBytes);
  if (captured) {
    return { ok: captured };
  }
  const error = record(result) ? result.error : undefined;
  if (record(error) && typeof error.code === "string" && typeof error.message === "string") {
    return result as { error: { code: string; message: string } };
  }
  throw new Error("invalid result");
}

// Decode the launcher's two output forms at their shared protocol boundary.
function windowsOutput(ok: unknown, captureBytes: boolean): ProcessOutput | null {
  if (!record(ok) || !Number.isInteger(ok.status)) {
    return null;
  }
  const byteArray = (value: unknown): value is number[] =>
    Array.isArray(value) &&
    value.every((byte) => Number.isInteger(byte) && byte >= 0 && byte <= 255);
  if (captureBytes && byteArray(ok.stdout) && byteArray(ok.stderr)) {
    return {
      stdout: Uint8Array.from(ok.stdout),
      stderr: Uint8Array.from(ok.stderr),
      status: Number(ok.status),
      signal: null,
    };
  }
  if (!captureBytes && typeof ok.stdout === "string" && typeof ok.stderr === "string") {
    return ok as unknown as ProcessOutput;
  }
  return null;
}

// cost: one input traversal and one JSON encoding for either transport.
function launcherRequest(request: ProcessStartRequest): string {
  const input = typeof request.input === "string" ? request.input : Array.from(request.input);
  return JSON.stringify({ ...request, input }) + "\n";
}

// File descriptors are only needed through spawn: the child owns its copies.
function spawnChild(request: ProcessStartRequest, outputs?: OutputStdio): ChildProcess {
  const opened: number[] = [];
  const stream = (
    to: OutputDestination | null | undefined,
  ): number | "pipe" | "inherit" | "ignore" => {
    if (to == null) {
      return request.inherit ? "inherit" : "pipe";
    }
    if (to.tag === "Inherit") {
      return "inherit";
    }
    if (to.tag === "Null") {
      return "ignore";
    }
    if (to.tag === "Stdout") {
      throw new Error("Stdio.Stdout is valid only for stderr");
    }
    if (to.tag === "Descriptor") {
      return to.fd;
    }
    if (to.tag !== "Append") {
      throw new Error("stdio source was not prepared");
    }
    try {
      const fd = openSync(to.path, "a");
      opened.push(fd);
      return fd;
    } catch (error) {
      throw Object.assign(
        new Error(
          `cannot open output path ${JSON.stringify(to.path)}: ${systemError(error).message}`,
        ),
        { code: "EIO" },
      );
    }
  };
  try {
    // cost: one requested child and at most the two output descriptor opens.
    return spawn(request.program, request.args, {
      cwd: request.cwd,
      env: request.env,
      detached: detached(),
      stdio: [
        request.inherit ? "inherit" : "pipe",
        outputs?.stdout ?? stream(request.stdout),
        outputs?.stderr ?? stream(request.stderr),
      ],
      windowsHide: true,
    });
  } finally {
    outputs?.closeParents();
    for (const fd of opened) {
      closeSync(fd);
    }
  }
}

function captureStreams(
  child: ChildProcess,
  outputs: OutputStdio | undefined,
  sinks: {
    stdout: (bytes: Buffer) => void;
    stderr: (bytes: Buffer) => void;
    failed: (error: unknown) => void;
  },
): Readable | null {
  const merged = outputs?.reader ?? null;
  const output = merged ?? child.stdout;
  output?.on("data", sinks.stdout);
  child.stderr?.on("data", sinks.stderr);
  output?.on("error", sinks.failed);
  child.stderr?.on("error", sinks.failed);
  merged?.resume();
  return merged;
}

function begin(
  request: ProcessStartRequest,
  outputs?: OutputStdio,
  routing?: RoutedStdio,
): ProcessState {
  if (process.platform === "win32" || request.inherit) {
    return beginOwnedProcess(request, outputs, routing);
  }
  let reaped!: () => void;
  const state: ProcessState = {
    result: null,
    child: null,
    timer: null,
    closed: new Promise<void>((resolve) => {
      reaped = resolve;
    }),
    abort: () => {},
  };
  const closed = () => {
    children.delete(state);
    reaped();
  };
  const kill = () => {
    clearTimer(state);
    const child = state.child;
    if (!child?.pid || state.result !== null) {
      return;
    }
    try {
      killChildGroup(child);
    } catch (error) {
      if (systemError(error).code !== "ESRCH") {
        throw error;
      }
    }
    child.stdin?.destroy();
    child.stdout?.destroy();
    child.stderr?.destroy();
    outputs?.destroy();
    routing?.abort();
  };
  state.abort = kill;
  try {
    const child = spawnChild(request, outputs);
    recordGroup(request.groups, child);
    routing?.closeParents();
    state.child = child;
    children.add(state);
    let error: SystemError | null = null;
    let timeout = false;
    const stdout: Buffer[] = [],
      stderr: Buffer[] = [];
    let outSize = 0,
      errSize = 0;
    const failed = (reason: unknown) => {
      error ??= systemError(reason);
    };
    child.on("error", failed);
    child.stdin?.on("error", (reason) => {
      // A child that never started still reports its spawn error. A closed
      // reader drops remaining input, keeping the real output and status.
      if (!brokenInput.has(systemError(reason).code ?? "")) {
        failed(reason);
      }
    });
    const collect = (chunks: Buffer[], stream: "stdout" | "stderr") => (bytes: Buffer) => {
      if (stream === "stdout") {
        outSize += bytes.length;
      } else {
        errSize += bytes.length;
      }
      if (outSize > MAX_BUFFER || errSize > MAX_BUFFER) {
        failed(Object.assign(new Error("child output exceeds maxBuffer"), { code: "ENOBUFS" }));
        kill();
      } else {
        chunks.push(bytes);
      }
    };
    const merged = captureStreams(child, outputs, {
      stdout: collect(stdout, "stdout"),
      stderr: collect(stderr, "stderr"),
      failed,
    });
    child.on("close", (status, signal) => {
      let settled = false;
      const finish = (): void => {
        if (settled) {
          return;
        }
        settled = true;
        clearTimer(state);
        closed();
        if (timeout) {
          state.result = { timeout: true };
        } else if (error) {
          state.result = failure(error);
        } else {
          state.result = {
            ok: {
              stdout: request.capture_bytes
                ? Buffer.concat(stdout)
                : Buffer.concat(stdout).toString("utf8"),
              stderr: request.capture_bytes
                ? Buffer.concat(stderr)
                : Buffer.concat(stderr).toString("utf8"),
              status: status ?? 128 + (constants.signals[signal as NodeJS.Signals] ?? 0),
              signal:
                signal === null ? null : (constants.signals[signal as NodeJS.Signals] ?? null),
            },
          };
        }
      };
      const complete = () => {
        void (routing?.finish() ?? Promise.resolve()).catch(failed).finally(finish);
      };
      // ChildProcess knows only its own pipe objects; a shared inherited
      // endpoint can still have unread bytes when the child close event fires.
      if (merged && !merged.readableEnded && !merged.destroyed) {
        merged.once("end", complete);
        merged.once("close", complete);
      } else {
        complete();
      }
    });
    if (Number.isFinite(request.timeout)) {
      const deadline = Date.now() + request.timeout;
      const expire = () => {
        const left = deadline - Date.now();
        if (left <= 0) {
          timeout = true;
          kill();
        } else {
          state.timer = setTimeout(expire, Math.min(left, 2_147_483_647));
        }
      };
      expire();
    }
    child.stdin?.end(request.input);
  } catch (error) {
    outputs?.destroy();
    routing?.abort();
    kill();
    state.result = failure(error);
    if (!state.child) {
      closed();
    }
  }
  return state;
}

function helperStdio(
  request: ProcessStartRequest,
  outputs: OutputStdio | undefined,
  inherited: boolean,
): StdioOptions {
  if (outputs) {
    return [request.inherit ? "inherit" : "pipe", outputs.stdout, outputs.stderr];
  }
  return inherited ? "inherit" : ["pipe", "pipe", "pipe"];
}

function closePrepared(outputs?: OutputStdio, routing?: RoutedStdio): void {
  outputs?.closeParents();
  routing?.closeParents();
}

function watchHelper(child: ChildProcess, failed: (reason: unknown) => void): void {
  child.on("error", (reason) =>
    failed(new Error(`cannot start Windows processLauncher: ${reason.message}`)),
  );
  child.stdin?.on("error", (reason) => {
    if (!brokenInput.has(systemError(reason).code ?? "")) {
      failed(reason);
    }
  });
  child.stdout?.on("error", failed);
  child.stderr?.on("error", failed);
}

function captureProtocol(
  child: ChildProcess,
  collect: (bytes: Buffer) => void,
  ended: () => void,
): void {
  child.stdout?.on("data", collect);
  child.stdout?.on("end", ended);
  child.stderr?.resume();
}

function helperInput(child: ChildProcess, request: ProcessStartRequest, external: boolean): void {
  if (external) {
    child.stdin?.end(request.input);
  } else {
    child.stdin?.write(launcherRequest(request));
  }
}

function withGuestOutput(
  result: ProcessResult,
  request: ProcessStartRequest,
  external: boolean,
  buffers: { out: Buffer[]; err: Buffer[] },
): ProcessResult {
  if (external && "ok" in result) {
    result.ok.stdout = request.capture_bytes
      ? Buffer.concat(buffers.out)
      : Buffer.concat(buffers.out).toString("utf8");
    result.ok.stderr = request.capture_bytes
      ? Buffer.concat(buffers.err)
      : Buffer.concat(buffers.err).toString("utf8");
  }
  return result;
}

// The helper creates the child suspended and assigns its Job before resuming
// it. Closing this lifetime pipe asks the helper to kill and reap the Job.
// Terminating the helper during spawn could strand an unassigned child.
function beginOwnedProcess(
  request: ProcessStartRequest,
  outputs?: OutputStdio,
  routing?: RoutedStdio,
): ProcessState {
  let resolveClosed!: () => void;
  const state: ProcessState = {
    result: null,
    child: null,
    timer: null,
    closed: new Promise<void>((resolve) => {
      resolveClosed = resolve;
    }),
    abort: () => {},
  };
  const closed = () => {
    children.delete(state);
    resolveClosed();
  };
  let control: import("node:stream").Writable | null = null;
  let connect: (socket: import("node:net").Socket) => void = () => {};
  const path =
    process.platform === "win32"
      ? `\\\\.\\pipe\\hd-process-${process.pid}-${randomUUID()}`
      : `/tmp/hd-process-${process.pid}-${randomUUID()}`;
  // An inherited output must not share the helper's captured JSON protocol.
  const external = outputs !== undefined;
  const protocolRequest = external
    ? { ...request, inherit: true, stdout: null, stderr: null }
    : request;
  const inherited =
    external ||
    request.inherit ||
    request.stdout?.tag === "Inherit" ||
    request.stderr?.tag === "Inherit";
  const server = inherited
    ? createServer((socket) => {
        server!.close();
        connect(socket);
      })
    : null;
  let aborted = false;
  let settle = () => {};
  const abort = () => {
    clearTimer(state);
    if (aborted || state.result !== null) {
      return;
    }
    aborted = true;
    control?.destroy();
    outputs?.destroy();
    routing?.abort();
    settle();
  };
  state.abort = abort;
  if (typeof request.launcher !== "string" || request.launcher.length === 0) {
    state.result = failure(
      new Error(
        (process.platform === "win32" ? "Windows Process" : "Inherited Process") +
          " requires an explicit processLauncher path",
      ),
    );
    closed();
    return state;
  }
  const launch = () => {
    if (aborted) {
      server?.close();
      closed();
      return;
    }
    try {
      const child = spawn(
        request.launcher!,
        inherited ? ["--process-job", path] : ["--process-job"],
        {
          stdio: helperStdio(request, outputs, Boolean(inherited)),
          windowsHide: true,
        },
      );
      closePrepared(outputs, routing);
      state.child = child;
      control = child.stdin;
      children.add(state);
      let error: SystemError | null = null,
        timeout = false,
        size = 0;
      const output: Buffer[] = [];
      const guestOut: Buffer[] = [],
        guestErr: Buffer[] = [];
      let guestDone = !external;
      let guestOutSize = 0,
        guestErrSize = 0;
      let exited = false,
        ended = false,
        framed = false;
      const failed = (reason: unknown) => {
        error ??= systemError(reason);
      };
      watchHelper(child, failed);
      // Each guest stream is independently bounded by the helper. JSON can
      // expand one byte to six, on both streams; its framing is not guest data.
      const collect = (bytes: Buffer) => {
        size += bytes.length;
        if (size > 12 * MAX_BUFFER + 1024) {
          failed(new Error("Windows processLauncher output exceeds its protocol bound"));
          abort();
        } else {
          output.push(bytes);
          framed ||= bytes.includes(10);
          settle();
        }
      };
      if (!external) {
        captureProtocol(child, collect, () => {
          ended = true;
          settle();
        });
      }
      const collectGuest = (chunks: Buffer[], error: boolean) => (bytes: Buffer) => {
        if (error) {
          guestErrSize += bytes.length;
        } else {
          guestOutSize += bytes.length;
        }
        if (guestOutSize > MAX_BUFFER || guestErrSize > MAX_BUFFER) {
          failed(Object.assign(new Error("child output exceeds maxBuffer"), { code: "ENOBUFS" }));
          abort();
        } else {
          chunks.push(bytes);
        }
      };
      const merged = external
        ? captureStreams(child, outputs, {
            stdout: collectGuest(guestOut, false),
            stderr: collectGuest(guestErr, true),
            failed,
          })
        : null;
      connect = (socket) => {
        control = socket;
        socket.on("error", failed);
        socket.on("data", collect);
        socket.on("end", () => {
          ended = true;
          settle();
        });
        if (aborted) {
          socket.destroy();
        } else {
          socket.write(launcherRequest(protocolRequest));
        }
      };
      settle = () => {
        if (
          state.result !== null ||
          !exited ||
          !guestDone ||
          (!framed && !ended && !timeout && !error && !aborted)
        ) {
          return;
        }
        clearTimer(state);
        try {
          state.result = withGuestOutput(
            windowsResult(output, { timeout, error, aborted }, request.capture_bytes ?? false),
            request,
            external,
            { out: guestOut, err: guestErr },
          );
        } catch {
          state.result = failure(new Error("invalid Windows processLauncher result"));
        } finally {
          // A Windows descendant can inherit the helper's protocol handles.
          // The framed reply already contains all guest output. After the
          // helper exits, waiting for protocol EOF would wait for unrelated
          // detached descendants too (including a live HTTP fixture server).
          control?.destroy();
          server?.close();
          child.stdout?.destroy();
          child.stderr?.destroy();
          closed();
        }
      };
      child.on("exit", (status, signal) => {
        exited = true;
        if (status !== 0 && !aborted && !timeout) {
          failed(new Error(`Windows processLauncher exited with ${signal ?? status}`));
        }
        settle();
      });
      child.on("close", () => {
        if (external) {
          const complete = () => {
            void (routing?.finish() ?? Promise.resolve()).catch(failed).finally(() => {
              guestDone = true;
              settle();
            });
          };
          if (merged && !merged.readableEnded && !merged.destroyed) {
            merged.once("end", complete);
            merged.once("close", complete);
          } else {
            complete();
          }
        }
        exited = true;
        if (!request.inherit || error) {
          ended = true;
        }
        settle();
      });
      // Keep stdin open after the single request; EOF is cancellation, not the
      // end of the guest's stdin (the helper owns that separately).
      helperInput(child, request, external);
      if (Number.isFinite(request.timeout)) {
        const deadline = Date.now() + request.timeout;
        const expire = () => {
          const left = deadline - Date.now();
          if (left <= 0) {
            timeout = true;
            abort();
          } else {
            state.timer = setTimeout(expire, Math.min(left, 2_147_483_647));
          }
        };
        expire();
      }
    } catch (reason) {
      outputs?.destroy();
      routing?.abort();
      abort();
      state.result = failure(reason);
      if (!state.child) {
        closed();
      }
    }
  };
  if (server) {
    children.add(state);
    server.on("error", (reason) => {
      state.result = failure(reason);
      closed();
    });
    server.listen(path, launch);
  } else {
    launch();
  }
  return state;
}

// Lookup is asynchronous in the existing process worker. Cancellation before
// it completes prevents a child start; a completed, unclaimed spawn is owned
// by the operation's abort until finish transfers it to the guest handle.
function search(
  request: {
    program: string;
    cwd: string;
    env: NodeJS.ProcessEnv;
    input?: unknown;
    stdout?: unknown;
    stderr?: unknown;
  },
  start: (path: string | null, own: (abort: () => void) => boolean) => Promise<unknown>,
): Pending {
  let cancelled = false;
  let abortChild = () => {};
  const state: Pending = {
    result: null,
    abort: () => {
      cancelled = true;
      abortChild();
    },
  };
  void executableSearch(request.program, request.cwd, request.env)
    .then(async (path) => {
      if (cancelled) {
        return;
      }
      const result = await start(path, (abort) => {
        abortChild = abort;
        if (cancelled) {
          abort();
        }
        return !cancelled;
      });
      if (!cancelled) {
        state.result = result;
      }
    })
    .catch((error) => {
      if (!cancelled) {
        state.result = failure(error);
      }
    })
    .finally(() => closeUnrelayed([request.input, request.stdout, request.stderr]));
  return state;
}
const absent = (): never => {
  throw Object.assign(new Error("program not found"), { code: "ENOENT" });
};
const register = (state: Pending): { ok: number } => {
  const operation = nextOperation++;
  operations.set(
    operation,
    notifyResult(state, workerData as ProcessWorkerData, `wait:${operation}`),
  );
  return { ok: operation };
};

function startSpawnSearch(request: Extract<ProcessControlRequest, { op: "spawn_start" }>): {
  ok: number;
} {
  return register(
    search(request, async (path, own) => {
      const started = await spawnControl(
        { ...request, op: "spawn", program: path ?? absent(), own },
        register,
      );
      if (record(started) && typeof started.ok === "number") {
        const child = started.ok;
        own(() => {
          spawnControl({ op: "child_release", child }, register);
        });
      }
      return started;
    }),
  );
}
function startRunSearch(request: ProcessStartRequest): { ok: number } {
  // Preserve the existing missing-launcher refusal before any lookup.
  // beginOwnedProcess returns immediately here and starts no child.
  if ((process.platform === "win32" || request.inherit) && !request.launcher) {
    const state = begin(request);
    closeUnrelayed([request.stdout, request.stderr]);
    return register(state);
  }
  return register(
    search(request, async (path, own) => {
      let outputs: OutputStdio | undefined;
      let routing: RoutedStdio | undefined;
      const routed = [request.stdout, request.stderr].some(
        (to) =>
          to?.tag === "Descriptor" ||
          to?.tag === "Positioned" ||
          to?.tag === "ChildPipe" ||
          to?.tag === "SpecialFile",
      );
      if (routed) {
        routing = await routedStdio([null, request.stdout, request.stderr]);
        if (!own(() => routing!.abort())) {
          return null;
        }
        outputs = await outputStdio(request.stdout, request.stderr, !request.inherit, routing);
        if (
          !own(() => {
            outputs!.destroy();
            routing!.abort();
          })
        ) {
          return null;
        }
      } else if (
        process.platform !== "win32" &&
        !request.inherit &&
        request.stderr?.tag === "Stdout"
      ) {
        outputs = await outputStdio(request.stdout, request.stderr, true);
        if (!own(outputs.destroy)) {
          return null;
        }
      }
      const child = begin({ ...request, program: path ?? absent() }, outputs, routing);
      own(child.abort);
      await child.closed;
      return child.result;
    }),
  );
}

const runProcess = (
  request: Exclude<ProcessControlRequest, { op: "file_route_connect" }>,
): unknown | Promise<{ ok: null }> => {
  switch (request.op) {
    case "which_start":
      return register(search(request, async (path) => ({ path })));
    case "spawn_start":
      return startSpawnSearch(request);
    case "wait_start":
      return startRunSearch(request);
    case "wait_poll": {
      const state = operations.get(request.operation);
      if (!state) {
        throw new Error("unknown process wait");
      }
      return state.result ?? { pending: true };
    }
    case "wait_finish": {
      const state = operations.get(request.operation);
      if (!state || state.result === null) {
        throw new Error("unfinished process wait");
      }
      operations.delete(request.operation);
      return { ok: null };
    }
    case "wait_abort":
      operations.get(request.operation)?.abort();
      operations.delete(request.operation);
      return { ok: null };
    case "close": {
      closeSpawned();
      closeFileRoutes();
      for (const state of operations.values()) {
        state.abort();
      }
      const waiting = [...children];
      for (const state of waiting) {
        state.abort();
      }
      operations.clear();
      return Promise.all(waiting.map((state) => state.closed)).then(() => ({ ok: null }));
    }
    default:
      // A spawned child's call (process-spawn.ts): a pending one is filed
      // as an operation, polled, finished and aborted as a run's is.
      return spawnControl(request, register);
  }
};

const run = (request: ProcessControlRequest): unknown | Promise<{ ok: null }> => {
  if (request.op === "file_route_connect") {
    fileRouteConnection(request.routePort);
    return { ok: null };
  }
  return runProcess(request);
};

const { port, flag } = workerData as ProcessWorkerData;
serve(port, flag, run, (request) => request.op === "close");
