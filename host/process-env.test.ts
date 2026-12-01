import assert from "node:assert/strict";
import test from "node:test";
import { childEnvironment } from "./process-env.ts";

test("child environment edits remove inherited and earlier values without changing the parent", () => {
  const base = { KEEP: "parent", DROP: "inherited" };
  const result = childEnvironment(
    base,
    [
      ["DROP", null],
      ["SET", "one"],
      ["SET", null],
      ["SET", "two"],
    ],
    false,
    false,
  );
  assert.deepEqual({ ...result }, { KEEP: "parent", SET: "two" });
  assert.deepEqual(base, { KEEP: "parent", DROP: "inherited" });
  assert.deepEqual(
    { ...childEnvironment(base, [["ONLY", "child"]], true, false) },
    { ONLY: "child" },
  );
});

test("Windows edits use one case-insensitive key; POSIX keys stay distinct", () => {
  const base = { Path: "original", KEEP: "parent" };
  const edits: [string, string | null][] = [
    ["PATH", "one"],
    ["path", null],
    ["PaTh", "two"],
  ];
  assert.deepEqual(
    { ...childEnvironment(base, edits, false, true) },
    { Path: "two", KEEP: "parent" },
  );
  assert.deepEqual(
    { ...childEnvironment(base, [["PATH", null]], false, true) },
    { KEEP: "parent" },
  );
  assert.deepEqual({ ...childEnvironment(base, [["PATH", null]], false, false) }, base);
  assert.deepEqual(
    {
      ...childEnvironment(
        {},
        [
          ["é", "a"],
          ["É", null],
        ],
        false,
        true,
      ),
    },
    {},
  );
});

test("valid variable names are data keys and repeated edits have bounded retained state", () => {
  const edits: [string, string | null][] = [["__proto__", "value"]];
  for (let index = 0; index < 1000; index++) {
    edits.push([`K${index}`, "first"], [`K${index}`, null], [`K${index}`, "last"]);
  }
  const result = childEnvironment({}, edits, false, false);
  assert.equal(Object.getPrototypeOf(result), null);
  assert.equal(result["__proto__"], "value");
  assert.equal(Object.keys(result).length, 1001);
  assert.equal(result.K999, "last");
});
