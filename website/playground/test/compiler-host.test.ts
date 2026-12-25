import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";
import { compilerImports } from "../src/compiler-host.ts";

/** A compiler that no stage asks. */
function compiler(memory: WebAssembly.Memory) {
  const never = () => assert.fail("nothing is asked");
  return { memory, hd_ask_input: never, hd_ask: never, hd_ask_output: never };
}

test("NFC uses a sized owned output, including expansion and memory growth", () => {
  const memory = new WebAssembly.Memory({ initial: 1, maximum: 2 });
  const imports = compilerImports(() => compiler(memory));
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

const stage = join(import.meta.dirname, "../../../target/stages/page_front.wasm");

interface Stages {
  start_stage(module: number, moduleLength: number): number;
  run_job(stage: number, job: number, length: number): number;
  end_stage(stage: number): void;
  take_answer(output: number): void;
}

test("a stage does its jobs one after another, each asking the compiler inside its call", (context) => {
  if (!existsSync(stage)) {
    context.skip("run scripts/build-stages.sh");
    return;
  }
  const memory = new WebAssembly.Memory({ initial: 128 });
  const encoder = new TextEncoder();
  const [asked, given, job, out] = [1 << 22, (1 << 22) + 4096, 5 << 20, 6 << 20] as const;
  const put = (at: number, bytes: Uint8Array) => {
    new Uint8Array(memory.buffer, at, bytes.length).set(bytes);
    return bytes.length;
  };
  const requests: string[] = [];
  let request = 0;
  const stages = compilerImports(() => ({
    memory,
    hd_ask_input(length: number) {
      request = length;
      return asked;
    },
    hd_ask() {
      requests.push(new TextDecoder().decode(new Uint8Array(memory.buffer, asked, request)));
      return put(given, encoder.encode("x := 1\n"));
    },
    hd_ask_output: () => given,
  })).hd_web as unknown as Stages;
  const module = put(0, readFileSync(stage));
  const running = stages.start_stage(0, module);
  const run = (text: string) => {
    const length = stages.run_job(running, job, put(job, encoder.encode(text)));
    stages.take_answer(out);
    return new DataView(memory.buffer, out, length);
  };
  for (const key of ["a", "b"]) {
    const answer = run(`syntax ${key}`);
    assert.equal(answer.getUint8(0), 0);
    const tags = new Set<number>();
    let at = 1;
    while (at < answer.byteLength) {
      const [tag, width, bytes] = [0, 4, 8].map((k) => answer.getUint32(at + k, true)) as [
        number,
        number,
        number,
      ];
      assert.ok([1, 2, 4].includes(width) && bytes % width === 0);
      tags.add(tag);
      at += 12 + bytes;
    }
    assert.equal(at, answer.byteLength);
    assert.ok(tags.size > 5);
  }
  assert.equal(requests.length, 2);

  // The stage panics on it, and does no job after that.
  assert.equal(run("no job").getUint8(0), 1);
  assert.equal(run("syntax a").getUint8(0), 1);
  stages.end_stage(running);

  // Not a stage: an empty module has no `hd.init` to call.
  put(job, Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0));
  const empty = stages.start_stage(job, 8);
  assert.ok(stages.run_job(empty, job, 8) > 1);
  stages.take_answer(out);
  assert.equal(new Uint8Array(memory.buffer)[out], 1);
});
