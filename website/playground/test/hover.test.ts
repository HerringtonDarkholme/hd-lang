// The editor's hover and completion through the compiler wasm's goals
// (lsp-host.ts): what a name refers to and what may be written, as
// `hd lsp` answers them, from the files the request carries.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { before, test } from "node:test";

import { COMPILER_WASM } from "../../../host/web-build.ts";
import { readCompilerStd } from "../../src/std-assets.ts";
import { instantiateCompiler } from "../src/compiler-host.ts";
import type { CompilerExports } from "../src/compiler-wire.ts";
import { answer, resolved } from "../src/lsp-host.ts";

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

const ask = async (
  kind: "hover" | "complete",
  files: Record<string, string>,
  line: number,
  character: number,
) =>
  answer(compiler, {
    kind,
    id: 1,
    project: { files, main: "src/main.hd" },
    file: "src/main.hd",
    line,
    character,
  });

const at = async (files: Record<string, string>, line: number, character: number) => {
  const got = await ask("hover", files, line, character);
  return got.kind === "hover" ? got.markdown : undefined;
};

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

test("a completion answers the names in scope, a declared function among them", async () => {
  // `area` in `println(area(3)...)`, its first two letters written.
  const got = await ask("complete", { "src/main.hd": MAIN }, 5, 14);
  assert.equal(got.kind, "complete");
  const items = got.kind === "complete" ? got.items : [];
  const area = items.find((item) => item.label === "area");
  assert.deepEqual(
    { ...area, key: undefined },
    { label: "area", kind: "item", detail: null, key: undefined },
  );
  assert.equal(area?.key?.length, 7);
});

test("resolving an offered item answers what its hover shows", async () => {
  const got = await ask("complete", { "src/main.hd": MAIN }, 5, 14);
  const area = got.kind === "complete" ? got.items.find((item) => item.label === "area") : null;
  const doc = await resolved(compiler, {
    kind: "resolve",
    id: 2,
    label: "area",
    key: area?.key ?? [],
  });
  assert.deepEqual(doc, {
    kind: "resolve",
    id: 2,
    markdown: "```hd\nfn area(side: i64) -> i64\n```\n\nThe area of a square.",
  });
});

test("`.` inside a delimiter left open at the end completes its receiver's members", async () => {
  const head = [
    "struct P:",
    "    x: i64",
    "",
    "fn area(side: i64) -> i64:",
    "    side * side",
    "",
    "pub fn main() -> void:",
    "    let p = P { x: 1 }",
  ];
  for (const last of [
    "    println(p.",
    "    let l = [p.",
    "    let q = P { x: p.",
    "    println(area(p.",
  ]) {
    const source = [...head, last].join("\n");
    const got = await ask("complete", { "src/main.hd": source }, head.length, last.length);
    assert.deepEqual(
      (got.kind === "complete" ? got.items : []).map(({ label, kind, detail }) => ({
        label,
        kind,
        detail,
      })),
      [
        { label: "clone", kind: "method", detail: null },
        { label: "x", kind: "field", detail: "i64" },
      ],
      last,
    );
  }
});
