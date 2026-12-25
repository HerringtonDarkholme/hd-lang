// Runs each function a pass of `pkg.wasm_opt` changed, before and after it,
// on the same inputs, and compares what the two do (#3384).
//
//     wasm-opt PASS FILE > OUT; node run.mjs OUT [--inputs N] [--show N] [--only K]
//
// Each line of OUT is `K NAME KINDS SIZE SIZE BEFORE AFTER`
// (`src/bin/wasm_opt.hd`). Both modules must be valid. Then each runs on N
// inputs drawn from a seed: its parameters, its globals and its memory, with
// pointers among them. Its callees are stubs that record their arguments,
// change a little memory and give values drawn from what they were given, so
// two runs that call alike see the same world. The two runs must agree on
// the results, the calls, the memory past the local stack, the globals, and
// the net count each object took, or on the trap.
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

// Memory 0: static data below 1/4 MiB, the local stack, then the heap.
const STATIC_END = 0x40000;
const STACK_LOW = 0x40000;
const STACK_TOP = 0x60000;
const HEAP = 0x60000;
const SIZE = 0x100000;
const TICKS = 3000;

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
  if ((k & 3) === 0) return BigInt.asIntN(64, (BigInt(word(mix(h, 9)) >>> 0) << 32n) | low);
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
  const [names, globals] = kinds.split("|");
  const calls = [];
  const counts = new Map();
  let ticks = 0;
  let exports;
  let memory;
  const count = (p, by) => {
    const key = shown(p);
    if (Number(p) < STATIC_END && Number(p) >= 0) return;
    const next = (counts.get(key) ?? 0) + by;
    if (next === 0) counts.delete(key);
    else counts.set(key, next);
  };
  const imports = { t: { t: () => { if (++ticks > limit) throw new Fuel(); } }, f: {}, i: {} };
  for (const { module, field, type } of s.imports) {
    if (module === "t") continue;
    const what = module === "f" ? names[field] : "i";
    imports[module][field] = (...given) => {
      if (++ticks > limit) throw new Fuel();
      if (what === "+" || what === "-") {
        for (const p of given) if (Number(p) !== 0) count(p, what === "+" ? 1 : -1);
        return undefined;
      }
      if (what === "!") throw new Panic(field);
      let h = mix(seed, calls.length + 1);
      for (const v of given) h = mix(h, typeof v === "bigint" ? Number(v & 0xffffffffn) ^ Number((v >> 32n) & 0xffffffffn) : Number.isNaN(v) ? 5 : v | 0);
      h = mix(h, Number(field) + 1);
      calls.push(`${module}${field}(${given.map(shown)})`);
      for (let k = 0; k < 3; k++) {
        const w = mix(h, k);
        memory[(HEAP >> 2) + (w % ((SIZE - HEAP) >> 2))] = word(mix(w, 3));
      }
      for (let k = 0; k < globals.length; k++) {
        if (globals[k] === "g" && (mix(h, 50 + k) & 7) === 0) exports[`g${k}`].value = value(globalKinds[k], mix(h, 90 + k));
      }
      const out = type.results.map((kind, k) => value(kind, mix(h, 100 + k)));
      return out.length === 0 ? undefined : out.length === 1 ? out[0] : out;
    };
  }
  exports = new WebAssembly.Instance(m, imports).exports;
  const globalKinds = [...globals].map((_, k) => (typeof exports[`g${k}`].value === "bigint" ? "i64" : "i32"));
  memory = new Int32Array(exports.m0.buffer);
  memory.set(IMAGE);
  // Each input has some words of its own.
  for (let k = 0; k < 4000; k++) {
    const w = mix(seed, k + 1000);
    memory[w % (SIZE >> 2)] = word(mix(w, 11));
  }
  new Int32Array(exports.m1.buffer).set(BUFFER);
  for (let k = 0; k < globals.length; k++) {
    const g = exports[`g${k}`];
    const v = globals[k] === "s" ? STACK_TOP : globals[k] === "l" ? STACK_LOW : globals[k] === "t" ? 0 : null;
    if (v === null) g.value = value(globalKinds[k], mix(seed, 500 + k));
    else g.value = globalKinds[k] === "i64" ? BigInt(v) : v;
  }
  const given = s.main.params.map((kind, k) => value(kind, mix(seed, 200 + k)));
  let end;
  try {
    const out = exports.main(...given);
    end = `gives ${out === undefined ? "" : Array.isArray(out) ? out.map(shown) : shown(out)}`;
  } catch (e) {
    if (e instanceof Fuel) return { end: "fuel" };
    if (e instanceof Panic) end = `panics ${e.message}`;
    else if (e instanceof WebAssembly.RuntimeError) {
      if (/out of bounds/.test(e.message)) return { end: "bounds" };
      end = `traps ${e.message}`;
    } else throw e;
  }
  const net = [...counts].sort().map(([p, n]) => `${p}:${n}`).join(" ");
  const state = globals === "" ? "" : [...globals].map((_, k) => shown(exports[`g${k}`].value)).join(" ");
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

const total = { functions: 0, changed: 0, invalid: 0, different: 0, undecided: 0, before: 0, after: 0 };
const runs = { agree: 0, ended: 0, bounds: 0, fuel: 0 };
let printed = 0;
const say = (text) => { if (printed++ < SHOW) console.log(text); };
for (const file of args) {
  for await (const line of createInterface({ input: createReadStream(file) })) {
    const [k, name, kinds, before, after, a, b] = line.split(" ");
    if (b === undefined || (ONLY >= 0 && Number(k) !== ONLY)) continue;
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
console.log(JSON.stringify({ ...total, runs }));
process.exitCode = total.invalid || total.different ? 1 : 0;
