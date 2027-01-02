// The live process groups of the children an `hd run` host started, which
// `hd` kills once a signal has ended this process (cli.cancel.kill.children).
// A signal that takes its default action here runs no JavaScript, and each
// child leads a group of its own (`detached`), so nothing else ends them.
//
// The file is `hd`'s; each record is one 4-byte little-endian `write(2)` to
// it, opened for appending, so records from any thread never interleave: a
// child's process-group ID once it starts, and its negation once Node has
// reaped it. A signal between a child's start and its record leaves that
// child running, as on the in-process engine. cost: one open per process
// and one write per child start and exit.
import type { ChildProcess } from "node:child_process";

const { openSync, writeSync } = process.getBuiltinModule("node:fs");
const files = new Map<string, number>();

const write = (fd: number, group: number): void => {
  const record = Buffer.alloc(4);
  record.writeInt32LE(group);
  writeSync(fd, record);
};

// Records `child`'s group in the file `path` while it runs; nothing without
// a file, or on Windows, where a Job owns the children instead.
export function recordGroup(path: string | null | undefined, child: ChildProcess): void {
  const pid = child.pid;
  if (!path || process.platform === "win32" || pid === undefined) {
    return;
  }
  let fd = files.get(path);
  if (fd === undefined) {
    fd = openSync(path, "a");
    files.set(path, fd);
  }
  write(fd, pid);
  child.once("exit", () => write(fd, -pid));
}

const killed = new WeakSet<ChildProcess>();

/**
 * Kills the group that `child` leads. On macOS that misses a process that one of the group
 * is forking then. The child forks no more once it has ended, so what is left of its group
 * gets another then. Linux starts such a fork again, which finds the signal.
 */
export function killChildGroup(child: ChildProcess): void {
  const group = -child.pid!;
  process.kill(group, "SIGKILL");
  if (process.platform !== "darwin" || killed.has(child)) {
    return;
  }
  killed.add(child);
  child.once("exit", () => {
    try {
      process.kill(group, "SIGKILL");
    } catch {
      // Nobody was left.
    }
  });
}
