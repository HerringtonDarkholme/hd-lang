import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { STD_METADATA, readCompiler, stdAssets } from "../src/std-assets.ts";

test("the metadata names one build's files by their content", () => {
  const root = mkdtempSync(join(tmpdir(), "hd-std-reader-"));
  const write = (metadata: unknown) =>
    writeFileSync(join(root, STD_METADATA), JSON.stringify(metadata));
  try {
    assert.throws(() => stdAssets(root), /is not built.*build:web-compiler/);
    const valid = {
      compiler: `hd-compiler-${"a".repeat(64)}.wasm`,
      file: `hd-std-${"b".repeat(64)}.bundle`,
      engine: `hd-engine-${"c".repeat(64)}.wasm`,
    };
    write(valid);
    assert.deepEqual(stdAssets(root), valid);
    writeFileSync(join(root, valid.compiler), "module");
    writeFileSync(join(root, valid.file), "std");
    const { module, std } = readCompiler(root);
    assert.deepEqual(
      [module, std].map((bytes) => Buffer.from(bytes).toString()),
      ["module", "std"],
    );
    for (const key of ["compiler", "file", "engine"] as const) {
      const others = Object.values(valid).filter((name) => name !== valid[key]);
      for (const invalid of [`../${valid[key]}`, key, "", null, undefined, ...others]) {
        write({ ...valid, [key]: invalid });
        assert.throws(() => stdAssets(root), new RegExp(`invalid ${key} in`));
      }
    }
    write(null);
    assert.throws(() => stdAssets(root), /invalid compiler/);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
