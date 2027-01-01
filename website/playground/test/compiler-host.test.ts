import assert from "node:assert/strict";
import { test } from "node:test";

import { ensureCompiler } from "../../../host/web-build.ts";
import { readCompiler } from "../../src/std-assets.ts";
import { startCompiler } from "../src/compiler-host.ts";
import {
  GOAL,
  STATUS,
  encodeReplInput,
  encodeReplStart,
  encodeRequest,
} from "../src/compiler-wire.ts";

ensureCompiler();
const { module: bytes, std } = readCompiler();
const module = new WebAssembly.Module(bytes);
const check = (text: string) => encodeRequest({ "src/main.hd": text }, "src/main.hd", GOAL.check);

test("a std that does not read is refused before any request", () => {
  for (const wrong of [new Uint8Array(0), std.subarray(0, std.length - 1)]) {
    assert.throws(() => startCompiler(module, wrong), /cannot initialize compiler std/);
  }
});

test("a std may be a view of a larger buffer", () => {
  const all = new Uint8Array(std.length + 5).fill(7);
  all.set(std, 2);
  const compiler = startCompiler(module, all.subarray(2, std.length + 2));
  assert.equal(compiler.compile(check("x := 1\n")).status, STATUS.ok);
});

test("a request that ends the instance is refused, and the next one starts another", (context) => {
  const head = [0, 0x61, 0x73, 0x6d, 1, 0, 0, 0];
  const cut = Uint8Array.from([...head, 1, 4, 1, 0x60, 0, 0, 3, 2, 1, 0, 10, 9, 1, 7, 0, 0x41]);
  const compiler = startCompiler(module, std);
  assert.equal(compiler.compile(encodeReplStart({})).status, STATUS.ok);
  const warm = compiler.compile(check("x := 1\n"));
  assert.deepEqual(warm.checked, ["playground.main"]);
  assert.deepEqual(compiler.compile(check("x := 1\n")).checked, [], "its entry is there");
  // A module whose code is cut short is refused, and the session stays.
  assert.throws(() => compiler.wat(cut), /^Error: the module ends early$/);
  assert.equal(compiler.compile(encodeReplInput("1\n")).status, STATUS.ok);
  // The stack runs out while the program gives its answer.
  const spent = new RangeError("Maximum call stack size exceeded");
  const decode = context.mock.method(TextDecoder.prototype, "decode", () => {
    throw spent;
  });
  const ended = compiler.compile(check("x := 2\n"));
  decode.mock.restore();
  assert.deepEqual([ended.status, ended.json], [STATUS.malformed, { error: String(spent) }]);
  // The REPL's session went with the instance, and so did the entries.
  const input = compiler.compile(encodeReplInput("1\n"));
  assert.deepEqual(
    [input.status, input.json],
    [STATUS.malformed, { error: "no REPL session: start one first" }],
  );
  const again = compiler.compile(check("x := 1\n"));
  assert.deepEqual([again.status, again.checked], [STATUS.ok, warm.checked]);
});
