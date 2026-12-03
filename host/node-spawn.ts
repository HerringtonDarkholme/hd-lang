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
}

interface PipeEntry {
  child: number;
  stream: "stdin" | "stdout" | "stderr";
  closed: boolean;
}

// Shared start/poll/finish protocol for process lookup, execution and spawn.
export function waitForProcess(
  processClient: Dynamic,
  request: DynamicRecord,
  deliver: (result: Dynamic) => Dynamic,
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
  const finish = () => processClient.call({ op: "wait_finish", operation });
  if (poll()) {
    finish();
    return deliver(result);
  }
  return pendingOperation(
    poll,
    () => deliver(result),
    () => processClient.cancel({ op: "wait_abort", operation }),
    () => {
      finish();
    },
    (ready: () => void) => processClient.subscribe(operation, ready),
  );
}

// The provider methods of `spawn` and of the three handle traits.
export function spawnProvider({ processClient, prepare }: DynamicRecord): DynamicRecord {
  const children = new Map<number, ChildEntry>();
  const pipes = new Map<number, PipeEntry>();
  let next = 1;
  // A worker operation the program waits for; `deliver` makes its result
  // the program's value.
  const wait = (request: DynamicRecord, deliver: (result: Dynamic) => Dynamic): Dynamic =>
    waitForProcess(processClient, request, deliver);
  const closed = () => Err({ tag: "Closed" });
  const take = (number: number, stream: PipeEntry["stream"]): number | null => {
    const child = children.get(number);
    if (!child || !processClient.call({ op: "child_take", child: child.worker, stream }).ok) {
      return null;
    }
    const pipe = next++;
    pipes.set(pipe, { child: child.worker, stream, closed: false });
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
      const { program, args, cwd, env } = prepared.value;
      return wait(
        {
          op: "spawn_start",
          program,
          args,
          cwd,
          env,
          input: command.input ?? null,
          stdout: command.stdout ?? null,
          stderr: command.stderr ?? null,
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
              message: `cannot run ${JSON.stringify(command.program)}: ${message}`,
            });
          }
          const number = next++;
          children.set(number, { worker: started.ok, pid: started.pid, name: command.program });
          return Ok(number);
        },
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
    "ChildStdin.write": (number: number, bytes: Uint8Array) => {
      const pipe = pipes.get(number);
      if (!pipe || pipe.closed) {
        return closed();
      }
      return wait({ op: "child_write_start", child: pipe.child, bytes }, (result) =>
        result.ok ? Ok(undefined) : result,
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
        processClient.call({ op: "child_close_stdin", child: pipe.child });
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
        { op: "child_read_start", child: pipe.child, stream: pipe.stream, max },
        (result) => result,
      );
    },
  };
}
