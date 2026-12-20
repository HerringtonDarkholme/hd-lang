// The editor's hover through the compiler wasm's hover goal (lsp-host.ts):
// what a name refers to, as `hd lsp` answers it, from the files the
// request carries.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { before, test } from "node:test";

import { COMPILER_WASM } from "../../../host/web-build.ts";
import { readCompilerStd } from "../../src/std-assets.ts";
import { instantiateCompiler } from "../src/compiler-host.ts";
import type { CompilerExports } from "../src/compiler-wire.ts";
import { hover } from "../src/lsp-host.ts";

let compiler: Promise<CompilerExports>;

before(async () => {
  // The compiler wasm is a build output; build it when a fresh checkout
  // has none (as runner.test.ts does).
  if (!existsSync(COMPILER_WASM)) {
    const script = join(import.meta.dirname, "../../../scripts/hd-tools.sh");
    execFileSync("bash", [script, "build-web-compiler"], {
      stdio: "inherit",
      timeout: 40 * 60_000,
    });
  }
  const { instance } = await instantiateCompiler(readFileSync(COMPILER_WASM), readCompilerStd());
  compiler = Promise.resolve(instance.exports as unknown as CompilerExports);
});

const MAIN = [
  "## The area of a square.",
  "fn area(side: i64) -> i64:",
  "    side * side",
  "",
  "pub fn main() -> void:",
  "    println(area(3).to_string())",
  "",
].join("\n");

const at = (files: Record<string, string>, line: number, character: number) =>
  hover(compiler, {
    kind: "hover",
    id: 1,
    project: { files, main: "src/main.hd" },
    file: "src/main.hd",
    line,
    character,
  });

test("a hover answers a function's signature and doc, and null at no name", async () => {
  assert.equal(
    await at({ "src/main.hd": MAIN }, 5, 12),
    "```hd\nfn area(side: i64) -> i64\n```\n\nThe area of a square.",
  );
  assert.equal(await at({ "src/main.hd": MAIN }, 3, 0), null);
});

test("a hover reads the request's text, so an edit is never out of date", async () => {
  const edited = { "src/main.hd": MAIN.replaceAll("area", "surface") };
  assert.match((await at(edited, 5, 12)) ?? "", /fn surface\(side: i64\) -> i64/);
});
