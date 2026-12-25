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
    // those, which makes a pipe there non-blocking (stage-node.ts).
    { eval: true, execArgv: [], stdout: true, stderr: true, workerData: fd },
  );
  watcher.on("error", () => process.kill(-process.pid, "SIGKILL"));
  // An async pipe wait lets worker termination interrupt normal shutdown;
  // a blocking readSync would leave Node joining a worker stuck in a syscall.
  // A live owner must not keep an otherwise completed Node process alive.
  watcher.unref();
}
