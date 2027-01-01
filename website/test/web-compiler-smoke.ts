// Smoke test of the playground's compiler (website/playground/DESIGN.md §7).
// Loads the files that `build-web-compiler` wrote to website/playground/assets/,
// compiles a conformance fixture with the page's own host and wire modules
// (compiler-host.ts, compiler-wire.ts), runs the
// program with host/run.ts as `hd run` on Node does, and checks its
// stdout. Then a two-input REPL session through the REPL goals, each
// session program run in the JS host's session (host/core.ts) before
// its outcome goes back to the compiler. Then the size gate.

import { loadCompiler } from "../playground/src/compiler-host.ts";

import assert from "node:assert/strict";
import { decompress } from "fzstd";
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import {
  GOAL,
  OUTCOME,
  STATUS,
  encodeReplInput,
  encodeReplOutcome,
  encodeReplStart,
  encodeRequest,
  type Compiler,
} from "../playground/src/compiler-wire.ts";
import { formatBytes, served } from "../../host/web-build.ts";
import { readCompiler } from "../src/std-assets.ts";
import { createNodeSession } from "../../host/node-session.ts";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const FIXTURE = join(
  root,
  "spec",
  "conformance",
  "lang",
  "modules",
  "prelude",
  "println-console-stdout.hd",
);

// The compiler's download cap is the owner's ceiling: 2.5 MB on 2026-11-09 (at 2,001,095, over the
// earlier 2 MB), raised to 2.6 MB on 2026-11-17 (at 2,504,071 with #1771's
// ranked fix-its; owner: "Raise ceiling to 2.6 MB"), and to 3 MB on
// 2026-11-22 (at 2,604,299 with #2288's parallelism work; owner: "bump
// websize to 3MB, we are doing new features for parallelism"), and to 4 MB
// on 2026-12-21 (at 3,000,509 with #3321's lifecycle marks in hover; owner:
// "bump web compiler size to 4MB"). It fails the build.
// Bringing the size back down is #1558.
const SERVED_LIMIT = 4_000_000;

/** Compiles `request` and times the call. */
function compile(compiler: Compiler, request: Uint8Array) {
  const start = performance.now();
  const compiled = compiler.compile(request);
  return { ...compiled, ms: performance.now() - start };
}

// The page is served one packed file, which gzip does not shrink further.
const { module, std } = readCompiler();
const packed = served(module);
assert.deepEqual(decompress(packed), module);
console.log(`compiler: raw ${formatBytes(module.length)}, served ${formatBytes(packed.length)}`);

const compiler = await loadCompiler(module, std);
const text = readFileSync(FIXTURE, "utf8");
const request = encodeRequest({ "src/main.hd": text }, "src/main.hd", GOAL.run);

const cold = compile(compiler, request);
assert.deepEqual(cold.json, { diagnostics: [] });
assert.equal(cold.status, STATUS.ok);
assert.deepEqual([...cold.wasm.subarray(0, 4)], [0, 0x61, 0x73, 0x6d]);
const warm = compile(compiler, request);
assert.equal(warm.status, STATUS.ok);
console.log(
  `compile: cold ${cold.ms.toFixed(0)} ms, warm ${warm.ms.toFixed(0)} ms; program ${cold.wasm.length} B`,
);

const dir = join(root, "target", "web-compiler");
mkdirSync(dir, { recursive: true });
const program = join(dir, "main.wasm");
writeFileSync(program, cold.wasm);
const stdout = execFileSync(process.execPath, [join(root, "host", "run.ts"), program], {
  encoding: "utf8",
});
const expected = [...text.matchAll(/^# expect-stdout: (.*)$/gm)]
  .map((item) => `${item[1]}\n`)
  .join("");
assert.equal(stdout, expected);
console.log(`run: ${JSON.stringify(stdout)}`);

const printed = compiler.wat(cold.wasm);
assert.ok(printed.startsWith("(module"), printed.slice(0, 40));
assert.throws(() => compiler.wat(Uint8Array.of(1)), /not a Wasm module/);
assert.equal(compiler.wat(cold.wasm), printed, "a refusal does not end the compiler");

// The stages normalize identifiers and the paths of modules themselves.
const checkFiles = (files: Record<string, string>) =>
  compile(compiler, encodeRequest(files, "src/lib.hd", GOAL.check));
assert.equal(checkFiles({ "src/lib.hd": "pub fn café() -> i32: +1\n" }).status, STATUS.ok);
for (const name of ["cafe\u0301", "`cafe\u0301`"]) {
  const result = checkFiles({ "src/lib.hd": `pub fn ${name}() -> i32: +1\n` });
  assert.equal(result.status, STATUS.errors);
  assert.ok((result.json.diagnostics ?? []).some(({ code }) => code === "invalid-token"));
}
// In-memory sources keep the host filesystem from merging distinct names.
for (const names of [
  ["Cart", "cart"],
  ["ŉ", "ʼn"],
  ["café", "cafe\u0301"],
]) {
  const result = checkFiles({
    "src/lib.hd": "",
    [`src/${names[0]}.hd`]: "pub fn first() -> i32: +1\n",
    [`src/${names[1]}.hd`]: "pub fn second() -> i32: +2\n",
  });
  assert.equal(result.status, STATUS.errors);
  assert.ok((result.json.diagnostics ?? []).some(({ code }) => code === "duplicate-module-name"));
  if (names[1] === "cafe\u0301") {
    assert.ok((result.json.diagnostics ?? []).some(({ code }) => code === "invalid-module-path"));
  }
}
console.log("NFC: identifiers and case-fold collisions passed");

const broken = compile(
  compiler,
  encodeRequest({ "src/main.hd": "x: i32 = true\n" }, "src/main.hd", GOAL.check),
);
assert.equal(broken.status, STATUS.errors);
assert.equal(broken.json.diagnostics?.[0]?.path, "src/main.hd");
assert.equal(broken.wasm.length, 0);
const malformed = compile(compiler, Uint8Array.of(1));
assert.equal(malformed.status, STATUS.malformed);
assert.deepEqual(malformed.json, { error: "request ends early" });

// grammar.limit.chain: the browser build takes 500 links on its engine's
// stack and reports the 501st as nesting-too-deep, never a thrown
// RangeError or a trap. The shapes' frames differ; `f()()...` under
// nested blocks is the deepest measured. A pipe step is one link after
// the first operand's.
const chainLimit = 500;
const chain = (link: string, links: number, blocks = 0) => {
  const indent = (level: number) => "    ".repeat(level + 1);
  let text = "fn f(x: i32) -> i32:\n";
  for (let level = 0; level < blocks; level++) {
    text += `${indent(level)}if x > 0:\n`;
  }
  return `${text}${indent(blocks)}x${link.repeat(links)}\n`;
};
const chainCodes = (text: string) => {
  const result = compile(compiler, encodeRequest({ "src/main.hd": text }, "src/main.hd", GOAL.run));
  return (result.json.diagnostics ?? []).map(({ code }) => code);
};
for (const [link, blocks, links] of [
  [" + x", 0, chainLimit],
  [" |> f(_)", 0, chainLimit - 1],
  [".a", 0, chainLimit],
  ["()", 0, chainLimit],
  ["()", 79, chainLimit],
  ["[0]", 0, chainLimit],
  ["?", 0, chainLimit],
  [".m()", 0, chainLimit],
] as const) {
  const at = chainCodes(chain(link, links, blocks));
  assert.ok(!at.includes("nesting-too-deep"), `${link} x ${links}: ${at}`);
  const past = chainCodes(chain(link, links + 1, blocks));
  assert.ok(past.includes("nesting-too-deep"), `${link} x ${links + 1}: ${past}`);
}
// A type's `?` suffix is a chain too (#1827).
const suffix = (marks: number) => `fn f(x: i32${"?".repeat(marks)}) -> i32: 0\n`;
assert.ok(!chainCodes(suffix(chainLimit)).includes("nesting-too-deep"));
assert.ok(chainCodes(suffix(chainLimit + 1)).includes("nesting-too-deep"));
console.log(`chains: ${chainLimit} links compile, ${chainLimit + 1} are nesting-too-deep`);

// types.limit.type-size: a type 1,000 levels deep (`TYPE_DEPTH`) checks on
// the browser build's stacks, inferred (`x1 := [x0]`, ...) or written
// through a chain of aliases, and 1,001 is type-too-large. A 20,000-alias
// chain is type-too-large too, never a thrown RangeError or a trap.
const typeDepth = 1000;
const nestedValues = (levels: number) => {
  let text = "fn run() -> usize:\n    x0 := 1\n";
  for (let i = 1; i <= levels; i++) {
    text += `    x${i} := [x${i - 1}]\n`;
  }
  return `${text}    x${levels}.len()\n`;
};
const aliasChain = (levels: number) => {
  let text = "type A0 = i32\n";
  for (let i = 1; i <= levels; i++) {
    text += `type A${i} = List[A${i - 1}]\n`;
  }
  return `${text}fn f(x: A${levels}) -> A${levels}: x\n`;
};
const checkCodes = (text: string) => {
  const result = compile(compiler, encodeRequest({ "src/lib.hd": text }, "src/lib.hd", GOAL.check));
  return [...new Set((result.json.diagnostics ?? []).map(({ code }) => code))];
};
for (const shape of [nestedValues, aliasChain]) {
  assert.deepEqual(checkCodes(shape(typeDepth)), [], `${shape.name} at ${typeDepth}`);
  assert.deepEqual(checkCodes(shape(typeDepth + 1)), ["type-too-large"]);
}
assert.deepEqual(checkCodes(aliasChain(20_000)), ["type-too-large"]);
console.log(`types: ${typeDepth} levels check, ${typeDepth + 1} are type-too-large`);

// A REPL session: two inputs, each built as the session program and run
// in the JS host's session after replaying the inputs before it, then
// reported as joined.
let replOut = "";
const session = createNodeSession({
  out: (text: string) => {
    replOut += text;
  },
  err: (text: string) => {
    replOut += text;
  },
});
const wasmMagic = [0, 0x61, 0x73, 0x6d];
const start = compile(compiler, encodeReplStart({ "src/lib.hd": "fn base() -> i32: +40\n" }));
assert.equal(start.status, STATUS.ok, JSON.stringify(start.json));
assert.deepEqual(start.json, { diagnostics: [], input: 0 });
assert.equal(start.wasm.length, 0);
const sources: [number, string][] = [];
let built = 0;
let firstMs = 0;
const replInputs: [number, string][] = [
  [1, "n := base() + 2\n"],
  [2, "n * 2\n"],
];
for (const [number, text] of replInputs) {
  const input = compile(compiler, encodeReplInput(text));
  assert.equal(input.status, STATUS.ok, JSON.stringify(input.json));
  assert.equal(input.json.input, number);
  assert.deepEqual([...input.wasm.subarray(0, 4)], wasmMagic);
  built = input.wasm.length;
  firstMs ||= input.ms;
  sources.push([number, text]);
  const ran = await session.run(input.wasm, sources, number);
  assert.equal(ran.live?.joined, true, replOut);
  const outcome = compile(compiler, encodeReplOutcome(number, OUTCOME.joined));
  assert.deepEqual(outcome.json, { diagnostics: [], input: number, outcome: "joined" });
}
assert.equal(replOut, "84 : i32\n");
session.close();
const redeclared = compile(compiler, encodeReplInput("n := 1\n"));
assert.equal(redeclared.status, STATUS.errors);
assert.equal(redeclared.json.diagnostics?.[0]?.path, "repl#3");
assert.equal(redeclared.wasm.length, 0);
const early = compile(compiler, encodeReplOutcome(9, OUTCOME.joined));
assert.equal(early.status, STATUS.malformed);
console.log(`repl: session program ${built} B, first input cold ${firstMs.toFixed(0)} ms`);

assert.ok(
  packed.length <= SERVED_LIMIT,
  `served ${formatBytes(packed.length)} is over ${formatBytes(SERVED_LIMIT)} (#1558)`,
);
console.log("web compiler smoke test passed");
