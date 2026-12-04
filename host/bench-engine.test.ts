import assert from "node:assert/strict";
import { test } from "node:test";
import { activate } from "./bench-engine.ts";
// (module (global (export "counter") (mut i32) (i32.const 0))
//   (func (export "hd.init") (global.set 0 (i32.add (global.get 0) (i32.const 1))))
//   (func (export "hd.poll") (param i32) (result i32)
//     (i32.sub (global.get 0) (i32.const 1))))
// A second init on a reused instance returns a nonzero status.
function counterModule() {
  const section = (id: number, bytes: number[]): number[] => [id, bytes.length, ...bytes];
  const name = (text: string): number[] => [text.length, ...Buffer.from(text)];
  return new WebAssembly.Module(
    new Uint8Array([
      0,
      97,
      115,
      109,
      1,
      0,
      0,
      0,
      ...section(1, [2, 0x60, 0, 0, 0x60, 1, 0x7f, 1, 0x7f]),
      ...section(3, [2, 0, 1]),
      ...section(6, [1, 0x7f, 1, 0x41, 0, 0x0b]),
      ...section(7, [
        3,
        ...name("hd.init"),
        0,
        0,
        ...name("hd.poll"),
        0,
        1,
        ...name("counter"),
        3,
        0,
      ]),
      ...section(
        10,
        [2, 9, 0, 0x23, 0, 0x41, 1, 0x6a, 0x24, 0, 0x0b, 7, 0, 0x23, 0, 0x41, 1, 0x6b, 0x0b],
      ),
    ]),
  );
}

test("benchmark capability reuses a module with fresh mutable instances", async (context) => {
  const module = counterModule();
  const original = WebAssembly.instantiate;
  const instances: WebAssembly.Instance[] = [];
  context.mock.method(
    WebAssembly,
    "instantiate",
    async (seen: WebAssembly.Module, imports?: WebAssembly.Imports) => {
      assert.equal(seen, module);
      const instance = await original(seen, imports);
      assert.equal((instance.exports.counter as WebAssembly.Global).value, 0);
      instances.push(instance);
      return instance;
    },
  );
  for (let index = 0; index < 5; index++) {
    const result = await activate(module, true);
    assert.equal(result.status, 0);
    assert.equal(result.out, "");
  }
  assert.equal(new Set(instances).size, 5);
});

test("benchmark capability returns failing status to the hd validator", async (context) => {
  const original = WebAssembly.instantiate;
  context.mock.method(
    WebAssembly,
    "instantiate",
    async (seen: WebAssembly.Module, imports?: WebAssembly.Imports) => {
      const instance = await original(seen, imports);
      (instance.exports.counter as WebAssembly.Global).value = 7;
      return instance;
    },
  );
  assert.equal((await activate(counterModule(), true)).status, 7);
});
