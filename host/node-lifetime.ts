// Native Node lifetime setup, before entry points snapshot process.argv.
// This module is shared by run, test, and session, including pure guests.
const { Worker } = process.getBuiltinModule("node:worker_threads");

// The native launcher appends this private footer after all guest arguments.
// Consume it before run/test/session reads argv; the guest sees its exact args.
// A worker can observe EOF even while the main thread runs non-yielding Wasm.
const ownerFooter = process.argv.at(-1);
if (process.platform === "darwin" && ownerFooter?.startsWith("--hd-node-owner-fd=")) {
  process.argv.pop();
  const fd = Number(ownerFooter.slice("--hd-node-owner-fd=".length));
  if (!Number.isSafeInteger(fd) || fd < 3) {
    throw new Error("invalid native owner fd");
  }
  watchOwner(fd);
}

// Ends this process, and its group, with the one that has the other end of
// `fd`. Linux does that by itself.
function watchOwner(fd: number): void {
  // cost: one worker and one readiness wait per native Node; no polling.
  const watcher = new Worker(
    `const { Socket } = require("node:net");
     const { workerData } = require("node:worker_threads");
     const stop = () => process.kill(-process.pid, "SIGKILL");
     new Socket({ fd: workerData, readable: true, writable: false })
       .on("end", stop).on("error", stop).resume();`,
    // Session launchers use --input-type=module; this tiny CJS worker must
    // not inherit that flag (or user preloads) from the guest entry point.
    // Streams of its own, never read: piping them into the process's opens
    // those, which makes a pipe there non-blocking.
    { eval: true, execArgv: [], stdout: true, stderr: true, workerData: fd },
  );
  watcher.on("error", () => process.kill(-process.pid, "SIGKILL"));
  // An async pipe wait lets worker termination interrupt normal shutdown;
  // a blocking readSync would leave Node joining a worker stuck in a syscall.
  // A live owner must not keep an otherwise completed Node process alive.
  watcher.unref();
}

// What `hd` says to a Node that it started before it had compiled the
// program, whose first argument names the pipe (`begin` of
// selfhost/src/unified/node.hd); null for another. Nothing more is to come
// then, and with an `hd` that ended before, this process ends. `ahead` is what
// this process can do before.
export function awaited(ahead: () => void = () => {}): string | null {
  const word = "--hd-node-waits-fd=";
  if (!process.argv[2]?.startsWith(word)) {
    return null;
  }
  const fd = Number(process.argv.splice(2, 1)[0].slice(word.length));
  ahead();
  const { closeSync, readSync } = process.getBuiltinModule("node:fs");
  const chunk = Buffer.alloc(4096);
  let said = Buffer.alloc(0);
  while (said.at(-1) !== 10) {
    const count = readSync(fd, chunk);
    if (count === 0) {
      process.exit();
    }
    said = Buffer.concat([said, chunk.subarray(0, count)]);
  }
  if (process.platform === "darwin") {
    watchOwner(fd);
  } else {
    closeSync(fd);
  }
  return said.toString("utf8", 0, said.length - 1);
}
