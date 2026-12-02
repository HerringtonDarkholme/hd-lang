import assert from "node:assert/strict";
import test from "node:test";
import { countEntry } from "./count-operations.ts";

test("V8 count exports wrap unsigned lanes and sum them exactly", () => {
  const max = (1n << 64n) - 1n;
  assert.equal(countEntry("unsigned", [-1n, 0n, 0n]).retained, String(max));
  assert.equal(countEntry("all", [max, max, max]).total, "55340232221128654845");
  assert.equal(countEntry("wrapped", [1n << 64n, 1n, 0n], -1n, 1n << 64n).total, "1");
  assert.equal(countEntry("wrapped", [0n, 0n, 0n], -1n).noOps, String(max));
  assert.throws(() => countEntry("missing", [0n, 0n]), /counters/);
});
