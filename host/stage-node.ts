// A Node process that runs compiler stages for an `hd` without Wasmtime
// (`crates/hd_stages/src/node/stages.rs`, which starts it): frames
// on standard input and output, one instance at a time.
//
// A frame is its kind, one byte, its payload's length, a little-endian
// `u32`, and the payload. `hd` sends `RUN`, whose payload is the module's
// path, and for a stage that reads one text, `DATA` with it. The process
// sends `COLUMN`s and `ASK`s, whose answer is one `DATA`, and at the end
// `DONE` or `FAILED`. So one side writes while the other reads: neither
// waits for a full pipe the other is not emptying.
//
// Reads and writes are synchronous, since a stage's call to its host is.
// A Node older than the first argument exits with `OLD_NODE`, as the test
// host's does (test.ts).
// The end of standard input ends the process: `hd` is done or gone. While
// a stage computes, the owner watch of node-lifetime.ts ends it instead.
//
// cost: one compile of each module, one instance per run, and per column
// one write, small ones gathered.
import "./node-lifetime.ts";
import { runStage } from "./stage.ts";
import type { StageCaller } from "./stage.ts";

const { readFileSync, readSync, writeSync } = process.getBuiltinModule("node:fs");
const { randomBytes } = process.getBuiltinModule("node:crypto");

const OLD_NODE = 78;

const RUN = 1;
const DATA = 2;
const COLUMN = 1;
const ASK = 2;
const DONE = 3;
const FAILED = 4;

/** Ends the process over a failed pipe. Not an exception: a stage's host
 * call would turn it into the stage's failure, sent inside the frame that
 * was cut, and `hd` would wait for the rest of it. */
function broken(why: string): never {
  process.stderr.write(`the stage host: ${why}\n`);
  process.exit(1);
}

const cell = new Int32Array(new SharedArrayBuffer(4));

/** Does a read or a write of a pipe. They block, unless something in Node
 * opened the pipe as a stream, which makes it say `EAGAIN` instead. */
function io(step: () => number): number {
  for (;;) {
    try {
      return step();
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "EAGAIN") {
        return broken(String(error));
      }
      Atomics.wait(cell, 0, 0, 1);
    }
  }
}

/** Fills `into` from standard input; false at its end, before a byte. */
function fill(into: Uint8Array): boolean {
  for (let at = 0; at < into.length;) {
    const start = at;
    const count = io(() => readSync(0, into, start, into.length - start, null));
    if (count === 0) {
      if (at === 0) {
        return false;
      }
      return broken("standard input ended inside a frame");
    }
    at += count;
  }
  return true;
}

function receive(kind: number): Uint8Array | null {
  const head = new Uint8Array(5);
  if (!fill(head)) {
    return null;
  }
  if (head[0] !== kind) {
    return broken(`frame kind ${head[0]}, not ${kind}`);
  }
  const payload = new Uint8Array(new DataView(head.buffer).getUint32(1, true));
  if (payload.length > 0 && !fill(payload)) {
    return broken("standard input ended inside a frame");
  }
  return payload;
}

const pending = new Uint8Array(65536);
let used = 0;

function write(bytes: Uint8Array): void {
  for (let at = 0; at < bytes.length;) {
    const start = at;
    at += io(() => writeSync(1, bytes, start, bytes.length - start));
  }
}

function flush(): void {
  write(pending.subarray(0, used));
  used = 0;
}

function put(bytes: Uint8Array): void {
  if (used + bytes.length > pending.length) {
    flush();
  }
  if (bytes.length > pending.length) {
    write(bytes);
  } else {
    pending.set(bytes, used);
    used += bytes.length;
  }
}

/** Sends a frame whose payload is `head`, then `bytes`. */
function send(kind: number, head: Uint8Array, bytes: Uint8Array): void {
  const start = new Uint8Array(5);
  start[0] = kind;
  new DataView(start.buffer).setUint32(1, head.length + bytes.length, true);
  put(start);
  put(head);
  put(bytes);
}

const none = new Uint8Array(0);
const caller: Omit<StageCaller, "source"> = {
  column(tag, width, bytes) {
    const head = new Uint8Array(5);
    new DataView(head.buffer).setUint32(0, tag, true);
    head[4] = width;
    send(COLUMN, head, bytes);
  },
  ask(request) {
    send(ASK, none, request);
    flush();
    const answer = receive(DATA);
    if (!answer) {
      // `hd` is gone, so nothing reads what this process would say.
      process.exit(0);
    }
    return answer;
  },
  hashSeed: () => randomBytes(8).readBigInt64LE(0),
  windowsPaths: process.platform === "win32",
};

const need = (process.argv[2] ?? "0").split(".").map(Number);
const have = process.versions.node.split(".").map(Number);
const differs = need.findIndex((part, k) => part !== (have[k] ?? 0));
if (differs >= 0 && (have[differs] ?? 0) < need[differs]!) {
  process.exit(OLD_NODE);
}

/** Each module, by its path. */
const modules = new Map<string, WebAssembly.Module>();

for (let path = receive(RUN); path; path = receive(RUN)) {
  const name = new TextDecoder().decode(path);
  try {
    let module = modules.get(name);
    if (!module) {
      module = new WebAssembly.Module(readFileSync(name));
      modules.set(name, module);
    }
    const reads = WebAssembly.Module.imports(module).some((i) => i.name === "source");
    const source = reads ? (receive(DATA) ?? undefined) : undefined;
    runStage(module, { ...caller, source });
    send(DONE, none, none);
  } catch (error) {
    send(
      FAILED,
      none,
      new TextEncoder().encode(error instanceof Error ? error.message : `${error}`),
    );
  }
  flush();
}
