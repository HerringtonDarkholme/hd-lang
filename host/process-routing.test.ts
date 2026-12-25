import assert from "node:assert/strict";
import { test } from "node:test";
import { fstatSync, openSync } from "node:fs";
import { join } from "node:path";
import { setTimeout } from "node:timers/promises";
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
