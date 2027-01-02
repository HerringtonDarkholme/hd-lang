import assert from "node:assert/strict";
import test from "node:test";
import { countPairRows, cycleReport } from "./checked-report.ts";

function moduleWith(data: number[], section = "hd.cycles"): WebAssembly.Module {
  const name = [...new TextEncoder().encode(section)];
  const custom = [name.length, ...name, ...data];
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
      0,
      ...(custom.length < 128
        ? [custom.length]
        : [(custom.length & 127) | 128, custom.length >>> 7]),
      ...custom,
    ]),
  );
}
function instance() {
  return {
    exports: {
      "hd.heap": new WebAssembly.Memory({ initial: 1 }),
      "hd.cycles.pointer": (): number | bigint => 8,
      "hd.cycles.length": (): number | bigint => 3,
    },
  };
}
test("each descriptor that freed something has its full-width count", () => {
  const value = instance();
  assert.equal(cycleReport(value), "cycles freed: \n");
  const view = new DataView(value.exports["hd.heap"].buffer);
  view.setBigUint64(16, 1n << 60n, true);
  view.setBigUint64(24, 3n, true);
  assert.equal(cycleReport(value), "cycles freed: 1:1152921504606846976 2:3\n");
});
test("a Wasm64 program answers its counters' place as BigInts", () => {
  const value = instance();
  value.exports["hd.cycles.pointer"] = () => 8n;
  value.exports["hd.cycles.length"] = () => 3n;
  new DataView(value.exports["hd.heap"].buffer).setBigUint64(16, 5n, true);
  assert.equal(cycleReport(value), "cycles freed: 1:5\n");
  value.exports["hd.cycles.pointer"] = () => 1n << 33n;
  assert.equal(cycleReport(value), null);
});
test("a module without counters, or with an invalid range, has no report", () => {
  assert.equal(cycleReport({ exports: {} }), null);
  const value = instance();
  value.exports["hd.cycles.pointer"] = () => 65535;
  assert.equal(cycleReport(value), null);
});

function countSite(id: number, fn: string, file: string, line: number): number[] {
  const u32 = (value: number) => [
    value & 255,
    (value >>> 8) & 255,
    (value >>> 16) & 255,
    value >>> 24,
  ];
  const text = (value: string) => {
    const bytes = [...new TextEncoder().encode(value)];
    return [...u32(bytes.length), ...bytes];
  };
  return [...u32(id), ...text(fn), ...text(file), ...u32(line), ...text("source call")];
}
function countInstance() {
  return {
    exports: {
      "hd.heap": new WebAssembly.Memory({ initial: 1 }),
      "hd.count.pairs.pointer": () => 8,
      "hd.count.pairs.length": () => 4,
    },
  };
}
test("count pairs rank source lines and combine full-width site totals", () => {
  const value = countInstance();
  const view = new DataView(value.exports["hd.heap"].buffer);
  view.setBigUint64(16, 1n << 60n, true);
  view.setBigUint64(24, 3n, true);
  view.setBigUint64(32, 4n, true);
  const metadata = [
    1,
    ...countSite(1, "f", "f.hd", 9),
    ...countSite(2, "f", "f.hd", 9),
    ...countSite(3, "g", "g.hd", 2),
  ];
  assert.deepEqual(countPairRows(moduleWith(metadata, "hd.count.sites"), value), [
    { function: "f", file: "f.hd", line: 9, reason: "source call", count: "1152921504606846979" },
    { function: "g", file: "g.hd", line: 2, reason: "source call", count: "4" },
  ]);
});
test("count reports reject malformed sites and out-of-bounds counters", () => {
  const value = countInstance();
  for (const metadata of [
    [2],
    [1, 1],
    [1, ...countSite(0, "f", "f.hd", 1)],
    [1, ...countSite(1, "f", "f.hd", 1), ...countSite(1, "f", "f.hd", 2)],
  ]) {
    assert.equal(countPairRows(moduleWith(metadata, "hd.count.sites"), value), null);
  }
  value.exports["hd.count.pairs.pointer"] = () => 65535;
  assert.equal(countPairRows(moduleWith([1], "hd.count.sites"), value), null);
});

test("a missed emitting site is visible instead of silently discarded", () => {
  const value = countInstance();
  new DataView(value.exports["hd.heap"].buffer).setBigUint64(8, 7n, true);
  assert.deepEqual(countPairRows(moduleWith([1], "hd.count.sites"), value), [
    {
      function: "<unattributed>",
      file: "<runtime>",
      line: 0,
      reason: "instrumentation gap",
      count: "7",
    },
  ]);
});
