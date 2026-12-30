// The emitter's and the linker's work grows with the program, not faster, and
// that of `std.text`'s case methods with their text. Each function entry,
// each turn of a loop and each 16 bytes of a bulk copy or fill in the program,
// std and the runtime included, adds one to a counter, so no loop is left out;
// the counts are the same in every run. Programs of one shape at sizes N and 4N
// are linked, in dev and release builds, and bodies of one shape are emitted;
// what making the program or the body costs is taken off.
//
//     HD=PATH_TO_HD node --test tests/link/steps.test.ts
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { test } from "node:test";
import { decode, leb, parse, write } from "../link.ts";

const PACKAGE = resolve(import.meta.dirname, "../..");
/** The programs that are counted: their levels, and each shape of
 * `src/bin/NAME.hd` with its smaller size. Four times the size may take `most`
 * times the steps: a sort takes slightly more than four, and the counts have no
 * noise. A body of one block is little more than the sort of its rows, so it
 * starts where the sort's growth is near four: `texts` takes 4.52 times the steps
 * from 1000, 4.29 from 4000 and 4.19 from 16000. A dev link places its numbers
 * by content from 1,024 functions on, so the shapes with a function for each entry
 * start above that. */
const PROGRAMS = {
  link_steps: {
    most: 4.2,
    levels: ["debug", "packed", "release", "verified"],
    shapes: {
      functions: 2000,
      statements: 2000,
      locals: 1000,
      nested: 1000,
      records: 2000,
      table: 1000,
      bindings: 1000,
    },
  },
  emit_steps: {
    most: 4.5,
    levels: ["debug"],
    shapes: {
      moves: 1000,
      drives: 1000,
      texts: 4000,
      cases: 1000,
      breaks: 1000,
      closures: 1000,
      captures: 1000,
      constants: 1000,
      jobs: 1000,
    },
  },
  // Each byte is read and written a fixed number of times, so nothing is
  // added to four times but what a call costs.
  case_steps: {
    most: 4.02,
    levels: ["release"],
    shapes: { whole: 4000, ascii: 4000, mixed: 4000 },
  },
};

const LOOP = 0x03;
const [GET, SET] = [0x23, 0x24];
/** `memory.copy` and `memory.fill`, whose length is on top of the stack. */
const isBulk = ([prefix, sub]: Uint8Array): boolean =>
  prefix === 0xfc && (sub === 0x0a || sub === 0x0b);

/** The program `bytes` with a global `steps`, which it counts in. */
function counted(bytes: Uint8Array): WebAssembly.Module {
  const module = parse(bytes);
  // A mutable `i64` that starts at 0.
  const steps = module.globals.push(Buffer.from([0x7e, 1, 0x42, 0, 0x0b])) - 1;
  const length = module.globals.push(Buffer.from([0x7f, 1, 0x41, 0, 0x0b])) - 1;
  module.exports.push({ name: "steps", kind: 3, index: steps });
  const add = (...value: number[]) =>
    Buffer.from([GET, ...leb(steps), ...value, 0x7c, SET, ...leb(steps)]);
  const tick = add(0x42, 1);
  // The length goes to its global, is added as `i64(length) >> 4`, and back.
  const bulk = Buffer.concat([
    Buffer.from([SET, ...leb(length)]),
    add(GET, ...leb(length), 0xad, 0x42, 4, 0x88),
    Buffer.from([GET, ...leb(length)]),
  ]);
  for (const one of module.functions) {
    const { locals, code } = decode(one.body);
    const parts = code.flatMap(({ code: op, bytes: own }) => {
      if (op === LOOP) {
        return [own, tick];
      }
      return isBulk(own) ? [bulk, own] : [own];
    });
    one.body = Buffer.concat([locals, tick, ...parts]);
  }
  return new WebAssembly.Module(write(module));
}

function build(name: string): WebAssembly.Module {
  const flags = ["--release", "--engine", "node", `src/bin/${name}.hd`];
  execFileSync(process.env.HD ?? "hd", ["build", ...flags], {
    cwd: PACKAGE,
    stdio: ["ignore", "ignore", "inherit"],
    timeout: 120_000,
  });
  return counted(readFileSync(join(PACKAGE, `build/release/files/${name}.wasm`)));
}

/** The steps of one run of `program` with `args`, and what it prints. */
function run(program: WebAssembly.Module, ...args: string[]): { steps: number; out: string } {
  let out = "";
  const buffer = () => Buffer.from((exports["hd.x"] as WebAssembly.Memory).buffer);
  const said = (length: number) => {
    out += buffer().subarray(0, length).toString();
  };
  const texts = args.map((arg) => [...leb(arg.length), ...Buffer.from(arg)]);
  const list = Buffer.from([...leb(args.length), ...texts.flat()]);
  const { exports } = new WebAssembly.Instance(program, {
    "hd:Args": { list: () => (buffer().set(list), list.length) },
    "hd:Console": {
      write_sync: (length: number) => (said(length), buffer().fill(0, 0, 1), 1),
      write_error_sync: (length: number) => (said(length), buffer().fill(0, 0, 1), 1),
    },
    "hd:prim": {
      string_lower: () => assert.fail("asked the host"),
      string_upper: () => assert.fail("asked the host"),
    },
    "hd:rt": { hash_seed: () => 7n, panic: () => {}, stderr: said },
  });
  try {
    (exports["hd.init"] as () => void)();
    const status = (exports["hd.poll"] as (driver: number) => number)(0);
    assert.equal(status, 0, out);
  } catch (error) {
    assert.fail(`${args.join(" ")}: ${out}${error}`);
  }
  return { steps: Number((exports["steps"] as WebAssembly.Global<"i64">).value), out };
}

for (const [name, { most, levels, shapes }] of Object.entries(PROGRAMS)) {
  const program = build(name);
  for (const [shape, size] of Object.entries(shapes)) {
    for (const level of levels) {
      test(`${name} ${shape}, ${level}: four times the size, about four times the steps`, (context) => {
        const [small, large] = [size, 4 * size].map((count) => {
          const made = run(program, shape, String(count), level);
          assert(Number(made.out) > 0, made.out);
          return made.steps - run(program, shape, String(count), "none").steps;
        });
        const grown = large / small;
        context.diagnostic(`${small} and ${large} steps, ${grown.toFixed(2)} times`);
        assert(grown <= most, `${grown.toFixed(2)} times the steps`);
      });
    }
  }
}
