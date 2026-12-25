// The runtime's functions (`src/emit/rt/`) in a real engine: every module
// the `rt` executable writes is validated and run against a model of std's
// allocator that refuses a double free, a use of a freed count and a leak.
//
//     HD=PATH_TO_HD node --test tests/rt.test.mjs
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const lines = execFileSync(process.env.HD ?? "hd", ["run", "rt"], {
  cwd: root,
  encoding: "utf8",
  maxBuffer: 1 << 28,
  timeout: 300_000,
})
  .trim()
  .split("\n");
const modules = new Map(
  lines.map((line) => {
    const [name, hex] = line.split(" ");
    return [name, new WebAssembly.Module(Buffer.from(hex, "hex"))];
  }),
);

const HEADER = 8;
const CYCLIC = 0x8000_0000;
// std's metadata: 20 classes' freed lists, a word a class, from `FREED` on.
const TABLE = 65536 * 3;
const FREED = 640;
const encoder = new TextEncoder();
const decoder = new TextDecoder();

/** An instance over a model of std: blocks by address, each with a count. */
class World {
  constructor(kind, given = {}) {
    this.wide = kind === "wasm64";
    this.word = this.wide ? 8 : 4;
    this.live = new Map();
    this.granules = new Map();
    this.top = 65536 * 4;
    this.stderr = [];
    this.log = [];
    this.candidates = new Set();
    const p = (x) => this.ptr(x);
    const std = {
      alloc: (n) => p(this.alloc(Number(n))),
      free: (b) => this.free(Number(b)),
      raw_free: (b) => this.free(Number(b)),
      retain: (a) => this.retain(Number(a)),
      retain_known: (a) => this.retain(Number(a)),
      release: (a) => p(this.release(Number(a))),
      release_known: (a) => p(this.release(Number(a))),
      cycle_release: (a) =>
        p(this.x.Tracing.value && this.std.visit(a) ? 0 : this.release(Number(a))),
      block_of: (a) => p(this.blockOf(Number(a))),
      block_bytes: (b) => p(this.live.get(Number(b))),
      collect: (...hooks) => this.log.push(["collect", ...hooks.map(Number)]),
      adopt_deferred: () => p(0),
      due: () => 0,
      opaque: (a) => this.log.push(["opaque", Number(a)]),
      visit: () => 0,
      small_metadata: () => p(TABLE),
      small_alloc: (n) => p(this.alloc(Number(n))),
      audit: () => this.log.push("audit"),
      observe_unique: (n) => n,
      drain_quarantine: () => this.log.push("drain_quarantine"),
      collected: () => {},
      init: () => this.log.push("init"),
    };
    this.std = { ...std, ...given };
    const names = {
      std: (name) => this.std[name] ?? (() => this.log.push(name)),
      "hd:rt": (name) =>
        ({
          panic: () => {},
          stderr: (n) => this.stderr.push(this.buffer(n)),
          hash_seed: () => 77n,
          path_is_windows: () => (this.log.push("dialect"), 1),
        })[name],
      "hd:prim": (name) => given[name] ?? (() => 0),
      "app/handles": () => (h) => this.log.push(["handle", h]),
    };
    const imports = {};
    for (const { module, name } of WebAssembly.Module.imports(modules.get(kind)))
      (imports[module] ??= {})[name] = names[module](name);
    const { exports } = new WebAssembly.Instance(modules.get(kind), imports);
    // The probe names a global as its listing does.
    this.x = Object.fromEntries(
      Object.entries(exports).map(([name, x]) => [name.replace("Global.", ""), x]),
    );
    this.x.heap.grow(this.ptr(64));
  }

  ptr(x) {
    return this.wide ? BigInt(x) : x;
  }

  get view() {
    return new DataView(this.x.heap.buffer);
  }

  get bytes() {
    return new Uint8Array(this.x.heap.buffer);
  }

  alloc(size) {
    const bytes = Math.max(16, (size + 15) & ~15);
    const at = this.top;
    this.top += bytes;
    const short = this.top - this.x.heap.buffer.byteLength;
    if (short > 0) this.x.heap.grow(this.ptr(Math.ceil(short / 65536) + 64));
    this.bytes.fill(0xdd, at, at + bytes);
    this.live.set(at, bytes);
    for (let k = at; k < at + bytes; k += 16) this.granules.set(k / 16, at);
    return at;
  }

  free(block) {
    assert(this.live.has(block), `freed ${block}, which is no live block`);
    this.bytes.fill(0xee, block, block + this.live.get(block));
    this.live.delete(block);
  }

  /** Takes the blocks that wait on std's freed lists as freed. */
  settle() {
    for (let list = TABLE + FREED; list < TABLE + FREED + 128; list += 4) {
      for (let next, b = this.view.getUint32(list, true); b; b = next) {
        next = this.view.getUint32(b, true);
        this.free(b);
      }
      this.view.setUint32(list, 0, true);
    }
    return this.live.size;
  }

  blockOf(address) {
    const block = this.granules.get(Math.floor(address / 16));
    if (block === undefined) return 0;
    assert(this.live.has(block), `${address} is in a freed block`);
    return block;
  }

  count(address) {
    return this.view.getInt32(this.blockOf(address), true);
  }

  retain(address) {
    const block = this.blockOf(address);
    if (block) this.view.setInt32(block, this.count(block) + 1, true);
  }

  release(address) {
    const block = this.blockOf(address);
    if (!block) return 0;
    const count = this.count(block);
    assert(count > 0, `released ${address}, whose count is ${count}`);
    if (count === 1) return block;
    this.view.setInt32(block, count - 1, true);
    if (this.view.getUint32(block + 4, true) & CYCLIC) this.candidates.add(block);
    return 0;
  }

  load(at) {
    return this.wide ? Number(this.view.getBigUint64(at, true)) : this.view.getUint32(at, true);
  }

  store(at, x) {
    if (this.wide) this.view.setBigUint64(at, BigInt(x), true);
    else this.view.setUint32(at, x, true);
  }

  buffer(n) {
    return decoder.decode(new Uint8Array(this.x.buffer.buffer, 0, n));
  }

  /** A counted string: its address and length as the module takes them. */
  text(s) {
    const bytes = encoder.encode(s);
    const at = Number(this.x.str(this.ptr(bytes.length)));
    this.bytes.set(bytes, at);
    return [this.ptr(at), this.ptr(bytes.length)];
  }

  read([at, n]) {
    return decoder.decode(this.bytes.slice(Number(at), Number(at) + Number(n)));
  }

  /** Bytes at a place of the test's own. */
  put(at, bytes) {
    this.bytes.set(bytes, at);
    return this.ptr(at);
  }

  drop(value) {
    this.x.release_ref(Array.isArray(value) ? value[0] : value);
  }

  done() {
    this.settle();
    assert.deepEqual([...this.live.keys()], [], "blocks left");
  }

  trap(run) {
    assert.throws(run, WebAssembly.RuntimeError);
    return this.stderr.join("");
  }
}

const ALL = ["wasm32", "wasm64", "acyclic", "threads", "checked"];

/** One test for each kind of program. */
function each(name, kinds, run) {
  for (const kind of kinds) test(`${name} (${kind})`, () => run(kind));
}

each("validates", ALL, (kind) => {
  const names = WebAssembly.Module.exports(modules.get(kind)).map((e) => e.name);
  assert(names.includes("release_ref"));
});

each("an object has a count of 1 and its descriptor", ALL, (kind) => {
  const w = new World(kind);
  const made = [w.x.new(w.ptr(24), 0)];
  if (!w.wide) made.push(w.x.new_24(24, 0), w.x.new_large(4000, 0));
  for (const at of made) {
    assert.equal(w.count(Number(at)), 1);
    w.x.retain_ref(at);
    w.x.retain_any(at);
    assert.equal(w.count(Number(at)), 3);
    w.x.release_known_ref(at);
    w.x.release_ref(at);
    assert.equal(w.count(Number(at)), 1);
    w.x.release_ref(at);
  }
  w.x.release_ref(w.ptr(0));
  w.x.release_known_ref(w.ptr(0));
  w.done();
});

each("a request past the address space panics", ["wasm32", "checked"], (kind) => {
  const w = new World(kind);
  assert.match(
    w.trap(() => w.x.new(-4, 0)),
    /heap-exhausted: an object does not fit the heap/,
  );
});

each("the bump allocator grows its own pages", ["wasm32", "wasm64"], (kind) => {
  const w = new World(kind);
  const a = Number(w.x.rt_alloc(w.ptr(13)));
  const b = Number(w.x.rt_alloc(w.ptr(70000)));
  const c = Number(w.x.rt_alloc(w.ptr(8)));
  assert.equal(b % 65536, 0);
  assert.equal(c, b + 70000);
  assert.equal(a % 8, 0);
  assert(c + 8 <= w.x.heap.buffer.byteLength);
});

each("the inline class path keeps std's page tables", ["wasm32", "acyclic", "threads"], (kind) => {
  const table = 4096;
  const page = 65536;
  const w = new World(kind, {
    small_metadata: () => table,
    small_alloc: (bytes, cls) => (w.log.push([bytes, cls]), page + 65536 - 32),
    free: (b) => w.log.push(["free", b]),
  });
  const head = (cls) => table + 4 * cls;
  w.bytes.fill(0, table, table + 2048);
  w.bytes.fill(0, page, page + 65536);
  for (const at of [page + 16, page + 48]) {
    w.live.set(at, 32);
    for (const k of [at, at + 16]) w.granules.set(k / 16, at);
  }
  // Class 2 is 32 bytes: a payload of 24 and its header. In a program with
  // threads a cycle-capable object has a word more, so class 3.
  w.view.setUint32(head(2), page, true);
  w.view.setUint16(page + 14, 1, true);
  const a = w.x.new_24(24, 0) - HEADER;
  const b = w.x.new_24(24, 0) - HEADER;
  assert.deepEqual([a, b], [page + 16, page + 48]);
  assert.equal(w.view.getUint16(page + 12, true), 2);
  assert.equal(w.view.getUint16(page + 14, true), 5);
  // A freed block goes to the class's list, which the next takes from.
  w.x.release_ref(a + HEADER);
  assert.equal(w.view.getUint32(table + 640 + 8, true), a);
  w.x.free_class(b);
  assert.equal(w.x.new_24(24, 0) - HEADER, b);
  assert.equal(w.x.new_24(24, 0) - HEADER, a);
  assert.equal(w.view.getUint32(table + 640 + 8, true), 0);
  assert.equal(w.view.getUint16(page + 12, true), 2);
  // The page's last slot is std's.
  w.view.setUint16(page + 14, (65536 - 32) / 16, true);
  w.x.new_24(24, 0);
  assert.deepEqual(w.log, [[32, 2]]);
});

/** A node: the next one and a text, released by the glue in slot 0. */
function node(w, next, text, flags = 0) {
  const at = Number(w.x.new(w.ptr(3 * w.word), 1 + flags));
  w.store(at, Number(next));
  w.store(at + w.word, Number(text[0]));
  w.store(at + 2 * w.word, Number(text[1]));
  return w.ptr(at);
}

each("a long chain is freed without native recursion", ALL, (kind) => {
  const w = new World(kind);
  const text = w.text("shared");
  let head = 0;
  for (let k = 0; k < 200_000; k++) {
    w.retain(Number(text[0]));
    head = node(w, head, text, k % 2 ? CYCLIC : 0);
  }
  w.x.retain_node(head);
  assert.equal(w.count(Number(text[0])), 200_002);
  w.release(Number(text[0]));
  w.release(w.load(Number(head)));
  w.x.release_ref(head);
  assert.equal(w.count(Number(text[0])), 1);
  assert.equal(w.settle(), 1);
  assert.equal(w.x.Releasing.value, 0);
  w.drop(text);
  w.done();
});

each("the collector's hooks run an object's glue", ["wasm32", "wasm64", "threads", "checked"], (kind) => {
  const seen = [];
  const w = new World(kind, { visit: (a) => (seen.push(Number(a)), 1) });
  const text = w.text("held");
  const inner = node(w, 0, w.text("inner"));
  const outer = node(w, inner, text, CYCLIC);
  w.x.collect_all();
  const [, ...objects] = w.log.at(-1);
  const [trace, release, free] = objects.map((o) => w.x.table.get(w.view.getUint32(o, true)));
  const zero = w.ptr(0);
  trace(zero, w.ptr(Number(outer) - HEADER), zero);
  // Tracing hands over each reference and changes no count.
  assert.deepEqual(new Set(seen), new Set([Number(inner), Number(text[0])]));
  assert.equal(w.count(Number(inner)), 1);
  release(zero, inner, zero);
  release(zero, text[0], zero);
  free(zero, w.ptr(Number(outer) - HEADER), zero);
  w.done();
});

each("lists count their elements", ALL, (kind) => {
  const w = new World(kind);
  const list = Number(w.x.texts(3));
  assert(w.view.getUint32(list, true) >= 3);
  assert.equal(w.view.getUint32(list + 4, true), 0);
  const texts = ["a", "bc", "def"].map((s) => w.text(s));
  texts.forEach(([at, n], k) => {
    w.store(list + 16 + 2 * k * w.word, Number(at));
    w.store(list + 16 + (2 * k + 1) * w.word, Number(n));
  });
  w.view.setUint32(list + 4, 3, true);
  w.x.copy_texts(w.ptr(list + 16), 3);
  for (const [at] of texts) assert.equal(w.count(Number(at)), 2);
  w.drop(texts[1]);
  w.x.release_ref(w.ptr(list));
  assert.equal(w.settle(), 2);
  w.drop(texts[0]);
  w.drop(texts[2]);

  const nodes = Number(w.x.nodes(2));
  w.store(nodes + 16, Number(node(w, 0, w.text("x"))));
  w.store(nodes + 16 + w.word, 0);
  w.view.setUint32(nodes + 4, 2, true);
  w.x.release_ref(w.ptr(nodes));
  w.x.release_ref(w.x.ints(0));
  w.done();
  assert.match(
    w.trap(() => w.x.texts(-1)),
    /a list does not fit the heap/,
  );
});

each("a spilled value's hook runs in a frame", ALL, (kind) => {
  const seen = [];
  const w = new World(kind, {
    hook: (at) => {
      at = Number(at);
      seen.push(w.load(at), w.load(at + w.word), w.view.getBigInt64(at - 8, true));
    },
  });
  w.x.Stack.value = w.ptr(8192);
  w.x.StackLimit.value = w.ptr(8100);
  w.x.release_spilled(w.ptr(5), w.ptr(6));
  assert.deepEqual(seen, [5, 6, 0n]);
  assert.equal(Number(w.x.Stack.value), 8192);
  w.x.StackLimit.value = w.ptr(8190);
  assert.match(
    w.trap(() => w.x.release_spilled(w.ptr(5), w.ptr(6))),
    /stack-exhausted/,
  );
});

each("append grows in place, or moves to twice the room", ALL, (kind) => {
  const w = new World(kind);
  let s = w.text("ab");
  const first = s[0];
  const right = w.text("cdefg");
  s = w.x.append(...s, ...right);
  assert.equal(s[0], first);
  assert.equal(w.read(s), "abcdefg");
  // Another owner: the bytes move and the first keeps its own.
  w.retain(Number(s[0]));
  const old = s;
  s = w.x.append(...s, ...right);
  assert.notEqual(s[0], old[0]);
  assert.equal(w.read(s), "abcdefgcdefg");
  assert.equal(w.read(old), "abcdefg");
  assert.equal(w.count(Number(old[0])), 1);
  assert.deepEqual(w.x.append(...s, w.ptr(16), w.ptr(0)), s);
  // A static left side is copied; one past its room moves.
  const fixed = [w.put(64, encoder.encode("st")), w.ptr(2)];
  const joined = w.x.append(...fixed, ...right);
  assert.equal(w.read(joined), "stcdefg");
  const long = w.text("z".repeat(500));
  s = w.x.append(...s, ...long);
  assert.equal(w.read(s), "abcdefgcdefg" + "z".repeat(500));
  for (const one of [s, old, right, joined, long]) w.drop(one);
  w.done();
});

each("digits", ALL, (kind) => {
  const w = new World(kind);
  const show = (name, value) => {
    const [offset, n] = w.x[name](value, w.ptr(64));
    return w.read([64 + Number(offset), n]);
  };
  for (const v of [0n, 7n, -7n, 10n, 1234567890123n, 2n ** 63n - 1n, -(2n ** 63n)])
    assert.equal(show("fmt_i64", v), String(v));
  for (const v of [0n, 99n, 2n ** 64n - 1n])
    assert.equal(show("fmt_u64", BigInt.asIntN(64, v)), String(v));
});

each("texts cross in a buffer that grows", ALL, (kind) => {
  const w = new World(kind, {
    count: (n) => n,
    echo: (n) => {
      const body = w.buffer(n);
      const out = new Uint8Array(w.x.buffer.buffer);
      const bytes = encoder.encode(body.toUpperCase());
      let at = 0;
      let rest = bytes.length;
      do {
        out[at++] = (rest & 127) | (rest > 127 ? 128 : 0);
        rest >>= 7;
      } while (rest);
      out.set(bytes, at);
      return at + bytes.length;
    },
  });
  const big = w.text("q".repeat(200_000));
  assert.equal(w.x.to_buf(...big), 200_000);
  assert.equal(w.buffer(200_000), "q".repeat(200_000));
  assert.equal(w.x.prim_int(...big), 200_000);
  for (const s of ["x", "y".repeat(300)]) {
    const text = w.text(s);
    const back = w.x.prim_text(...text);
    assert.equal(w.read(back), s.toUpperCase());
    w.drop(back);
    w.drop(text);
  }
  assert.equal(Number(w.x.prim_text(w.ptr(16), w.ptr(0))[1]), 0);
  w.drop(big);
  w.done();
});

each("a panic reports and traps", ALL, (kind) => {
  const report = (run) => {
    const w = new World(kind);
    return w.trap(() => run(w));
  };
  assert.equal(
    report((w) => w.x.panic()),
    "it broke\n",
  );
  assert.equal(
    report((w) => w.x.panic_str(...w.text("why"))),
    "explicit-panic: why\n",
  );
  assert.equal(
    report((w) => w.x.panic_with(...w.text("category"), ...w.text("message"))),
    "category: message\n",
  );
  assert.equal(
    report((w) => w.x.panic_with(...w.text("category"), w.ptr(16), w.ptr(0))),
    "category\n",
  );
});

each("equality", ALL, (kind) => {
  const w = new World(kind);
  const a = w.text("a string of twenty by");
  const b = w.text("a string of twenty by");
  const c = w.text("a string of twenty bx");
  assert.equal(w.x.str_eq(...a, ...b), 1);
  assert.equal(w.x.str_eq(...a, ...a), 1);
  assert.equal(w.x.str_eq(...a, ...c), 0);
  assert.equal(w.x.str_eq(...a, a[0], w.ptr(3)), 0);
});

/** A repeatable stream of numbers below `n` (xorshift32). */
function random(seed) {
  let x = seed;
  return (n) => {
    x ^= x << 13;
    x ^= x >>> 17;
    x ^= x << 5;
    return (x >>> 0) % n;
  };
}

each("byte scans find what a byte loop finds", ALL, (kind) => {
  const w = new World(kind);
  const next = random(12345);
  const sets = {
    index_digits: [0x03ff_0000_0000_0000n, 0n, 0n, 0n],
    index_scattered: [
      0x1111_0000_0101_0401n,
      0x0400_1010_0200_0021n,
      0x8000_0000_0000_0001n,
      0x40n,
    ],
  };
  const has = (set, b) => (set[b >> 6] >> BigInt(b & 63)) & 1n;
  for (let round = 0; round < 3000; round++) {
    const len = next(70);
    const from = next(len + 3);
    const at = 2048 + next(16);
    // Mostly bytes in no set, so that a scan passes some vectors.
    const text = Uint8Array.from({ length: len }, () => (next(12) ? 0x62 + next(2) : next(256)));
    w.bytes.fill(0x30, 2000, 2200);
    w.put(at, text);
    const want = (hit) => {
      for (let i = from; i < len; i++) if (hit(i)) return i;
      return len;
    };
    const args = [w.ptr(at), w.ptr(len), w.ptr(from)];
    for (const [name, set] of Object.entries(sets)) {
      const expected = want((i) => has(set, text[i]));
      assert.equal(Number(w.x[name](...args)), expected, `${name} ${from} ${text}`);
      const words = set.map((x) => BigInt.asIntN(64, x));
      assert.equal(Number(w.x.index_set(...args, ...words)), expected, `index_set ${from} ${text}`);
    }
    const [a, b, gap] = [text[next(len || 1)] ?? 1, text[next(len || 1)] ?? 2, next(20)];
    assert.equal(Number(w.x.index(...args, a)), want((i) => text[i] === a));
    assert.equal(
      Number(w.x.index_pair(...args, a, b, w.ptr(gap))),
      want((i) => i + gap < len && text[i] === a && text[i + gap] === b),
      `index_pair ${from} ${a} ${b} ${gap} ${text}`,
    );
    const other = text.slice(0, next(4) ? len : next(len + 1));
    if (other.length && next(3)) other[next(other.length)] ^= 1 << next(8);
    w.put(3000, other);
    let same = 0;
    while (same < Math.min(len, other.length) && text[same] === other[same]) same++;
    assert.equal(
      Number(w.x.mismatch(w.ptr(at), w.ptr(len), w.ptr(3000), w.ptr(other.length))),
      same,
      `mismatch ${text} / ${other}`,
    );
  }
});

each("copies and fills of every small length", ALL, (kind) => {
  const w = new World(kind);
  const end = w.x.heap.buffer.byteLength;
  w.x.buffer.grow(1);
  for (let n = 0; n < 70; n++) {
    for (const shift of [-5, 0, 3, 40]) {
      const model = Uint8Array.from({ length: 256 }, (_, k) => (k * 7 + n) & 255);
      w.put(2048, model);
      w.x.copy(w.ptr(2048 + 64 + shift), w.ptr(2048 + 64), w.ptr(n));
      model.copyWithin(64 + shift, 64, 64 + n);
      assert.deepEqual(w.bytes.slice(2048, 2304), model, `copy ${n} by ${shift}`);
      w.x.fill(w.ptr(2048 + 9), 0x1a5, w.ptr(n));
      model.fill(0xa5, 9, 9 + n);
      assert.deepEqual(w.bytes.slice(2048, 2304), model, `fill ${n}`);
    }
    w.x.copy_out(5, w.ptr(2048), n);
    assert.deepEqual(new Uint8Array(w.x.buffer.buffer, 5, n), w.bytes.slice(2048, 2048 + n));
    if (n === 0) continue;
    // One byte past either end traps and writes nothing.
    const before = w.bytes.slice(end - 64);
    w.trap(() => w.x.copy(w.ptr(end - n + 1), w.ptr(2048), w.ptr(n)));
    w.trap(() => w.x.copy(w.ptr(2048), w.ptr(end - n + 1), w.ptr(n)));
    w.trap(() => w.x.fill(w.ptr(end - n + 1), 1, w.ptr(n)));
    w.trap(() => w.x.copy(w.ptr(-1), w.ptr(2048), w.ptr(n)));
    assert.deepEqual(w.bytes.slice(end - 64), before);
  }
});

/** A context's entries: its key, data and vtable. */
function entries(w, context) {
  const at = Number(context);
  if (at === 0) return [];
  const size = 8 + 2 * w.word;
  return Array.from({ length: w.view.getUint32(at + 4, true) }, (_, k) => {
    const entry = at + 16 + k * size;
    return [
      BigInt.asIntN(64, w.view.getBigInt64(entry, true)),
      w.load(entry + 8),
      w.load(entry + 8 + w.word),
    ];
  });
}

/** A context of `rows` before a copy of `rest`. */
function context(w, rows, rest = 0) {
  const made = w.x.ctx_new(rows.length, w.ptr(Number(rest)));
  rows.forEach(([key, data, vtable], k) => {
    const entry = Number(made) + 16 + k * (8 + 2 * w.word);
    w.view.setBigInt64(entry, key, true);
    w.store(entry + 8, data);
    w.store(entry + 8 + w.word, vtable);
  });
  return made;
}

each("contexts", ALL, (kind) => {
  const w = new World(kind);
  const held = Number(w.x.new(w.ptr(8), 0));
  const inner = context(w, [[3n, held, 512]]);
  const outer = context(w, [[-16n, 0, 544], [3n, 0, 600]], inner);
  assert.deepEqual(entries(w, outer), [[-16n, 0, 544], [3n, 0, 600], [3n, held, 512]]);
  assert.equal(w.count(held), 2);
  const found = Number(w.x.ctx_find(outer, 3n));
  assert.equal(w.load(found + 24 + w.word), 600);
  w.trap(() => w.x.ctx_find(outer, 4n));
  w.trap(() => w.x.ctx_find(w.ptr(0), 3n));
  w.x.release_ref(inner);
  assert.equal(w.count(held), 1);
  w.x.release_ref(outer);
  w.done();
});

each("a row adapter builds the context its code asks for", ALL, (kind) => {
  const calls = [];
  const w = new World(kind, {
    row_target: (env, x, ctx) => (calls.push([Number(env), x, entries(w, ctx)]), x + 1n),
  });
  const object = Number(w.x.new(w.ptr(8), 0));
  // The adapter's own object, then the closure it wraps, whose code is in
  // slot 1.
  const inner = 128;
  const env = 160;
  w.view.setUint32(inner, 1, true);
  w.store(env + w.word, inner);
  // Key 3's vtable holds its supertrait's at 4.
  w.view.setUint32(516, 700, true);
  const given = context(w, [
    [5n, object, 544],
    [3n, object, 512],
    [3n, 0, 900],
    [-16n, 0, 800],
    [42n, object, 60],
  ]);
  w.retain(object);
  w.retain(object);
  const before = w.count(object);
  const wanted = [
    [7n, object, 700],
    [3n, object, 512],
    [9n, 0, 800],
    [5n, object, 544],
  ];
  assert.equal(w.x.adapt(w.ptr(env), 10n, given), 11n);
  assert.equal(w.x.adapt_closed(w.ptr(env), 20n, given), 21n);
  assert.deepEqual(calls, [
    [inner, 10n, [...wanted, ...entries(w, given)]],
    [inner, 20n, wanted],
  ]);
  assert.equal(w.count(object), before);
  const short = context(w, [[5n, 0, 1]]);
  w.trap(() => w.x.adapt(w.ptr(env), 1n, short));
});

each("a root's own providers are not foreign to a step", ALL, (kind) => {
  const w = new World(kind, {
    wrap: () => [w.x.new(w.ptr(8), 0), w.ptr(544)],
    main: (d0, v0, d1, v1, ctx) => {
      const own = entries(w, ctx);
      assert.deepEqual([d0, v0, v1].map(Number), [0, 512, 544]);
      assert.equal(w.count(Number(d1)), 1);
      assert.deepEqual(own.map(([key, , vtable]) => [key, vtable]), [
        [3n, 512],
        [7n, 700],
        [5n, 544],
        [8n, 720],
      ]);
      assert.equal(own[2][1], own[3][1]);
      assert.equal(w.count(own[2][1]), 2);
      const ask = (c) => w.read(w.x.step_foreign(c));
      assert.equal(ask(ctx), "");
      assert.equal(ask(w.ptr(0)), "");
      const over = context(w, [[3n, 0, 640]], ctx);
      assert.equal(ask(over), "Three");
      // An entry that another shadows does not count.
      const back = context(w, [own[0]], over);
      w.retain(own[0][1]);
      assert.equal(ask(back), "");
      const unknown = context(w, [[42n, 0, 640]]);
      assert.equal(ask(unknown), "a key of its row");
      for (const c of [over, back, unknown]) w.x.release_ref(c);
      w.log.push("main");
    },
  });
  w.view.setUint32(516, 700, true);
  w.view.setUint32(544, 720, true);
  const collected = kind === "acyclic" ? [] : ["collect"];
  assert.equal(w.x.poll(0), 0);
  assert.deepEqual(w.log.splice(0), ["main", "init"]);
  assert.equal(w.x.collect_poll(0), 0);
  assert.deepEqual(w.log.splice(0).map((x) => (Array.isArray(x) ? x[0] : x)), ["main", "init", ...collected]);
  assert.equal(w.x.checked_poll(0), 0);
  assert.deepEqual(w.log.map((x) => (Array.isArray(x) ? x[0] : x)), ["main", "init", ...collected, "audit"]);
  assert.equal(w.x.Forbid.value, 0);
  w.done();
});

each("a test program runs one case of many", ALL, (kind) => {
  const w = new World(kind);
  for (const k of [0, 1, 255, 256, 299]) {
    assert.equal(w.x.test_poll(k, 0), 0);
    w.x.test_init(k);
    assert.deepEqual(w.log.filter((x) => typeof x === "string" && x.startsWith("case")), [`case${k}`, `case${k}`]);
    w.log.length = 0;
  }
  // Of 300 cases in parts of 256, the second part ends at 299.
  for (const k of [300, 512, -1]) {
    w.trap(() => w.x.test_poll(k, 0));
    w.trap(() => w.x.test_init(k));
  }
});

each("a group's units and their dependencies start once, in order", ALL, (kind) => {
  const w = new World(kind);
  // Two groups' units, then the units' dependencies: 4 on 2, 2 on 0, 3 on 1.
  const groups = [[4], [3, 4]];
  const units = [[], [], [0], [1], [2]];
  const offsets = [];
  const targets = [];
  const base = groups.length + 1 + units.length + 1;
  for (const list of [groups, units]) {
    for (const one of list) {
      offsets.push(base + targets.length);
      targets.push(...one);
    }
    offsets.push(base + targets.length);
  }
  [...offsets, ...targets].forEach((x, k) => w.view.setUint32(256 + 4 * k, x, true));
  w.bytes.fill(0, 448, 456);
  w.x.test_init_walk(0);
  assert.deepEqual(w.log.splice(0), ["case0", "case2", "case4"]);
  w.x.test_init_walk(1);
  assert.deepEqual(w.log.splice(0), ["case1", "case3"]);
  w.x.test_init_walk(1);
  assert.deepEqual(w.log, []);
});

each("a teardown releases each binding once", ALL, (kind) => {
  const w = new World(kind);
  const globals = Object.keys(w.x).filter((name) => /torage/.test(name));
  assert.equal(globals.length, 3);
  const [at, n] = w.text("bound");
  const [first, second, number] = globals.sort();
  w.x[first].value = at;
  w.x[second].value = n;
  w.x[number].value = 99;
  w.x.teardown();
  w.done();
  assert.deepEqual([first, second, number].map((g) => Number(w.x[g].value)), [0, 0, 7]);
  w.x.teardown();
});

each("small entries", ALL, (kind) => {
  const w = new World(kind);
  w.x.init();
  assert.deepEqual(w.log.splice(0), ["init", "case0"]);
  assert.equal(w.x.can_cancel(), kind === "threads" ? 1 : 0);
  w.x.cancellation_root();
  w.x.opaque_ref(w.ptr(40));
  assert.deepEqual(w.log.splice(0), [["opaque", 40]]);
  w.view.setInt32(80, 12, true);
  w.x.handle_release(w.ptr(80));
  assert.deepEqual(w.log.splice(0), [["handle", 12]]);
  w.x.forbid_check();
  w.x.Forbid.value = 1;
  assert.match(w.trap(() => w.x.forbid_check()), /suspension-forbidden-context/);
  w.x.reset();
  w.x.forbid_check();
  assert.equal(w.x.path_is_windows(), 1);
  assert.equal(w.x.path_is_windows(), 1);
  assert.deepEqual(w.log, ["dialect"]);
  const seeds = new Set(Array.from({ length: 100 }, () => w.x.map_seed()));
  assert.equal(seeds.size, 100);
  assert.deepEqual([...seeds][0], new World(kind).x.map_seed());
  w.trap(() => w.x.dyn_trap(w.ptr(0)));
});

each("a type's descriptor holds its key and its name", ALL, (kind) => {
  const w = new World(kind);
  const at = Number(w.x.type_id());
  const string = (k) => w.read([w.load(at + 2 * k * w.word), w.load(at + (2 * k + 1) * w.word)]);
  assert.deepEqual([string(0), string(1)], ["app.Point", "Point"]);
  assert.equal(Number(w.x.runtime_type(w.ptr(9))), at);
});

each("a slot gives its target the counts it owns", ALL, (kind) => {
  const w = new World(kind, {
    // Owns its receiver and the text, and gives the text back borrowed.
    slot_target: (data, n, vtable, x, at, len) => {
      assert.deepEqual([w.read([data, n]), Number(vtable), x], ["self", 544, 8n]);
      assert.equal(w.count(Number(data)), 2);
      assert.equal(w.count(Number(at)), 2);
      w.release(Number(data));
      w.release(Number(at));
      return [at, len];
    },
    read_target: (at, n, x) => {
      assert.equal(w.count(Number(at)), 2);
      return x + BigInt(w.read([at, n]).length);
    },
  });
  const self = w.text("self");
  w.store(64, Number(self[0]));
  w.store(64 + w.word, Number(self[1]));
  const text = w.text("argument");
  const back = w.x.slot(w.ptr(64), 8n, ...text);
  assert.equal(w.read(back), "argument");
  assert.equal(w.count(Number(self[0])), 1);
  assert.equal(w.count(Number(text[0])), 2);
  assert.equal(w.x.read(w.ptr(64), 5n), 9n);
  assert.equal(w.count(Number(self[0])), 1);
  for (const one of [self, text, back]) w.drop(one);
  w.done();
});

each("a thread runs its closure, frees its tables and leaves by exit", ALL, (kind) => {
  const bodies = [];
  const w = new World(kind, {
    thread_body: (env, block, context) => bodies.push([env, block, context].map(Number)),
  });
  // The block: the frames' top and limit, the closures of `run` and `exit`,
  // the state. Both closures' code is in slot 2.
  const block = 900;
  const [run, exit] = [960, 968];
  w.view.setUint32(run, 2, true);
  w.view.setUint32(exit, 2, true);
  [70000, 60000, run, exit].forEach((x, k) => w.store(block + k * w.word, x));
  w.x.WakeTab.value = w.ptr(w.alloc(64));
  w.x.WakeCap.value = 8;
  w.x.thread(w.ptr(block), 0);
  assert.deepEqual(bodies, [
    [run, block, 0],
    [exit, block, 0],
  ]);
  assert.deepEqual([w.x.Stack.value, w.x.StackLimit.value].map(Number), [70000, 60000]);
  assert.deepEqual([w.x.WakeTab.value, w.x.WakeCap.value].map(Number), [0, 0]);
  w.done();
  // A stop sets the state's two low bits and runs nothing.
  w.view.setUint32(block + 4 * w.word, 4, true);
  w.x.thread(w.ptr(block), 2);
  assert.equal(w.view.getUint32(block + 4 * w.word, true), 7);
  assert.equal(bodies.length, 2);
});
