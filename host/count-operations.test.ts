import assert from "node:assert/strict";
import test from "node:test";
import { counterHost, countEntry } from "./count-operations.ts";
import { join } from "node:path";
import { fixture, netHost } from "./node-test-support.ts";
import { Err, Ok } from "./wire.ts";

test("V8 count exports wrap unsigned lanes and sum them exactly", () => {
  const max = (1n << 64n) - 1n;
  assert.equal(countEntry("unsigned", [-1n, 0n, 0n]).retained, String(max));
  assert.equal(countEntry("all", [max, max, max]).total, "55340232221128654845");
  assert.equal(countEntry("wrapped", [1n << 64n, 1n, 0n], -1n, 1n << 64n).total, "1");
  assert.equal(countEntry("wrapped", [0n, 0n, 0n], -1n).noOps, String(max));
  assert.throws(() => countEntry("missing", [0n, 0n]), /counters/);
});

test(
  "count adapter uses runtime argv and only its declared input file",
  { timeout: 5000 },
  (context) => {
    const root = fixture(context, { "bench.b": "+.", "other.b": "-." });
    const allowed = join(root, "bench.b"),
      other = join(root, "other.b");
    const module = new WebAssembly.Module(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]));
    const api = netHost(context, "hd:FsRead", {}, () =>
      counterHost(module, "catalogue-path", {
        program: "brainfuck",
        args: [allowed],
        read: [allowed],
      }),
    );
    assert.deepEqual(api.host.args, [allowed]);
    assert.equal(api.host.program, "brainfuck");
    assert.deepEqual(api.call("read_text", allowed), { result: Ok("+.") });
    assert.deepEqual(api.call("read_text", other), {
      result: Err({ tag: "NotGranted", path: other }),
    });
    assert.equal(api.host.grant.coversPath("FsRead", root), false);

    const legacy = netHost(context, "hd:FsRead", {}, () => counterHost(module, "custom"));
    assert.deepEqual(legacy.host.args, []);
    assert.equal(legacy.host.program, "custom");
    assert.deepEqual(legacy.call("read_text", allowed), { result: Ok("+.") });
    assert.deepEqual(legacy.call("read_text", other), { result: Ok("-.") });

    const empty = netHost(context, "hd:FsRead", {}, () => counterHost(module, "custom", {}));
    assert.deepEqual(empty.call("read_text", allowed), {
      result: Err({ tag: "NotGranted", path: allowed }),
    });
  },
);
