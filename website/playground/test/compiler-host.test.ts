import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";
import { compilerImports, startJobs } from "../src/compiler-host.ts";
import type { CompilerExports } from "../src/compiler-wire.ts";

/** The exports of a compiler that is only its memory. */
const only = (memory: WebAssembly.Memory) => () => ({ memory }) as CompilerExports;

test("NFC uses a sized owned output, including expansion and memory growth", () => {
  const memory = new WebAssembly.Memory({ initial: 1, maximum: 2 });
  const imports = compilerImports(only(memory));
  const normalize = imports.hd_web!.nfc_utf8 as (
    input: number,
    length: number,
    output: number,
    capacity: number,
  ) => number;
  const encoder = new TextEncoder();
  const decoder = new TextDecoder();
  for (const text of ["é", "e\u0301", "\u0344", "\u1100\u1161", "λ", "a\0b"]) {
    const input = encoder.encode(text);
    new Uint8Array(memory.buffer, 16, input.length).set(input);
    const size = normalize(16, input.length, 0, 0);
    const expected = encoder.encode(text.normalize("NFC"));
    assert.equal(size, expected.length);
    const sentinel = new Uint8Array(memory.buffer, 1024, size);
    sentinel.fill(0xaa);
    if (size > 1) {
      assert.equal(normalize(16, input.length, 1024, size - 1), size);
      assert.ok(
        sentinel.every((byte) => byte === 0xaa),
        "an insufficient buffer is not written",
      );
    }
    if (text === "e\u0301") {
      memory.grow(1);
    }
    assert.equal(normalize(16, input.length, 1024, size), size);
    assert.equal(decoder.decode(new Uint8Array(memory.buffer, 1024, size)), text.normalize("NFC"));
  }
});

const built = (name: string) => join(import.meta.dirname, `../../../target/stages/${name}.wasm`);
const stage = built("syntax");

test("a lent text's syntax is taken whole, and a stage that fails says why", (context) => {
  if (!existsSync(stage)) {
    context.skip("run scripts/build-stages.sh");
    return;
  }
  const memory = new WebAssembly.Memory({ initial: 64 });
  const { run_stage: syntax, take_answer: take } = compilerImports(only(memory)).hd_web as {
    run_stage(module: number, moduleLength: number, source: number, length: number): number;
    take_answer(output: number): void;
  };
  const module = readFileSync(stage);
  new Uint8Array(memory.buffer).set(module, 0);
  const source = new TextEncoder().encode("x := 1\n");
  new Uint8Array(memory.buffer).set(source, module.length);
  const out = 1 << 20;
  const length = syntax(0, module.length, module.length, source.length);
  take(out);
  const view = new DataView(memory.buffer, out, length);
  assert.equal(view.getUint8(0), 0);
  const tags = new Set<number>();
  let at = 1;
  while (at < length) {
    const [tag, width, bytes] = [0, 4, 8].map((k) => view.getUint32(at + k, true)) as [
      number,
      number,
      number,
    ];
    assert.ok([1, 2, 4].includes(width) && bytes % width === 0);
    tags.add(tag);
    at += 12 + bytes;
  }
  assert.equal(at, length);
  assert.ok(tags.size > 5);

  // Not a stage: an empty module has no `hd.init` to call.
  const empty = compilerImports(only(memory)).hd_web as {
    run_stage: typeof syntax;
    take_answer: typeof take;
  };
  new Uint8Array(memory.buffer).set([0, 97, 115, 109, 1, 0, 0, 0], 0);
  const failed = empty.run_stage(0, 8, module.length, source.length);
  empty.take_answer(out);
  assert.equal(new Uint8Array(memory.buffer)[out], 1);
  assert.ok(failed > 1);
});

test("one instance takes each job, and gives the page control between them", (context) => {
  if (!existsSync(built("page_opt"))) {
    context.skip("run scripts/build-stages.sh");
    return;
  }
  const run = startJobs(new WebAssembly.Module(readFileSync(built("page_opt"))));
  const none = () => {
    throw new Error("no job here asks anything");
  };
  // Settings that do not read: the stage takes them, and says so of each job.
  const [settings, first, second] = [Uint8Array.of(0), Uint8Array.of(9), Uint8Array.of(9)].map(
    (job) => new TextDecoder().decode(run(job, none)),
  );
  assert.equal(settings, "\0");
  assert.match(first!, /the settings do not read/);
  assert.equal(second, first);

  // A module that is no stage fails its job, and the next.
  const empty = new WebAssembly.Module(Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0));
  const broken = startJobs(empty);
  for (const job of [settings, first]) {
    assert.equal(broken(new TextEncoder().encode(job), none)[0], 1);
  }
});
