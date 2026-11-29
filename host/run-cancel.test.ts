import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { fixture } from "./node-test-support.ts";

// A program whose first poll ends it cancelled with its cleanup run
// (core.ts `CANCELLED_END`), as an entry ends after a Ctrl-C's cancel.
function cancelled(): Uint8Array {
  const name = (text: string) => [text.length, ...Buffer.from(text)];
  const section = (id: number, bytes: number[]) => [id, bytes.length, ...bytes];
  const magic = [0, 0x61, 0x73, 0x6d, 1, 0, 0, 0];
  return Uint8Array.from([
    ...magic,
    ...section(1, [2, 0x60, 0, 0, 0x60, 1, 0x7f, 1, 0x7f]),
    ...section(3, [2, 0, 1]),
    ...section(5, [1, 0, 1]),
    ...section(7, [3, ...name("hd.init"), 0, 0, ...name("hd.poll"), 0, 1, ...name("hd.x"), 2, 0]),
    ...section(10, [2, 2, 0, 0x0b, 4, 0, 0x41, 0x7e, 0x0b]),
  ]);
}

// Preloads that send a Ctrl-C after the run settled its cancelled end. On
// one thread, right after `cancelled` is written. Under a supervisor, as
// the worker posts its status, which waits until the main thread has
// handled the signal: its listeners run in one emit, then the immediate.
const late = `
const fs = process.getBuiltinModule("node:fs");
const write = fs.writeSync;
fs.writeSync = function (fd, data, ...rest) {
  const n = write.call(this, fd, data, ...rest);
  if (fd === 2 && Buffer.from(data).toString().includes("cancelled")) {
    process.kill(process.pid, "SIGINT");
  }
  return n;
};
`;
const lateSupervised = `
import { syncBuiltinESMExports } from "node:module";
const threads = process.getBuiltinModule("node:worker_threads");
if (threads.isMainThread) {
  const heard = new Int32Array(new SharedArrayBuffer(4));
  const Worker = threads.Worker;
  threads.Worker = class extends Worker {
    constructor(url, options) {
      if (options?.workerData?.cell) options.workerData.heard = heard;
      super(url, options);
    }
  };
  syncBuiltinESMExports();
  process.on("SIGINT", () => setImmediate(() => {
    Atomics.store(heard, 0, 1);
    Atomics.notify(heard, 0);
  }));
} else if (threads.workerData?.heard) {
  const post = threads.MessagePort.prototype.postMessage;
  threads.MessagePort.prototype.postMessage = function (message, ...rest) {
    if (message?.status !== undefined) {
      process.kill(process.pid, "SIGINT");
      Atomics.wait(threads.workerData.heard, 0, 0);
    }
    return post.call(this, message, ...rest);
  };
}
`;

for (const supervised of [false, true]) {
  test(
    `a Ctrl-C after a cancelled end changes nothing (${supervised ? "supervised" : "one thread"})`,
    { skip: process.platform === "win32", timeout: 20_000 },
    (context) => {
      // A launcher makes the full host run the import-free program; the
      // status file is relative to the run's folder.
      const config = {
        cleanupMs: 1000,
        processLauncher: process.execPath,
        statusFile: "status",
        ...(supervised ? { timeLimitMs: 60_000 } : {}),
      };
      const root = fixture(context, {
        "cancelled.wasm": cancelled(),
        "config.json": JSON.stringify(config),
        "late.mjs": supervised ? lateSupervised : late,
      });
      const run = spawnSync(
        process.execPath,
        [
          "--import",
          "./late.mjs",
          fileURLToPath(new URL("./run.ts", import.meta.url)),
          "cancelled.wasm",
          "config.json",
        ],
        { cwd: root, encoding: "utf8", timeout: 15_000 },
      );
      assert.equal(run.stderr, "cancelled\n");
      // `hd` reports the recorded status, whether or not the late signal
      // ended the process (one thread: its default action does).
      assert.equal(readFileSync(join(root, "status"), "utf8"), "130\n");
      assert.deepEqual(
        [run.status, run.signal],
        supervised ? [130, null] : [null, "SIGINT"],
        run.stderr,
      );
    },
  );
}
