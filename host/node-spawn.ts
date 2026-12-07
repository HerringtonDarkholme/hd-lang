// `Process.spawn!` and the `std.process.Child` handles on the Node host
// (std-process.spawn): the program thread's side. The children and their
// pipes live in the process worker (process-spawn.ts); a handle here is a
// number for a child or one of its pipes, never issued twice. A wait, a
// pipe read or a pipe write is a worker operation that the program polls,
// as a `run!` is, so other tasks run while it waits.
// cost: one control call per spawn, take, kill or release; one operation
// per wait, pipe chunk read or chunk written.
import { pendingOperation } from "./core.ts";
import { Err, Ok } from "./wire.ts";

type Dynamic = ReturnType<typeof JSON.parse>;
type DynamicRecord = Record<string, Dynamic>;

interface ChildEntry {
  worker: number;
  pid: number;
  name: string;
  stdin?: number;
}

interface PipeEntry {
  worker: number;
  child: number;
  stream: "stdin" | "stdout" | "stderr";
  closed: boolean;
}

// Shared start/poll/finish protocol for process lookup, execution and spawn.
export function waitForProcess(
  processClient: Dynamic,
  request: DynamicRecord,
  deliver: (result: Dynamic) => Dynamic,
  dispose?: (result: Dynamic) => void,
): Dynamic {
  const { ok: operation } = processClient.call(request);
  let result: Dynamic = null;
  const poll = () => {
    const outcome = processClient.call({ op: "wait_poll", operation });
    if (outcome.pending) {
      return false;
    }
    result = outcome;
    return true;
  };
  const finish = () => {
    try {
      return processClient.call({ op: "wait_finish", operation });
    } finally {
      dispose?.(result);
    }
  };
  if (poll()) {
    finish();
    return deliver(result);
  }
  return pendingOperation(
    poll,
    () => deliver(result),
    () => {
      try {
        return processClient.cancel({ op: "wait_abort", operation });
      } finally {
        dispose?.(null);
      }
    },
    () => {
      finish();
    },
    (ready: () => void) => processClient.subscribe(operation, ready),
  );
}

// The provider methods of `spawn` and of the three handle traits.
export function spawnProvider({
  processClient,
  prepare,
  stdioSources,
  groups,
}: DynamicRecord): DynamicRecord {
  const children = new Map<number, ChildEntry>();
  const pipes = new Map<number, PipeEntry>();
  let next = 1;
  for (const [kind, input] of [
    [1, true],
    [2, false],
  ] as const) {
    stdioSources?.register(kind, {
      has: (id: number) => {
        const pipe = pipes.get(id);
        return pipe !== undefined && !pipe.closed && (pipe.stream === "stdin") === input;
      },
      take: (id: number) => {
        const pipe = pipes.get(id)!;
        pipes.delete(id);
        return { tag: "ChildPipe", pipe: pipe.worker, stream: pipe.stream };
      },
    });
  }
  // A worker operation the program waits for; `deliver` makes its result
  // the program's value.
  const wait = (request: DynamicRecord, deliver: (result: Dynamic) => Dynamic): Dynamic =>
    waitForProcess(processClient, request, deliver);
  const closed = () => Err({ tag: "Closed" });
  const take = (number: number, stream: PipeEntry["stream"]): number | null => {
    const child = children.get(number);
    if (!child) {
      return null;
    }
    const taken = processClient.call({ op: "child_take", child: child.worker, stream });
    if (!taken.ok) {
      return null;
    }
    const pipe = next++;
    pipes.set(pipe, { worker: taken.pipe, child: child.worker, stream, closed: false });
    if (stream === "stdin") {
      child.stdin = pipe;
    }
    return pipe;
  };
  return {
    // std-process.spawn: `run!`'s checks, then the child starts at once.
    spawn: (command: DynamicRecord) => {
      const prepared = prepare(command);
      if (prepared.ok === false) {
        return prepared;
      }
      if (command.input?.tag === "Append") {
        return Err({ tag: "Other", message: "standard input cannot append to a path" });
      }
      if (command.input?.tag === "Stdout") {
        return Err({ tag: "Other", message: "Stdio.Stdout is valid only for stderr" });
      }
      let sources;
      try {
        sources = stdioSources.claim(command, true);
      } catch (error) {
        return Err({ tag: "Other", message: (error as Error).message });
      }
      const { program, args, cwd, env } = prepared.value;
      return waitForProcess(
        processClient,
        {
          op: "spawn_start",
          groups: groups ?? null,
          program,
          args,
          cwd,
          env,
          input: sources.destinations[0],
          stdout: sources.destinations[1],
          stderr: sources.destinations[2],
        },
        (started: Dynamic) => {
          if (started.error) {
            const { code, message } = started.error;
            if (code === "ENOENT") {
              return Err({ tag: "NotFound", program: command.program });
            }
            if (code === "EACCES" || code === "EPERM") {
              return Err({ tag: "PermissionDenied", program: command.program });
            }
            return Err({
              tag: "Other",
              message:
                message === "stdio source is closed or already moved"
                  ? message
                  : `cannot run ${JSON.stringify(command.program)}: ${message}`,
            });
          }
          const number = next++;
          children.set(number, { worker: started.ok, pid: started.pid, name: command.program });
          return Ok(number);
        },
        (result: Dynamic) => sources.dispose(Boolean(result?.ok)),
      );
    },
    "ChildProcess.id": (number: number) => children.get(number)?.pid ?? 0,
    "ChildProcess.kill": (number: number) => {
      const child = children.get(number);
      if (child) {
        processClient.call({ op: "child_kill", child: child.worker });
      }
    },
    "ChildProcess.terminate": (number: number) => {
      const child = children.get(number);
      if (child) {
        processClient.call({ op: "child_terminate", child: child.worker });
      }
    },
    // std-process.child.wait: the worker closes the input and drains the
    // pipes still attached before it answers.
    "ChildProcess.try_wait": (number: number) => {
      const child = children.get(number);
      if (!child) {
        return Err({ tag: "Other", message: "the child was released" });
      }
      const result = processClient.call({ op: "child_try_wait", child: child.worker });
      return result.ok ? Ok(result.value) : result;
    },
    "ChildProcess.wait": (number: number) => {
      const child = children.get(number);
      if (!child) {
        return Err({ tag: "Other", message: "the child was released" });
      }
      // `wait` ends the handle: `Child` releases nothing after it.
      children.delete(number);
      const input = child.stdin === undefined ? undefined : pipes.get(child.stdin);
      if (input) {
        input.closed = true;
      }
      return wait({ op: "child_wait_start", child: child.worker }, (result) =>
        result.ok ? Ok({ ...result.value, program: child.name }) : result,
      );
    },
    "ChildProcess.take_stdin": (number: number) => take(number, "stdin"),
    "ChildProcess.take_stdout": (number: number) => take(number, "stdout"),
    "ChildProcess.take_stderr": (number: number) => take(number, "stderr"),
    // std-process.child.drop: the group is killed at once; the worker reaps.
    "ChildProcess.release": (number: number) => {
      const child = children.get(number);
      if (child) {
        children.delete(number);
        processClient.call({ op: "child_release", child: child.worker });
      }
    },
    "ChildStdin.host_handle": (number: number) => BigInt(number),
    "ChildOutput.host_handle": (number: number) => BigInt(number),
    "ChildStdin.write": (number: number, bytes: Uint8Array) => {
      const pipe = pipes.get(number);
      if (!pipe || pipe.closed) {
        return closed();
      }
      return wait(
        { op: "child_write_start", child: pipe.child, pipe: pipe.worker, bytes },
        (result) => (result.ok ? Ok(undefined) : result),
      );
    },
    "ChildStdin.flush": (number: number) => {
      const pipe = pipes.get(number);
      return pipe && !pipe.closed ? Ok(undefined) : closed();
    },
    "ChildStdin.close": (number: number) => {
      const pipe = pipes.get(number);
      if (pipe && !pipe.closed) {
        pipe.closed = true;
        processClient.call({ op: "child_close_stdin", child: pipe.child, pipe: pipe.worker });
      }
    },
    "ChildOutput.read": (number: number, max: number) => {
      const pipe = pipes.get(number);
      if (!pipe || pipe.stream === "stdin") {
        return closed();
      }
      if (max === 0) {
        return Ok(new Uint8Array(0));
      }
      return wait(
        { op: "child_read_start", child: pipe.child, pipe: pipe.worker, stream: pipe.stream, max },
        (result) => result,
      );
    },
  };
}
