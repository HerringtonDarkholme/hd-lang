import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { STD_METADATA, stdAssets } from "../src/std-assets.ts";
import { initializeStd } from "../playground/src/compiler-host.ts";

test("browser std metadata validates content-addressed filenames", () => {
  const root = mkdtempSync(join(tmpdir(), "hd-std-reader-"));
  try {
    const valid = `hd-std-${"a".repeat(64)}.bundle`;
    writeFileSync(join(root, STD_METADATA), JSON.stringify({ file: valid }));
    assert.equal(stdAssets(root).file, valid);
    const engine = `hd-engine-${"b".repeat(64)}.wasm`;
    writeFileSync(join(root, STD_METADATA), JSON.stringify({ file: valid, engine }));
    assert.deepEqual(stdAssets(root), { file: valid, engine });
    for (const invalid of [`../${engine}`, "hd-engine.wasm", valid, null]) {
      writeFileSync(join(root, STD_METADATA), JSON.stringify({ file: valid, engine: invalid }));
      assert.throws(() => stdAssets(root), /metadata/);
    }
    for (const file of ["../std.bundle", "hd-std.bundle", "", null]) {
      writeFileSync(join(root, STD_METADATA), JSON.stringify({ file }));
      assert.throws(() => stdAssets(root), /metadata/);
    }
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("std initialization refreshes grown memory and copies only the supplied view", () => {
  const memory = new WebAssembly.Memory({ initial: 1 });
  const original = memory.buffer;
  const source = new Uint8Array(70_004).fill(7);
  const view = source.subarray(2, source.length - 2);
  const instance = {
    exports: {
      memory,
      hd_input(length: number): number {
        assert.equal(length, view.length);
        memory.grow(1);
        return 32;
      },
      hd_std(): number {
        assert.deepEqual(new Uint8Array(memory.buffer, 32, view.length), view);
        return 0;
      },
    },
  } as unknown as WebAssembly.Instance;
  initializeStd(instance, view);
  assert.notEqual(memory.buffer, original);
});

test("std initialization reports the compiler's rejection before compiling", () => {
  const memory = new WebAssembly.Memory({ initial: 1 });
  const error = new TextEncoder().encode('{"error":"mismatched std"}');
  const instance = {
    exports: {
      memory,
      hd_input(): number {
        return 0;
      },
      hd_std(): number {
        new Uint8Array(memory.buffer, 128, error.length).set(error);
        return 2;
      },
      hd_output(): number {
        return 128;
      },
      hd_output_len(): number {
        return error.length;
      },
    },
  } as unknown as WebAssembly.Instance;
  assert.throws(() => initializeStd(instance, new ArrayBuffer(0)), /mismatched std/);
});
