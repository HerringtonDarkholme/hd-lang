import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";
import { zstdCompressSync } from "node:zlib";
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

const stages = join(import.meta.dirname, "../../../target/stages");
const front = join(stages, "page_front.wasm");
const syntax = join(stages, "syntax.wasm");

interface Stages {
  stage(
    packed: number,
    packedLength: number,
    at: number,
    length: number,
    input: number,
    inputLength: number,
  ): number;
  start_stage(packed: number, packedLength: number, at: number, length: number): number;
  run_job(stage: number, job: number, length: number): number;
  end_stage(stage: number): void;
  take_answer(output: number): void;
}

/** A module that is no stage: it has no `hd.init` to call. */
const bare = Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0);

/** The packed frame of `module` and, after it, `bare`. */
const frameOf = (module: Uint8Array) => zstdCompressSync(Buffer.concat([module, bare]));

test("a stage does its jobs one after another, each asking the compiler inside its call", (context) => {
  if (!existsSync(front)) {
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
  const host = compilerImports(() => ({
    memory,
    hd_ask_input(length: number) {
      request = length;
      return asked;
    },
    hd_ask() {
      requests.push(new TextDecoder().decode(new Uint8Array(memory.buffer, asked, request)));
      // The byte 0 says that the text is the stage's to parse.
      return put(given, encoder.encode("\0x := 1\n"));
    },
    hd_ask_output: () => given,
  })).hd_web as unknown as Stages;
  const module = readFileSync(front);
  const packed = put(0, frameOf(module));
  const running = host.start_stage(0, packed, 0, module.length);
  const run = (text: string) => {
    const length = host.run_job(running, job, put(job, encoder.encode(text)));
    host.take_answer(out);
    return new DataView(memory.buffer, out, length);
  };
  for (const key of ["a", "b"]) {
    const answer = run(`syntax ${key}`);
    assert.equal(answer.getUint8(0), 0);
    assert.ok(tagsOf(answer).size > 5);
  }
  assert.equal(requests.length, 2);

  // The stage panics on it, and does no job after that.
  assert.equal(run("no job").getUint8(0), 1);
  assert.equal(run("syntax a").getUint8(0), 1);
  host.end_stage(running);

  const empty = host.start_stage(0, packed, module.length, bare.length);
  assert.ok(host.run_job(empty, job, 8) > 1);
  host.take_answer(out);
  assert.equal(new Uint8Array(memory.buffer)[out], 1);
});

test("the optimizer takes its settings as its first job, then a body in each", (context) => {
  const file = join(stages, "page_opt.wasm");
  if (!existsSync(file)) {
    context.skip("run scripts/build-stages.sh");
    return;
  }
  const memory = new WebAssembly.Memory({ initial: 128 });
  const [job, out] = [5 << 20, 6 << 20] as const;
  const unasked = () => {
    throw new Error("no job here asks anything");
  };
  const host = compilerImports(() => ({
    memory,
    hd_ask_input: unasked,
    hd_ask: unasked,
    hd_ask_output: unasked,
  })).hd_web as unknown as Stages;
  const module = readFileSync(file);
  const frame = frameOf(module);
  new Uint8Array(memory.buffer).set(frame);
  const running = host.start_stage(0, frame.length, 0, module.length);
  const run = (byte: number) => {
    new Uint8Array(memory.buffer)[job] = byte;
    const length = host.run_job(running, job, 1);
    host.take_answer(out);
    return new TextDecoder().decode(new Uint8Array(memory.buffer, out, length));
  };
  // Settings that do not read: the stage takes them, and says so of each job.
  assert.equal(run(0), "\0");
  const first = run(9);
  assert.match(first, /the settings do not read/);
  assert.equal(run(9), first);
  host.end_stage(running);
});

/** The tags of an answer's columns, each checked to be whole. */
function tagsOf(answer: DataView): Set<number> {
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
  return tags;
}

test("a stage of one input answers it whole in a fresh instance, or says why it failed", (context) => {
  if (!existsSync(syntax)) {
    context.skip("run scripts/build-stages.sh");
    return;
  }
  const memory = new WebAssembly.Memory({ initial: 64 });
  const host = compilerImports(() => compiler(memory)).hd_web as unknown as Stages;
  const module = readFileSync(syntax);
  const packed = frameOf(module);
  new Uint8Array(memory.buffer).set(packed, 0);
  const source = new TextEncoder().encode("x := 1\n");
  new Uint8Array(memory.buffer).set(source, packed.length);
  const out = 1 << 20;
  const run = (at: number, length: number) =>
    host.stage(0, packed.length, at, length, packed.length, source.length);
  const length = run(0, module.length);
  host.take_answer(out);
  const answer = new DataView(memory.buffer, out, length);
  assert.equal(answer.getUint8(0), 0);
  assert.ok(tagsOf(answer).size > 5);
  assert.equal(run(0, module.length), length);

  assert.ok(run(module.length, bare.length) > 1);
  host.take_answer(out);
  assert.equal(new Uint8Array(memory.buffer)[out], 1);
});
