import assert from "node:assert/strict";
import { test } from "node:test";
import { fstatSync, openSync } from "node:fs";
import { once } from "node:events";
import { join } from "node:path";
import { setTimeout } from "node:timers/promises";
import { Worker } from "node:worker_threads";
import { closeUnrelayed, routedStdio } from "./process-routing.ts";
import { fixture } from "./node-test-support.ts";
import type { StdioResource } from "./stdio-sources.ts";

const isOpen = (fd: number): boolean => {
  try {
    fstatSync(fd);
    return true;
  } catch {
    return false;
  }
};

test("a relayed file is closed once, by its relay", async (context) => {
  const root = fixture(context, { input: "prefixpayload" });
  const fd = openSync(join(root, "input"), "r");
  const source: StdioResource = { tag: "Positioned", fd, at: 6 };
  const routing = await routedStdio([source, null, null]);
  closeUnrelayed([source]);
  assert.equal(isOpen(fd), true, "the relay may still read it");
  routing.abort();
  while (isOpen(fd)) {
    await setTimeout(1);
  }
  // The number may be another file's by now.
  const next = openSync(join(root, "input"), "r");
  context.after(() => closeUnrelayed([{ tag: "Positioned", fd: next, at: 0 }]));
  routing.abort();
  closeUnrelayed([source]);
  await setTimeout(5);
  assert.equal(isOpen(next), true);
});

test("a file no relay took is closed once, by its request", (context) => {
  const root = fixture(context, { output: "" });
  const fd = openSync(join(root, "output"), "r+");
  const source: StdioResource = { tag: "Positioned", fd, at: 6 };
  closeUnrelayed([source, source, null, { tag: "Piped" }, undefined]);
  assert.equal(isOpen(fd), false);
});

// Node closes the descriptors that a thread opened when the thread ends,
// unless it is told not to. By then one that the thread gave away may be
// another thread's file, or its event queue.
test("a program's thread closes the files it has at its end, and none it gave away", async (context) => {
  const root = fixture(context, { given: "prefixpayload", held: "", written: "" });
  const url = (file: string): string => JSON.stringify(new URL(file, import.meta.url).href);
  const source = `
    import { fstatSync } from "node:fs";
    import { parentPort, workerData } from "node:worker_threads";
    import { fsProviders } from ${url("./node-fs.ts")};
    import { StdioSources } from ${url("./stdio-sources.ts")};
    const stdioSources = new StdioSources();
    const grant = { covers: () => true, coversPath: () => true, allows: () => true };
    const fs = fsProviders({ grant, flush: () => {}, fsClient: {}, stdioSources });
    const first = () => { for (let fd = 3; ; fd += 1) try { fstatSync(fd); } catch { return fd; } };
    const open = (name) => {
      const fd = first();
      const opened = name === "written"
        ? fs["hd:FsWrite"].create(workerData.root + "/" + name)
        : fs["hd:FsRead"].open(workerData.root + "/" + name);
      if (!opened.ok) throw new Error(JSON.stringify(opened));
      fstatSync(fd);
      return { fd, id: opened.value };
    };
    const given = open("given");
    fs["hd:FsRead"]["File.read"](given.id, 6);
    const { destinations } = stdioSources.claim(
      { input: { tag: "Handle", source: { kind: 0, id: BigInt(given.id) } } }, true);
    parentPort.postMessage({ given: destinations[0], held: [open("held").fd, open("written").fd] });
  `;
  const worker = new Worker(new URL(`data:text/javascript,${encodeURIComponent(source)}`), {
    workerData: { root },
    trackUnmanagedFds: false,
  });
  // Both may come at once, so the end is awaited from the start.
  const ended = once(worker, "exit");
  const [{ given, held }] = await once(worker, "message");
  assert.equal(given.tag, "Positioned");
  await ended;
  assert.deepEqual([given.fd, ...held].map(isOpen), [true, false, false]);
  closeUnrelayed([given]);
  assert.equal(isOpen(given.fd), false);
});
