import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import {
  STD_METADATA,
  stdBuildOutput,
  stdArtifactPaths,
  stdBundleFile,
  writeStdAsset,
  prepareNativeStd,
} from "./std-assets.ts";
import { initializeStd } from "../website/playground/src/compiler-host.ts";

test("std assets use the whole artifact's content address and preserve its bytes", () => {
  const root = mkdtempSync(join(tmpdir(), "hd-std-assets-"));
  try {
    const assets = join(root, "assets");
    mkdirSync(assets);
    const input = join(root, "std.bundle");
    writeFileSync(input, Buffer.from([0, 1, 2, 255]));
    const first = writeStdAsset(input, assets);
    assert.deepEqual(readFileSync(first), readFileSync(input));
    assert.equal(join(assets, stdBundleFile(assets)), first);
    assert.equal(writeStdAsset(input, assets), first);
    // A framing change with the same source must also invalidate the asset.
    writeFileSync(input, Buffer.from([1, 1, 2, 255]));
    assert.notEqual(writeStdAsset(input, assets), first);
    for (const file of ["../std.bundle", "hd-std.bundle", "", null]) {
      writeFileSync(join(assets, STD_METADATA), JSON.stringify({ file }));
      assert.throws(() => stdBundleFile(assets), /metadata/);
    }
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("Cargo std output selection covers package ID spellings and rejects ambiguity", () => {
  for (const package_id of [
    "path+file:///repo/crates/hd_driver#0.0.6",
    "path+file:///fixture#hd_driver@0.0.6",
    "registry+https://example.test/index#hd_driver@0.0.6",
  ]) {
    const event = JSON.stringify({
      reason: "build-script-executed",
      package_id,
      out_dir: "/output",
    });
    assert.equal(
      stdBuildOutput(`${JSON.stringify({ reason: "compiler-artifact" })}\n${event}\n`),
      "/output",
    );
    assert.throws(() => stdBuildOutput(`${event}\n${event}`), /exactly one/);
  }
  assert.throws(() => stdBuildOutput(""), /did not report/);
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

test("native distribution carries the exact source, license and matching manifest", () => {
  const root = mkdtempSync(join(tmpdir(), "hd-native-std-"));
  try {
    const source = join(root, "source");
    const build = join(root, "build");
    const dest = join(root, "install/lib/std");
    mkdirSync(source);
    mkdirSync(build);
    writeFileSync(join(source, "text.hd"), "## visible documentation\n# visible source comment\n");
    writeFileSync(join(source, "LICENSE-UNICODE.txt"), "license");
    writeFileSync(join(build, "hd-std.manifest"), "matching build facts");
    const cargo = JSON.stringify({
      reason: "build-script-executed",
      package_id: "path+file:///repo/crates/hd_driver#0.0.6",
      out_dir: build,
    });
    assert.deepEqual(stdArtifactPaths(cargo, root), [
      "build/hd-std.manifest",
      "build/hd-std.bundle",
    ]);
    assert.throws(() => stdArtifactPaths(cargo, join(root, "elsewhere")), /inside the checkout/);
    prepareNativeStd(cargo, dest, source);
    for (const file of ["text.hd", "LICENSE-UNICODE.txt"]) {
      assert.deepEqual(readFileSync(join(dest, file)), readFileSync(join(source, file)));
    }
    assert.deepEqual(
      readFileSync(join(dest, "hd-std.manifest")),
      readFileSync(join(build, "hd-std.manifest")),
    );
    assert.throws(() => prepareNativeStd(cargo, source, source), /separate/);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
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
