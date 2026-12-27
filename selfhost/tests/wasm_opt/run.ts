// Runs each function a pass of `pkg.wasm_opt` changed, before and after it,
// on the same inputs, and compares what the two do (#3384).
//
//     wasm-opt PASS FILE > OUT; node run.ts OUT [--inputs N] [--show N] [--only K]
//         [--counts 1] [--fuel N] [--tracing 0]
//
// Each line of OUT is `K NAME KINDS SIZE SIZE BEFORE AFTER`
// (`src/bin/wasm_opt.hd`). Both modules must be valid. Then each runs on N
// inputs drawn from a seed: its parameters, its globals and its memory, with
// pointers among them. Its callees are stubs that record their arguments,
// change a little memory and give values drawn from what they were given, so
// two runs that call alike see the same world. The two runs must agree on
// the results, the calls, the memory past the local stack, the globals, and
// the net count each object took, or on the trap. They must also agree on those
// net counts at each call and at a panic, so a count that a pass moves over
// something that may see it, or drops on one path, is a difference.
//
// With `--counts 1` a count is made in the object's header, as the runtime's
// helpers do, for the pass that writes their fast paths in place; without, two
// forms may make different counts that come to the same net. Static data then
// has a count of 0, as an object that is never freed does. One run in four has
// the collector's trace on, whose counts no pass may skip; a pass that pairs
// counts off runs with `--tracing 0`.
//
// The optimizer takes the emitter's word that an address is in bounds, so an
// input where the first form reads or writes out of bounds decides nothing;
// nor does one that runs past the step limit. The report counts them.
import { createReadStream } from "node:fs";
import { createInterface } from "node:readline";

/** A value class, as an operand or a result has it. */
type Kind = "i32" | "i64" | "f32" | "f64" | "v128";
type Value = number | bigint;
interface Signature {
  params: Kind[];
  results: Kind[];
}
interface Import {
  module: string;
  field: string;
  type: Signature;
}
/** What a module's own bytes say of it: its function's type and its imports. */
interface Shape {
  main: Signature;
  imports: Import[];
}
/**
 * What a symbol or a global stands for. A symbol: `+` or `-` for a count of an
 * object, `p` or `m` for one that may be of null or static data, `q` for a
 * call that does nothing, `!` for a panic, `f` for any other. A global: `s`,
 * `l`, `h` and `t` for the stack's pointer and limit, the heap's floor and the
 * tracing flag, `g` for any other.
 */
type Role = string;
/** An import: it gives no value, one, or a list. */
type Stub = (...given: Value[]) => Value | Value[] | undefined | void;
interface Compiled {
  module: WebAssembly.Module;
  shape: Shape;
  /** The instance that its runs share, and the world that its stubs act on. */
  shared?: { exports: WebAssembly.Exports; turn: { world: World } };
}
/** What one input says of two forms: nothing, that they agree, or `how` not. */
interface Verdict {
  decided: boolean;
  how?: string;
}
/** The module's exports: its function, its memories and its globals, `g0` on. */
interface Exports {
  main: (...given: Value[]) => Value | Value[] | undefined;
  m0: WebAssembly.Memory;
  m1: WebAssembly.Memory;
}
/** What a run did, for one that ended by itself. */
interface Trace {
  given: Value[];
  end: string;
  calls: string;
  net: string;
  state: string;
  low: Buffer;
  high: Buffer;
  buffer: Buffer;
}
/** How a run came out: a trace, or a run that decides nothing. */
type Outcome = { ran: Trace } | { ran: undefined; why: "bounds" | "fuel" };
interface Total {
  functions: number;
  changed: number;
  invalid: number;
  different: number;
  undecided: number;
  before: number;
  after: number;
  runs: { agree: number; ended: number; bounds: number; fuel: number };
}

const args = process.argv.slice(2);
const flag = (name: string, otherwise: number): number => {
  const at = args.indexOf(name);
  return at < 0 ? otherwise : Number(args.splice(at, 2)[1]);
};
const INPUTS = flag("--inputs", 6);
const SHOW = flag("--show", 5);
const ONLY = flag("--only", -1);
const COUNTS = flag("--counts", 0) !== 0;
const TRACING = flag("--tracing", COUNTS ? 1 : 0) !== 0;
const TICKS = flag("--fuel", 3000);

// Memory 0: static data below 1/4 MiB, the local stack, then the heap.
const STATIC_END = 0x40000;
const STACK_LOW = 0x40000;
const STACK_TOP = 0x60000;
const HEAP = 0x60000;
const SIZE = 0x100000;
const BUFFER_SIZE = 0x20000;

class Fuel extends Error {}
class Panic extends Error {}

const outOfBounds = (what: string): Error => new WebAssembly.RuntimeError(`${what} out of bounds`);

const mix = (left: number, right: number): number => {
  let hash = Math.imul(left ^ (right + 0x9e3779b9 + (left << 6) + (left >>> 2)), 0x85ebca6b);
  hash ^= hash >>> 13;
  hash = Math.imul(hash, 0xc2b2ae35);
  return (hash ^ (hash >>> 16)) >>> 0;
};

// The words a program may hold, by the low five bits of a hash: small numbers,
// flags, lengths, aligned static addresses, any bits, and for the rest aligned
// heap addresses.
const WORDS: ((bits: number) => number)[] = [
  ...Array.from({ length: 6 }, () => () => 0),
  ...Array.from({ length: 4 }, () => () => 1),
  () => 2,
  () => 2,
  () => -1,
  ...Array.from({ length: 3 }, () => (bits: number) => bits & 15),
  (bits) => bits & 0xff,
  (bits) => bits | 0,
  (bits) => 0x400 + (bits & 0x3fff) * 8,
];
const heapAddress = (bits: number): number => HEAP + 0x400 + (bits % 0xf000) * 8;
const word = (hash: number): number => (WORDS[hash & 31] ?? heapAddress)(hash >>> 5);
const wide = (hash: number): bigint => {
  const low = BigInt(word(hash) >>> 0);
  const form = mix(hash, 7);
  if ((form & 15) === 0) {
    return BigInt.asIntN(64, (BigInt(word(mix(hash, 9)) >>> 0) << 32n) | low);
  }
  return (form & 4) !== 0 && low >> 31n !== 0n ? low - (1n << 32n) : low;
};
const float = (hash: number): number => {
  if ((hash & 7) === 0) {
    return NaN;
  }
  return (hash & 7) === 1 ? -0 : word(hash) / 2;
};
const value = (kind: Kind, hash: number): Value => {
  if (kind === "i64") {
    return wide(hash);
  }
  return kind === "f32" || kind === "f64" ? float(hash) : word(hash);
};

// The memory every run starts from.
const IMAGE = new Int32Array(SIZE / 4).map((_, i) =>
  COUNTS && i < STATIC_END / 4 && i % 2 === 0 ? 0 : word(mix(i, 0x1234)),
);
const BUFFER = new Int32Array(BUFFER_SIZE / 4).map((_, i) => mix(i, 0x77));

const KINDS = new Map<number, Kind>([
  [0x7f, "i32"],
  [0x7e, "i64"],
  [0x7d, "f32"],
  [0x7c, "f64"],
  [0x7b, "v128"],
]);

/** Reads a module's bytes. */
class Reader {
  at = 8;
  readonly bytes: Buffer;

  constructor(bytes: Buffer) {
    this.bytes = bytes;
  }

  number(): number {
    let result = 0;
    for (let shift = 0; ; shift += 7) {
      const byte = this.bytes[this.at++];
      result |= (byte & 127) << shift;
      if (byte < 128) {
        return result >>> 0;
      }
    }
  }

  name(): string {
    const length = this.number();
    this.at += length;
    return this.bytes.toString("latin1", this.at - length, this.at);
  }

  kind(): Kind {
    const found = KINDS.get(this.bytes[this.at++]);
    if (found === undefined) {
      throw new Error(`no value class at ${this.at - 1}`);
    }
    return found;
  }

  list<Item>(item: () => Item): Item[] {
    return Array.from({ length: this.number() }, item);
  }

  signature(): Signature {
    this.at++;
    return { params: this.list(() => this.kind()), results: this.list(() => this.kind()) };
  }

  import(types: Signature[]): Import {
    const module = this.name();
    const field = this.name();
    this.at++;
    return { module, field, type: types[this.number()] };
  }
}

/**
 * The parameter and result kinds of each function type and import, read from
 * the module's own bytes.
 */
function shape(bytes: Buffer): Shape {
  const reader = new Reader(bytes);
  let types: Signature[] = [];
  let imports: Import[] = [];
  while (reader.at < bytes.length) {
    const id = bytes[reader.at++];
    const end = reader.number() + reader.at;
    if (id === 1) {
      types = reader.list(() => reader.signature());
    } else if (id === 2) {
      imports = reader.list(() => reader.import(types));
    }
    reader.at = end;
  }
  return { main: types[0], imports };
}

const shown = (item: Value): string => {
  if (typeof item === "bigint") {
    return `${item}n`;
  }
  return Object.is(item, -0) ? "-0" : String(item);
};

// A value as 32 bits of a hash's input.
const folded = (item: Value): number => {
  if (typeof item === "bigint") {
    return Number(item & 0xffffffffn) ^ Number((item >> 32n) & 0xffffffffn);
  }
  return Number.isNaN(item) ? 5 : item | 0;
};

const rows = (text: string): string[] => (text === "" ? [] : text.split(","));
const roles = (text: string): Map<string, Role> =>
  new Map(rows(text).map((row) => [row.slice(0, -2), row.slice(-1)]));
const pairs = (text: string): [string, string][] =>
  rows(text).map((row) => {
    const [key, held] = row.split(":");
    return [key, held];
  });

/** A line's third field: what the function's names, globals and data are. */
interface Kinds {
  names: Map<string, Role>;
  globals: Map<string, Role>;
  /** `1` for each parameter that holds only constants. */
  fixed: string;
  data: [string, string][];
  /** The globals that always hold one number. */
  constants: Map<string, string>;
}
const kindsOf = (text: string): Kinds => {
  const [names, globals, fixed, data, held] = text.split("|");
  return {
    names: roles(names),
    globals: roles(globals),
    fixed,
    data: pairs(data),
    constants: new Map(pairs(held)),
  };
};

/** The stubs of a module's imports, which act on the world of the run. */
function imported(of: Shape, world: () => World): Record<string, Record<string, Stub>> {
  const found: Record<string, Record<string, Stub>> = {
    t: {
      t: () => {
        world().tick();
      },
    },
    f: {},
    i: {},
  };
  for (const item of of.imports) {
    if (item.module !== "t") {
      found[item.module][item.field] = (...given) => {
        const now = world();
        const role = item.module === "f" ? now.kinds.names.get(item.field) : "i";
        return now.answer(item, role, given);
      };
    }
  }
  return found;
}

/** The world of one run: the stubs a module calls, and what they saw. */
class World {
  readonly kinds: Kinds;
  readonly seed: number;
  readonly limit: number;
  readonly calls: string[] = [];
  readonly counts = new Map<string, number>();
  // The net counts as one word: the sum over the objects of a hash of the
  // address times its count, so a count changes it in one step.
  held = 0;
  ticks = 0;
  readonly instance: WebAssembly.Exports;
  readonly exports: Exports;
  readonly classes: Map<string, Kind>;
  readonly memory: Int32Array;

  constructor(compiled: Compiled, kinds: Kinds, seed: number, limit: number) {
    this.kinds = kinds;
    this.seed = seed;
    this.limit = limit;
    this.instance = this.enter(compiled);
    this.exports = this.instance as unknown as Exports;
    this.classes = new Map(
      [...kinds.globals.keys()].map((name) => [
        name,
        typeof this.global(name).value === "bigint" ? "i64" : "i32",
      ]),
    );
    this.memory = new Int32Array(this.exports.m0.buffer);
    this.fill();
    for (const [name, role] of kinds.globals) {
      this.start(name, role);
    }
  }

  // The instance of `compiled` for this run. Its runs share one, since a run
  // writes the whole of both memories and every global before it starts: a new
  // one for each run mapped 1.1 MB afresh, which took half of the time alone and
  // most of it beside other work (CI run 52035470493). One whose memory grew,
  // or that has a global nobody starts, is not used again.
  enter(compiled: Compiled): WebAssembly.Exports {
    const last = compiled.shared;
    if (last !== undefined && this.restarts(last.exports)) {
      last.turn.world = this;
      return last.exports;
    }
    const turn = { world: this as World };
    const imports = imported(compiled.shape, () => turn.world);
    const { exports } = new WebAssembly.Instance(compiled.module, imports);
    compiled.shared = { exports, turn };
    return exports;
  }

  restarts(exports: WebAssembly.Exports): boolean {
    const { m0, m1 } = exports as unknown as Exports;
    return (
      m0.buffer.byteLength === SIZE &&
      m1.buffer.byteLength === BUFFER_SIZE &&
      Object.keys(exports).every(
        (name) => !/^g\d/.test(name) || this.kinds.globals.has(name.slice(1)),
      )
    );
  }

  global(name: string): WebAssembly.Global {
    return this.instance[`g${name}`] as WebAssembly.Global;
  }

  tick(): void {
    if (++this.ticks > this.limit) {
      throw new Fuel();
    }
  }

  // What the stub of `item` does.
  answer(item: Import, role: Role | undefined, given: Value[]): ReturnType<Stub> {
    this.tick();
    const by = role === "+" || role === "p" ? 1 : -1;
    switch (role) {
      case "q":
        return undefined;
      case "!":
        throw new Panic(`${item.field} holding ${this.held}`);
      case "+":
      case "-":
      case "p":
      case "m":
        if (COUNTS && given.length === 1) {
          this.helper(Number(given[0]), by, role === "p" || role === "m");
        } else {
          this.count(given, by);
        }
        return undefined;
      default:
        return this.call(item, given);
    }
  }

  // Notes a count of each of `given` that is an object.
  count(given: Value[], by: number): void {
    for (const item of given) {
      const at = Number(item);
      if (at >= 0 && at < STATIC_END) {
        continue;
      }
      this.held = (this.held + Math.imul(mix(at | 0, 0x5eed), by)) | 0;
      const next = (this.counts.get(shown(item)) ?? 0) + by;
      if (next === 0) {
        this.counts.delete(shown(item));
      } else {
        this.counts.set(shown(item), next);
      }
    }
  }

  // The helper itself (`rt:retain_known`, `rt:release_known`), or with `any`
  // the one that leaves null and static data alone: what the inlined fast path
  // leaves to it is part of the trace.
  helper(at: number, by: number, any: boolean): void {
    // Nothing below the heap owns a count, and no address is below 8.
    if (at === 0 || (any && at >= 8 && at < HEAP)) {
      return;
    }
    if (at < 8 || at > SIZE) {
      throw outOfBounds("memory access");
    }
    const view = new DataView(this.exports.m0.buffer);
    const now = view.getInt32(at - 8, true);
    // The function wrote over a static object's count: no program does. Nor
    // does one hold an object 2^32 times.
    if ((at < STATIC_END && now !== 0) || (by === 1 && now === -1)) {
      throw outOfBounds("count");
    }
    if (by === 1) {
      view.setInt32(at - 8, now === 0 ? 0 : now + 1, true);
      return;
    }
    this.release(view, at, now);
  }

  release(view: DataView, at: number, now: number): void {
    const tracing = [...this.kinds.globals].some(
      ([name, role]) => role === "t" && Number(this.global(name).value) !== 0,
    );
    const candidate = view.getInt32(at - 4, true) >>> 30 === 2;
    if (now >>> 0 > 1 && !tracing && !candidate) {
      view.setInt32(at - 8, now - 1, true);
    } else if (now !== 0 || tracing) {
      this.calls.push(`drop(${at})`);
    }
  }

  // Any other call: it changes a little of the world, by what it was given.
  call(item: Import, given: Value[]): Value | Value[] | undefined {
    let hash = mix(this.seed, this.calls.length + 1);
    for (const one of given) {
      hash = mix(hash, folded(one));
    }
    hash = mix(hash, Number(item.field) + 1);
    const held = this.held === 0 ? "" : `:${this.held}`;
    this.calls.push(`${item.module}${item.field}(${given.map(shown)})${held}`);
    for (let k = 0; k < 3; k++) {
      const at = mix(hash, k);
      this.memory[(HEAP >> 2) + (at % ((SIZE - HEAP) >> 2))] = word(mix(at, 3));
    }
    for (const [name, role] of this.kinds.globals) {
      const id = Number(name);
      if (role === "g" && !this.kinds.constants.has(name) && (mix(hash, 50 + id) & 7) === 0) {
        this.global(name).value = value(this.classOf(name), mix(hash, 90 + id));
      }
    }
    const out = item.type.results.map((kind, k) => value(kind, mix(hash, 100 + k)));
    return out.length > 1 ? out : out[0];
  }

  classOf(name: string): Kind {
    return this.classes.get(name) ?? "i32";
  }

  // The memories, with some words of this input's own.
  fill(): void {
    this.memory.set(IMAGE);
    for (let k = 0; k < 4000; k++) {
      const hash = mix(this.seed, k + 1000);
      const at = hash % (SIZE >> 2);
      if (!COUNTS || at >= STATIC_END >> 2) {
        this.memory[at] = word(mix(hash, 11));
      }
    }
    const bytes = Buffer.from(this.exports.m0.buffer);
    for (const [at, hex] of this.kinds.data) {
      bytes.write(hex, Number(at), "hex");
    }
    new Int32Array(this.exports.m1.buffer).set(BUFFER);
  }

  // What the global `name` holds when the run starts.
  start(name: string, role: Role): void {
    const places: Record<Role, number> = {
      s: STACK_TOP,
      l: STACK_LOW,
      h: HEAP,
      t: TRACING && (this.seed & 3) === 0 ? 1 : 0,
    };
    const isWide = this.classOf(name) === "i64";
    const constant = this.kinds.constants.get(name);
    let first: Value =
      places[role] ?? value(this.classOf(name), mix(this.seed, 500 + Number(name)));
    if (constant !== undefined) {
      first = BigInt.asIntN(isWide ? 64 : 32, BigInt(constant));
    }
    this.global(name).value = isWide ? BigInt(first) : Number(first);
  }

  // The parameters. One that holds only constants is null or a static address.
  given(params: Kind[]): Value[] {
    return params.map((kind, k) => {
      const hash = mix(this.seed, 200 + k);
      if (this.kinds.fixed[k] !== "1" || !kind.startsWith("i")) {
        return value(kind, hash);
      }
      const at = (hash & 3) * 0x500;
      return kind === "i64" ? BigInt(at) : at;
    });
  }

  trace(given: Value[], end: string): Trace {
    const all = Buffer.from(this.exports.m0.buffer);
    return {
      given,
      end,
      calls: this.calls.join(" "),
      net: [...this.counts]
        .map(([at, count]) => `${at}:${count}`)
        .sort()
        .join(" "),
      state: [...this.kinds.globals.keys()]
        .map((name) => `${name}=${shown(this.global(name).value as Value)}`)
        .join(" "),
      low: all.subarray(0, STACK_LOW),
      high: all.subarray(HEAP, SIZE),
      buffer: Buffer.from(this.exports.m1.buffer).subarray(0, BUFFER_SIZE),
    };
  }
}

/** How a run ended that `error` stopped. */
function stopped(error: unknown): string {
  // The stack's end: a function that calls itself without one.
  if (error instanceof Fuel || error instanceof RangeError) {
    return "fuel";
  }
  if (error instanceof Panic) {
    return `panics ${error.message}`;
  }
  if (error instanceof WebAssembly.RuntimeError) {
    return error.message.includes("out of bounds") ? "bounds" : `traps ${error.message}`;
  }
  throw error;
}

/** One run of `compiled` from `seed`: what it did. */
function run(compiled: Compiled, kinds: Kinds, seed: number, limit: number): Outcome {
  const world = new World(compiled, kinds, seed, limit);
  const given = world.given(compiled.shape.main.params);
  let end: string;
  try {
    const out = world.exports.main(...given) ?? [];
    end = `gives ${(Array.isArray(out) ? out : [out]).map(shown)}`;
  } catch (error) {
    end = stopped(error);
  }
  return end === "fuel" || end === "bounds"
    ? { ran: undefined, why: end }
    : { ran: world.trace(given, end) };
}

/**
 * How two runs differ, if they do. A trap ends a run wherever it stands among
 * the stores around it, but not among the calls.
 */
function differs(before: Trace, after: Trace): string | undefined {
  const stops = !before.end.startsWith("gives");
  const texts = ["end", "calls", "net", "state"] as const;
  for (const part of stops ? texts.slice(0, 2) : texts) {
    if (before[part] !== after[part]) {
      return `${part}:\n    before ${before[part]}\n    after  ${after[part]}`;
    }
  }
  for (const part of stops ? [] : (["low", "high", "buffer"] as const)) {
    if (!before[part].equals(after[part])) {
      const at = before[part].findIndex((byte, k) => byte !== after[part][k]);
      return `${part} memory at ${at}: ${before[part][at]} and ${after[part][at]}`;
    }
  }
  return undefined;
}

const none = (): Total => ({
  functions: 0,
  changed: 0,
  invalid: 0,
  different: 0,
  undecided: 0,
  before: 0,
  after: 0,
  runs: { agree: 0, ended: 0, bounds: 0, fuel: 0 },
});
let printed = 0;
const say = (text: string): void => {
  if (printed++ < SHOW) {
    console.log(text);
  }
};

/** Runs both forms on one input: whether it decides something, and how they differ. */
function compare(forms: Compiled[], kinds: Kinds, input: number, total: Total): Verdict {
  const seed = mix(input, 0xabc);
  const first = run(forms[0], kinds, seed, TICKS);
  if (first.ran === undefined) {
    total.runs[first.why]++;
    return { decided: false };
  }
  const second = run(forms[1], kinds, seed, 10 * TICKS);
  const how =
    second.ran === undefined
      ? `end: ${first.ran.end} and ${second.why}`
      : differs(first.ran, second.ran);
  if (how !== undefined) {
    return { decided: true, how: `(${first.ran.given.map(shown)}) input ${input}: ${how}` };
  }
  total.runs.agree++;
  if (first.ran.end.startsWith("gives")) {
    total.runs.ended++;
  }
  return { decided: true };
}

/** Compares the two forms of the function `label` on every input. */
function check(label: string, forms: Compiled[], kinds: Kinds, total: Total): void {
  let decided = false;
  for (let input = 0; input < INPUTS; input++) {
    let verdict: Verdict;
    try {
      verdict = compare(forms, kinds, input, total);
    } catch (error) {
      if (error instanceof TypeError) {
        break; // A vector crosses to a stub.
      }
      throw error;
    }
    decided ||= verdict.decided;
    if (verdict.how !== undefined) {
      total.different++;
      say(`${label} ${verdict.how}`);
      break;
    }
  }
  if (!decided) {
    total.undecided++;
  }
}

/** The two forms, or fewer where one is invalid. */
function compile(label: string, hexes: string[], total: Total): Compiled[] {
  const forms: Compiled[] = [];
  for (const [i, hex] of hexes.entries()) {
    const bytes = Buffer.from(hex, "hex");
    try {
      forms.push({ module: new WebAssembly.Module(bytes), shape: shape(bytes) });
    } catch (error) {
      total.invalid++;
      const which = i === 0 ? "BEFORE" : "after";
      say(`${label}: ${which} is invalid: ${(error as Error).message}`);
      break;
    }
  }
  return forms;
}

// The totals of each list of passes, by its name.
const totals = new Map<string, Total>();

function line(file: string, text: string): void {
  const [k, name, kinds, before, after, ...hexes] = text.split(" ");
  if (hexes.length < 2 || (ONLY >= 0 && Number(k) !== ONLY)) {
    return;
  }
  const list = /^\[([^\]]*)\]/.exec(name)?.[1] ?? "";
  const total = totals.get(list) ?? none();
  totals.set(list, total);
  total.functions++;
  total.before += Number(before);
  total.after += Number(after);
  const same = hexes[0] === hexes[1];
  if (!same) {
    total.changed++;
  }
  const label = `${file} ${k} ${name}`;
  const forms = compile(label, same ? hexes.slice(0, 1) : hexes, total);
  if (forms.length === 2) {
    check(label, forms, kindsOf(kinds), total);
  }
}

for (const file of args) {
  for await (const text of createInterface({ input: createReadStream(file) })) {
    line(file, text);
  }
}
if (totals.size === 0) {
  totals.set("", none());
}
for (const [list, total] of totals) {
  console.log(`${list === "" ? "" : `${list} `}${JSON.stringify(total)}`);
  if (total.invalid + total.different > 0) {
    process.exitCode = 1;
  }
}
