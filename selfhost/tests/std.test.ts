// The runtime's functions under the real std, in programs that the compiler
// built: each program of `tests/std` runs with the compiler's functions and
// with those that hd wrote (`graft.ts`). Both print what is right, leave
// the same heap, byte for byte, and take no more of it for more rounds.
//
//     HD=PATH_TO_HD node --test tests/std.test.ts
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { graft } from "./graft.ts";
import { leb, parse, write } from "./link.ts";
import type { Dynamic } from "./world.ts";

const PROGRAMS = join(dirname(fileURLToPath(import.meta.url)), "std");
const PAGE = 65536;
const HIGH = 2 ** 31;
const [SLOTS, GENERATIONS] = [2 ** 20, 2 ** 11];
/** What `hd.poll` gives for a program that waits. */
const PENDING = -1;
/** What each program prints in round 4, by its source. */
const ROUND = 4;
const EXPECTED: Record<string, string> = {
  data: "3 0,1,2,3, n0n1n2n3n4n0n1 32.0 label 4 24",
  tasks: "fast1 4 b.2 190 4 r4",
};

const build = (flags: string[]) =>
  execFileSync(process.env.HD ?? "hd", ["build", ...flags], {
    cwd: PROGRAMS,
    stdio: ["ignore", "ignore", "inherit"],
    timeout: 120_000,
  });
build([]);

/** A program on the compiler's functions and on hd's. */
type Program = Record<"theirs" | "ours", ReturnType<typeof graft>>;

function load(name: string): Program {
  const bytes = readFileSync(join(PROGRAMS, "build", "debug", `${name}.wasm`));
  return { theirs: graft(bytes, { same: true }), ours: graft(bytes) };
}

const wire = (text: string): number[] => {
  const bytes = Buffer.from(text);
  return [...leb(bytes.length), ...bytes];
};

interface Ran {
  stdout: string;
  stderr: string;
  aborted: number;
  waits: number;
  /** Why it stopped, when it trapped. */
  trap?: string;
}

/**
 * Runs `bytes` with `args` in a host whose clock goes straight to the next
 * timer, and gives what it wrote and its heap at the end.
 */
function run(bytes: Uint8Array, args: string[]): Ran & { heap: Buffer; pages: number } {
  const module = parse(bytes);
  module.exports.push({ name: "heap", kind: 2, index: 0 });
  const out: Ran = { stdout: "", stderr: "", aborted: 0, waits: 0 };
  const timers = new Map<number, bigint>();
  let now = 0n;
  // As in hd's hosts, a handle is a slot and, above it, how often that slot
  // was used before, and one more, as none is 0. An operation that has ended
  // frees its slot.
  const free: number[] = [];
  let slotCount = 0;
  const end = (handle: number): void => {
    const [slot, uses] = [(handle - 1) % SLOTS, Math.floor((handle - 1) / SLOTS) + 1];
    assert(timers.delete(handle), `timer ${handle} is not there`);
    free.push((uses % GENERATIONS) * SLOTS + slot + 1);
  };
  let program: Dynamic;
  const buffer = () => Buffer.from(program["hd.x"].buffer);
  const answer = (bytesOut: number[]): number => {
    buffer().set(bytesOut);
    return bytesOut.length;
  };
  const text = (length: number): string => buffer().subarray(0, length).toString();
  const imports = {
    "hd:Args": { list: () => answer([args.length, ...args.flatMap(wire)]) },
    "hd:Console": {
      write_sync: (length: number) => {
        out.stdout += text(length);
        return answer([0]);
      },
    },
    "hd:Clock": {
      "sleep.start": (nanos: bigint) => {
        const handle = free.pop() ?? (slotCount += 1);
        timers.set(handle, now + nanos);
        return [1, handle];
      },
      "sleep.finish": (handle: number) => {
        const at = timers.get(handle);
        assert(at !== undefined && at <= now, `timer ${handle} is not due`);
        end(handle);
        return 0;
      },
    },
    "hd:rt": {
      abort: (handle: number) => {
        end(handle);
        out.aborted += 1;
      },
      hash_seed: () => 7n,
      panic: () => {},
      stderr: (length: number) => {
        out.stderr += text(length);
      },
    },
  };
  const instance = new WebAssembly.Instance(new WebAssembly.Module(write(module)), imports);
  program = instance.exports;
  try {
    program["hd.init"]();
    while (program["hd.poll"](0) === PENDING) {
      assert(timers.size, "the program waits for nothing");
      const [due, at] = [...timers].reduce((lhs, rhs) => (rhs[1] < lhs[1] ? rhs : lhs));
      now = at;
      out.waits += 1;
      buffer().writeUInt32LE(due);
      program["hd.wake"](1);
    }
  } catch (error) {
    if (!(error instanceof WebAssembly.RuntimeError)) {
      throw error;
    }
    out.trap = error.message;
  }
  assert(out.trap || timers.size === 0, "a timer is left");
  const heap = Buffer.from(program.heap.buffer);
  return { ...out, heap, pages: heap.length / PAGE };
}

/** The type of the function in each table slot of the program `bytes`. */
function slots(bytes: Uint8Array): number[] {
  const { elements, functions, imports } = parse(bytes);
  const out: number[] = [];
  for (const { first, functions: named } of elements) {
    for (const [at, index] of named.entries()) {
      out[first + at] = (imports[index] ?? functions[index - imports.length]).type;
    }
  }
  return out;
}

const alike = (lhs?: number, rhs?: number): boolean => lhs !== undefined && lhs === rhs;

/**
 * That two heaps hold the same, but that a word may name a function of one
 * type by two table slots: hd's functions have slots of their own, and its
 * own glue. Glue that does something else leaves another heap.
 */
function assertSameHeap({ theirs, ours }: Program, lhs: Buffer, rhs: Buffer): void {
  // hd's static data lies between the program's and the heap.
  const from = parse(ours.wasm).memories[0].min * PAGE;
  if (lhs.subarray(from).equals(rhs.subarray(from))) {
    return;
  }
  const [named, own] = [slots(theirs.wasm), slots(ours.wasm)];
  for (let at = from; at < lhs.length; at += 4) {
    const [was, is] = [lhs.readUInt32LE(at), rhs.readUInt32LE(at)];
    if (was !== is) {
      // A block's header has its glue's slot and one, as 0 is for no glue,
      // and the high bit beside it when the object takes part in cycles.
      const [old, slot] = [was % HIGH, is % HIGH];
      const same = alike(named[old], own[slot]) || alike(named[old - 1], own[slot - 1]);
      assert(same && was - old === is - slot, `the heaps differ at ${at}: ${was} and ${is}`);
    }
  }
}

/** Runs both forms of a program, and gives what hd's did. */
function both({ theirs, ours }: Program, args: string[]) {
  const [lhs, rhs] = [run(theirs.wasm, args), run(ours.wasm, args)];
  const { heap, ...rest } = lhs;
  const { heap: own, ...seen } = rhs;
  assert.deepEqual(seen, rest);
  assertSameHeap({ theirs, ours }, heap, own);
  return rhs;
}

for (const [name, settles] of [
  ["data", 3000],
  ["tasks", 20_000],
] as const) {
  test(`${name}: output, heap and room`, () => {
    const program = load(name);
    const short = both(program, ["70"]);
    const lines = short.stdout.trimEnd().split("\n");
    assert.equal(lines.length, 70);
    assert.equal(lines[ROUND], EXPECTED[name]);
    // A collection is due when the heap in use has doubled since the last, or
    // by the candidates, whose threshold grows: both settle within that many.
    const [settled, long] = [settles, 3 * settles].map(
      (count) => both(program, [String(count)]).pages,
    );
    assert.equal(long, settled, "more rounds take more memory");
  });
}

test("tasks: each round cancels the timer that lost", () => {
  assert.equal(both(load("tasks"), ["70"]).aborted, 70);
});

test("fails: a panic says why, and the program stops", () => {
  const program = load("fails");
  const built = both(program, ["1"]);
  assert.equal(built.stdout, "before\ntwo\n");
  assert.match(built.stderr, /after 2 and two/);
  assert(built.trap);
  const bounds = both(program, ["5"]);
  assert.equal(bounds.stdout, "before\n");
  assert.match(bounds.stderr, /index-out-of-bounds/);
});

test("the programs reach the functions of tasks, of cycles and of text", () => {
  const taken = new Set(["data", "tasks", "fails"].flatMap((name) => load(name).ours.taken));
  for (const name of [
    "collect",
    "cycle_trace",
    "wait_poll",
    "waker_drop",
    "str_append",
    "leb_get",
  ]) {
    assert(taken.has(`rt:${name}`), `no program runs rt:${name}`);
  }
});
