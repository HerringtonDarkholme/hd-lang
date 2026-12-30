// Reads and writes of a pipe on the calling thread. They block, unless
// something in Node opened the pipe as a stream, as a worker's output does:
// then a full or an empty pipe says `EAGAIN` instead, and the call is made
// again a moment later.
const { writeSync } = process.getBuiltinModule("node:fs");

const cell = new Int32Array(new SharedArrayBuffer(4));

/** Does a read or a write, once the pipe takes it. */
export function whenReady(step: () => number): number {
  for (;;) {
    try {
      return step();
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "EAGAIN") {
        throw error;
      }
      Atomics.wait(cell, 0, 0, 1);
    }
  }
}

/** Writes all of `bytes`, which a pipe may take in several parts. */
export function writeWhole(fd: number, bytes: Uint8Array): void {
  for (let at = 0; at < bytes.length;) {
    const start = at;
    at += whenReady(() => writeSync(fd, bytes, start, bytes.length - start, null));
  }
}
