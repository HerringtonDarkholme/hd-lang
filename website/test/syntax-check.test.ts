import assert from "node:assert/strict";
import childProcess from "node:child_process";
import fs from "node:fs";
import { syncBuiltinESMExports } from "node:module";
import { test } from "node:test";

import { parsesAsHd } from "../src/syntax-check.ts";

test("missing documentation compiler reports its prerequisite without building it", (context) => {
  const spawn = context.mock.method(childProcess, "execFileSync", () => {
    throw new Error("unexpected implicit compiler build");
  });
  context.mock.method(fs, "readFileSync", () => {
    throw new Error("ENOENT: no such file");
  });
  syncBuiltinESMExports();
  context.after(() => {
    context.mock.restoreAll();
    syncBuiltinESMExports();
  });

  assert.throws(() => parsesAsHd("pub fn answer() -> i32: 42"), /pnpm run build:web-compiler/);
  assert.equal(spawn.mock.callCount(), 0);
});
