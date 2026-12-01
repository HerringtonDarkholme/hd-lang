import assert from "node:assert/strict";
import { readFile, readdir } from "node:fs/promises";
import { resolve } from "node:path";
import test from "node:test";
import { knownCodes } from "./spec-prose.ts";
const SPEC_ROOT = resolve(import.meta.dirname, "..");

test("the spec tools import only Node built-ins and spec/", async () => {
  const tools = resolve(SPEC_ROOT, "tools");
  for (const name of (await readdir(tools)).filter((item) => /^spec.*\.ts$/.test(item))) {
    const text = await readFile(resolve(tools, name), "utf8");
    for (const match of text.matchAll(/^import [^"]*"([^"]+)"/gm)) {
      const specifier = match[1]!;
      assert.ok(
        specifier.startsWith("node:") || /^\.\/[\w-]+\.(?:ts|json)$/.test(specifier),
        `${name} imports ${specifier}`,
      );
    }
  }
});

test("the registry preserves lint code identities beside loading errors", () => {
  const codes = knownCodes(
    "| Error | `unknown-manifest-key` |\n| Lint finding (default warning) | `unsigned-comparison-always`, `private-main` |\n",
    "",
  );
  assert.deepEqual([...codes].sort(), [
    "private-main",
    "unknown-manifest-key",
    "unsigned-comparison-always",
  ]);
});
