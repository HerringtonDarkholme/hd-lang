// Runs each function a pass of `pkg.wasm_opt` changed, before and after it,
// on the same inputs, and compares what the two do (#3384).
//
//     wasm-opt PASS FILE > OUT; node run.mjs OUT [--inputs N] [--show N] [--only K]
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

const args = process.argv.slice(2);
const flag = (name, otherwise) => {
  const at = args.indexOf(name);
  return at < 0 ? otherwise : Number(args.splice(at, 2)[1]);
};
const INPUTS = flag("--inputs", 6);
const SHOW = flag("--show", 5);
const ONLY = flag("--only", -1);
const COUNTS = flag("--counts", 0);
const TRACING = flag("--tracing", COUNTS);

// Memory 0: static data below 1/4 MiB, the local stack, then the heap.
const STATIC_END = 0x40000;
const STACK_LOW = 0x40000;
const STACK_TOP = 0x60000;
const HEAP = 0x60000;
const SIZE = 0x100000;
const TICKS = flag("--fuel", 3000);

class Fuel extends Error {}
class Panic extends Error {}

const mix = (a, b) => {
  let h = Math.imul(a ^ (b + 0x9e3779b9 + (a << 6) + (a >>> 2)), 0x85ebca6b);
  h ^= h >>> 13;
  h = Math.imul(h, 0xc2b2ae35);
  return (h ^ (h >>> 16)) >>> 0;
};

// A word a program may hold: a small number, a flag, a length, an aligned
// heap or static address, or any bits.
const word = (h) => {
  const v = h >>> 5;
  switch (h & 31) {
    case 0: case 1: case 2: case 3: case 4: case 5: return 0;
    case 6: case 7: case 8: case 9: return 1;
    case 10: case 11: return 2;
    case 12: return -1;
    case 13: case 14: case 15: return v & 15;
    case 16: return v & 0xff;
    case 17: return v | 0;
    case 18: return 0x400 + (v & 0x3fff) * 8;
    default: return HEAP + 0x400 + (v % 0xf000) * 8;
  }
};
const wide = (h) => {
  const low = BigInt(word(h) >>> 0);
  const k = mix(h, 7);
  if ((k & 15) === 0) return BigInt.asIntN(64, (BigInt(word(mix(h, 9)) >>> 0) << 32n) | low);
  return (k & 4) && low >> 31n ? low - (1n << 32n) : low;
};
const value = (kind, h) => {
  if (kind === "i64") return wide(h);
  if (kind === "f32" || kind === "f64") return (h & 7) === 0 ? NaN : (h & 7) === 1 ? -0 : word(h) / 2;
  return word(h);
};

// The memory every run starts from.
const IMAGE = new Int32Array(SIZE / 4);
for (let i = 0; i < IMAGE.length; i++) IMAGE[i] = word(mix(i, 0x1234));
if (COUNTS) for (let i = 0; i < STATIC_END / 4; i += 2) IMAGE[i] = 0;
const BUFFER = new Int32Array(0x20000 / 4).map((_, i) => mix(i, 0x77));


// The parameter and result kinds of each function type and import, read from
// the module's own bytes.
function shape(bytes) {
  let at = 8;
  const u = () => {
    let r = 0;
    let s = 0;
    for (;;) {
      const b = bytes[at++];
      r |= (b & 127) << s;
      if (b < 128) return r >>> 0;
      s += 7;
    }
  };
  const name = () => {
    const n = u();
    const text = bytes.toString("latin1", at, at + n);
    at += n;
    return text;
  };
  const kind = { 0x7f: "i32", 0x7e: "i64", 0x7d: "f32", 0x7c: "f64", 0x7b: "v128" };
  const types = [];
  const imports = [];
  while (at < bytes.length) {
    const id = bytes[at++];
    const end = u() + at;
    if (id === 1) {
      for (let n = u(); n > 0; n--) {
        at++;
        const params = Array.from({ length: u() }, () => kind[bytes[at++]]);
        const results = Array.from({ length: u() }, () => kind[bytes[at++]]);
        types.push({ params, results });
      }
    } else if (id === 2) {
      for (let n = u(); n > 0; n--) {
        const module = name();
        const field = name();
        at++;
        imports.push({ module, field, type: types[u()] });
      }
    }
    at = end;
  }
  return { main: types[0], imports };
}

const shown = (v) => (typeof v === "bigint" ? `${v}n` : Object.is(v, -0) ? "-0" : String(v));

// One run of module `m` from `seed`: what it did.
function run(m, s, kinds, seed, limit) {
  const table = (text) => new Map(text === "" ? [] : text.split(",").map((row) => [row.slice(0, -2), row.slice(-1)]));
  const [namesText, globalsText, fixed, dataText, heldText] = kinds.split("|");
  const names = table(namesText);
  const globals = table(globalsText);
  const pairs = (text) => (text === "" ? [] : text.split(",").map((row) => row.split(":")));
  const constants = new Map(pairs(heldText));
  const calls = [];
  const counts = new Map();
  let ticks = 0;
  let exports;
  let memory;
  // The net counts as one word: the sum over the objects of a hash of the
  // address times its count, so a count changes it in one step.
  let held = 0;
  const count = (p, by) => {
    const key = shown(p);
    if (Number(p) < STATIC_END && Number(p) >= 0) return;
    held = (held + Math.imul(mix(Number(p) | 0, 0x5eed), by)) | 0;
    const next = (counts.get(key) ?? 0) + by;
    if (next === 0) counts.delete(key);
    else counts.set(key, next);
  };
  const imports = { t: { t: () => { if (++ticks > limit) throw new Fuel(); } }, f: {}, i: {} };
  for (const { module, field, type } of s.imports) {
    if (module === "t") continue;
    const kind = module === "f" ? names.get(field) : "i";
    const any = kind === "p" || kind === "m";
    const what = kind === "p" ? "+" : kind === "m" ? "-" : kind;
    imports[module][field] = (...given) => {
      if (++ticks > limit) throw new Fuel();
      if (what === "q") return undefined;
      if (COUNTS && (what === "+" || what === "-") && given.length === 1) {
        // The helper itself (`rt:retain_known`, `rt:release_known`): what
        // the inlined fast path leaves to it is part of the trace.
        const p = Number(given[0]);
        // Nothing below the heap owns a count, and no address is below 8.
        if (p === 0 || (any && p >= 8 && p < HEAP)) return undefined;
        const view = new DataView(exports.m0.buffer);
        const at = p;
        if (at < 8 || at > SIZE) throw new WebAssembly.RuntimeError("memory access out of bounds");
        const now = view.getInt32(at - 8, true);
        // The function wrote over a static object's count: no program does.
        if (at < STATIC_END && now !== 0) throw new WebAssembly.RuntimeError("count out of bounds");
        const tracing = [...globals].some(([k, what]) => what === "t" && Number(exports[`g${k}`].value) !== 0);
        const candidate = view.getInt32(at - 4, true) >>> 30 === 2;
        if (what === "+") {
          // Nor does a program hold an object 2^32 times.
          if (now === -1) throw new WebAssembly.RuntimeError("count out of bounds");
          if (now !== 0) view.setInt32(at - 8, now + 1, true);
        } else if (now >>> 0 > 1 && !tracing && !candidate) view.setInt32(at - 8, now - 1, true);
        else if (now !== 0 || tracing) calls.push(`drop(${p})`);
        return undefined;
      }
      if (what === "+" || what === "-") {
        for (const p of given) if (Number(p) !== 0) count(p, what === "+" ? 1 : -1);
        return undefined;
      }
      if (what === "!") throw new Panic(`${field} holding ${held}`);
      let h = mix(seed, calls.length + 1);
      for (const v of given) h = mix(h, typeof v === "bigint" ? Number(v & 0xffffffffn) ^ Number((v >> 32n) & 0xffffffffn) : Number.isNaN(v) ? 5 : v | 0);
      h = mix(h, Number(field) + 1);
      calls.push(`${module}${field}(${given.map(shown)})${held === 0 ? "" : `:${held}`}`);
      for (let k = 0; k < 3; k++) {
        const w = mix(h, k);
        memory[(HEAP >> 2) + (w % ((SIZE - HEAP) >> 2))] = word(mix(w, 3));
      }
      for (const [k, what] of globals) {
        if (what === "g" && !constants.has(k) && (mix(h, 50 + Number(k)) & 7) === 0) exports[`g${k}`].value = value(globalKinds.get(k), mix(h, 90 + Number(k)));
      }
      const out = type.results.map((kind, k) => value(kind, mix(h, 100 + k)));
      return out.length === 0 ? undefined : out.length === 1 ? out[0] : out;
    };
  }
  exports = new WebAssembly.Instance(m, imports).exports;
  const globalKinds = new Map([...globals.keys()].map((k) => [k, typeof exports[`g${k}`].value === "bigint" ? "i64" : "i32"]));
  memory = new Int32Array(exports.m0.buffer);
  memory.set(IMAGE);
  // Each input has some words of its own.
  for (let k = 0; k < 4000; k++) {
    const w = mix(seed, k + 1000);
    const at = w % (SIZE >> 2);
    if (!COUNTS || at >= STATIC_END >> 2) memory[at] = word(mix(w, 11));
  }
  for (const [at, bytes] of pairs(dataText)) Buffer.from(exports.m0.buffer).write(bytes, Number(at), "hex");
  new Int32Array(exports.m1.buffer).set(BUFFER);
  for (const [k, what] of globals) {
    const g = exports[`g${k}`];
    const tracing = TRACING && (seed & 3) === 0 ? 1 : 0;
    const place = { s: STACK_TOP, l: STACK_LOW, h: HEAP, t: tracing };
    const v = constants.has(k) ? BigInt.asIntN(g.value === 0n ? 64 : 32, BigInt(constants.get(k))) : (place[what] ?? null);
    if (v === null) g.value = value(globalKinds.get(k), mix(seed, 500 + Number(k)));
    else g.value = globalKinds.get(k) === "i64" ? BigInt(v) : Number(v);
  }
  // A parameter that holds only constants is null or a static address.
  const given = s.main.params.map((kind, k) => {
    if (fixed[k] !== "1" || kind[0] !== "i") return value(kind, mix(seed, 200 + k));
    const at = (mix(seed, 200 + k) & 3) * 0x500;
    return kind === "i64" ? BigInt(at) : at;
  });
  let end;
  try {
    const out = exports.main(...given);
    end = `gives ${out === undefined ? "" : Array.isArray(out) ? out.map(shown) : shown(out)}`;
  } catch (e) {
    if (e instanceof Fuel) return { end: "fuel" };
    // The stack's end: a function that calls itself without one.
    if (e instanceof RangeError) return { end: "fuel" };
    if (e instanceof Panic) end = `panics ${e.message}`;
    else if (e instanceof WebAssembly.RuntimeError) {
      if (/out of bounds/.test(e.message)) return { end: "bounds" };
      end = `traps ${e.message}`;
    } else throw e;
  }
  const net = [...counts].sort().map(([p, n]) => `${p}:${n}`).join(" ");
  const state = [...globals.keys()].map((k) => `${k}=${shown(exports[`g${k}`].value)}`).join(" ");
  const all = new Uint8Array(exports.m0.buffer);
  return {
    given, end, calls: calls.join(" "), net, state,
    low: Buffer.from(all.subarray(0, STACK_LOW)), high: Buffer.from(all.subarray(HEAP, SIZE)),
    buffer: Buffer.from(new Uint8Array(exports.m1.buffer)).subarray(0, 0x20000),
  };
}

// How two runs differ, or null. A trap ends a run wherever it stands among
// the calls and stores around it, but not among the calls.
function differs(a, b) {
  const stops = a.end.startsWith("traps") || a.end.startsWith("panics");
  for (const part of ["end", "calls", ...(stops ? [] : ["net", "state"])]) {
    if (a[part] !== b[part]) return `${part}:\n    before ${a[part]}\n    after  ${b[part]}`;
  }
  for (const part of stops ? [] : ["low", "high", "buffer"]) {
    if (!a[part].equals(b[part])) {
      let k = 0;
      while (a[part][k] === b[part][k]) k++;
      return `${part} memory at ${k}: ${a[part][k]} and ${b[part][k]}`;
    }
  }
  return null;
}

// The totals of each list of passes, by its name.
const totals = new Map();
const none = () => ({
  functions: 0, changed: 0, invalid: 0, different: 0, undecided: 0, before: 0, after: 0,
  runs: { agree: 0, ended: 0, bounds: 0, fuel: 0 },
});
let printed = 0;
const say = (text) => { if (printed++ < SHOW) console.log(text); };
for (const file of args) {
  for await (const line of createInterface({ input: createReadStream(file) })) {
    const [k, name, kinds, before, after, a, b] = line.split(" ");
    if (b === undefined || (ONLY >= 0 && Number(k) !== ONLY)) continue;
    const list = /^\[([^\]]*)\]/.exec(name)?.[1] ?? "";
    if (!totals.has(list)) totals.set(list, none());
    const total = totals.get(list);
    const { runs } = total;
    total.functions++;
    total.before += Number(before);
    total.after += Number(after);
    const same = a === b;
    if (!same) total.changed++;
    const bytes = (same ? [a] : [a, b]).map((text) => Buffer.from(text, "hex"));
    const compiled = [];
    for (const [i, part] of bytes.entries()) {
      try {
        compiled.push(new WebAssembly.Module(part));
      } catch (e) {
        total.invalid++;
        say(`${file} ${k} ${name}: ${i ? "after" : "BEFORE"} is invalid: ${e.message}`);
        break;
      }
    }
    if (compiled.length < 2) continue;
    const s = shape(bytes[0]);
    const later = shape(bytes[1]);
    let decided = false;
    let bad = false;
    for (let input = 0; input < INPUTS && !bad; input++) {
      const seed = mix(input, 0xabc);
      let first;
      let second;
      try {
        first = run(compiled[0], s, kinds, seed, TICKS);
        if (first.end === "bounds" || first.end === "fuel") {
          runs[first.end]++;
          continue;
        }
        second = run(compiled[1], later, kinds, seed, 10 * TICKS);
      } catch (e) {
        if (!(e instanceof TypeError)) throw e;
        break; // A vector crosses to a stub.
      }
      decided = true;
      const how = second.calls === undefined ? `end: ${first.end} and ${second.end}` : differs(first, second);
      if (how !== null) {
        bad = true;
        total.different++;
        say(`${file} ${k} ${name} (${first.given.map(shown)}) input ${input}: ${how}`);
      } else {
        runs.agree++;
        if (first.end.startsWith("gives")) runs.ended++;
      }
    }
    if (!decided) total.undecided++;
  }
}
if (totals.size === 0) totals.set("", none());
for (const [list, total] of totals) {
  console.log(`${list === "" ? "" : `${list} `}${JSON.stringify(total)}`);
  if (total.invalid || total.different) process.exitCode = 1;
}
