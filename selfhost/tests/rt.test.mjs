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
    const pointer = (item) => this.ptr(item);
    const std = {
      alloc: (count) => pointer(this.alloc(Number(count))),
      free: (rhs) => this.free(Number(rhs)),
      raw_free: (rhs) => this.free(Number(rhs)),
      retain: (lhs) => this.retain(Number(lhs)),
      retain_known: (lhs) => this.retain(Number(lhs)),
      release: (lhs) => pointer(this.release(Number(lhs))),
      release_known: (lhs) => pointer(this.release(Number(lhs))),
      cycle_release: (lhs) =>
        pointer(this.x.Tracing.value && this.std.visit(lhs) ? 0 : this.release(Number(lhs))),
      block_of: (lhs) => pointer(this.blockOf(Number(lhs))),
      block_bytes: (rhs) => pointer(this.live.get(Number(rhs))),
      collect: (...hooks) => this.log.push(["collect", ...hooks.map(Number)]),
      adopt_deferred: () => pointer(0),
      due: () => 0,
      opaque: (lhs) => this.log.push(["opaque", Number(lhs)]),
      visit: () => 0,
      small_metadata: () => pointer(TABLE),
      small_alloc: (count) => pointer(this.alloc(Number(count))),
      audit: () => this.log.push("audit"),
      observe_unique: (count) => count,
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
          stderr: (count) => this.stderr.push(this.buffer(count)),
          hash_seed: () => 77n,
          path_is_windows: () => (this.log.push("dialect"), 1),
        })[name],
      "hd:prim": (name) => given[name] ?? (() => 0),
      "app/handles": () => (handle) => this.log.push(["handle", handle]),
    };
    const imports = {};
    for (const { module, name } of WebAssembly.Module.imports(modules.get(kind))) {
      (imports[module] ??= {})[name] = names[module](name);
    }
    const { exports } = new WebAssembly.Instance(modules.get(kind), imports);
    // The probe names a global as its listing does.
    this.x = Object.fromEntries(
      Object.entries(exports).map(([name, item]) => [name.replace("Global.", ""), item]),
    );
    this.x.heap.grow(this.ptr(64));
  }

  ptr(item) {
    return this.wide ? BigInt(item) : item;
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
    if (short > 0) {
      this.x.heap.grow(this.ptr(Math.ceil(short / 65536) + 64));
    }
    this.bytes.fill(0xdd, at, at + bytes);
    this.live.set(at, bytes);
    for (let k = at; k < at + bytes; k += 16) {
      this.granules.set(k / 16, at);
    }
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
      for (let next, rhs = this.view.getUint32(list, true); rhs; rhs = next) {
        next = this.view.getUint32(rhs, true);
        this.free(rhs);
      }
      this.view.setUint32(list, 0, true);
    }
    return this.live.size;
  }

  blockOf(address) {
    const block = this.granules.get(Math.floor(address / 16));
    if (block === undefined) {
      return 0;
    }
    assert(this.live.has(block), `${address} is in lhs freed block`);
    return block;
  }

  count(address) {
    return this.view.getInt32(this.blockOf(address), true);
  }

  retain(address) {
    const block = this.blockOf(address);
    if (block) {
      this.view.setInt32(block, this.count(block) + 1, true);
    }
  }

  release(address) {
    const block = this.blockOf(address);
    if (!block) {
      return 0;
    }
    const count = this.count(block);
    assert(count > 0, `released ${address}, whose count is ${count}`);
    if (count === 1) {
      return block;
    }
    this.view.setInt32(block, count - 1, true);
    if (this.view.getUint32(block + 4, true) & CYCLIC) {
      this.candidates.add(block);
    }
    return 0;
  }

  load(at) {
    return this.wide ? Number(this.view.getBigUint64(at, true)) : this.view.getUint32(at, true);
  }

  store(at, item) {
    if (this.wide) {
      this.view.setBigUint64(at, BigInt(item), true);
    } else {
      this.view.setUint32(at, item, true);
    }
  }

  buffer(count) {
    return decoder.decode(new Uint8Array(this.x.buffer.buffer, 0, count));
  }

  /** A counted string: its address and length as the module takes them. */
  text(body) {
    const bytes = encoder.encode(body);
    const at = Number(this.x.str(this.ptr(bytes.length)));
    this.bytes.set(bytes, at);
    return [this.ptr(at), this.ptr(bytes.length)];
  }

  read([at, count]) {
    return decoder.decode(this.bytes.slice(Number(at), Number(at) + Number(count)));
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
  for (const kind of kinds) {
    test(`${name} (${kind})`, () => run(kind));
  }
}

each("validates", ALL, (kind) => {
  const names = WebAssembly.Module.exports(modules.get(kind)).map((entry) => entry.name);
  assert(names.includes("release_ref"));
});

each("an object has a count of 1 and its descriptor", ALL, (kind) => {
  const world = new World(kind);
  const made = [world.x.new(world.ptr(24), 0)];
  if (!world.wide) {
    made.push(world.x.new_24(24, 0), world.x.new_large(4000, 0));
  }
  for (const at of made) {
    assert.equal(world.count(Number(at)), 1);
    world.x.retain_ref(at);
    world.x.retain_any(at);
    assert.equal(world.count(Number(at)), 3);
    world.x.release_known_ref(at);
    world.x.release_ref(at);
    assert.equal(world.count(Number(at)), 1);
    world.x.release_ref(at);
  }
  world.x.release_ref(world.ptr(0));
  world.x.release_known_ref(world.ptr(0));
  world.done();
});

each("a request past the address space panics", ["wasm32", "checked"], (kind) => {
  const world = new World(kind);
  assert.match(
    world.trap(() => world.x.new(-4, 0)),
    /heap-exhausted: an object does not fit the heap/,
  );
});

each("the bump allocator grows its own pages", ["wasm32", "wasm64"], (kind) => {
  const world = new World(kind);
  const lhs = Number(world.x.rt_alloc(world.ptr(13)));
  const rhs = Number(world.x.rt_alloc(world.ptr(70000)));
  const third = Number(world.x.rt_alloc(world.ptr(8)));
  assert.equal(rhs % 65536, 0);
  assert.equal(third, rhs + 70000);
  assert.equal(lhs % 8, 0);
  assert(third + 8 <= world.x.heap.buffer.byteLength);
});

each("the inline class path keeps std's page tables", ["wasm32", "acyclic", "threads"], (kind) => {
  const table = 4096;
  const page = 65536;
  const world = new World(kind, {
    small_metadata: () => table,
    small_alloc: (bytes, cls) => (world.log.push([bytes, cls]), page + 65536 - 32),
    free: (rhs) => world.log.push(["free", rhs]),
  });
  const head = (cls) => table + 4 * cls;
  world.bytes.fill(0, table, table + 2048);
  world.bytes.fill(0, page, page + 65536);
  for (const at of [page + 16, page + 48]) {
    world.live.set(at, 32);
    for (const k of [at, at + 16]) {
      world.granules.set(k / 16, at);
    }
  }
  // Class 2 is 32 bytes: a payload of 24 and its header. In a program with
  // threads a cycle-capable object has a word more, so class 3.
  world.view.setUint32(head(2), page, true);
  world.view.setUint16(page + 14, 1, true);
  const lhs = world.x.new_24(24, 0) - HEADER;
  const rhs = world.x.new_24(24, 0) - HEADER;
  assert.deepEqual([lhs, rhs], [page + 16, page + 48]);
  assert.equal(world.view.getUint16(page + 12, true), 2);
  assert.equal(world.view.getUint16(page + 14, true), 5);
  // A freed block goes to the class's list, which the next takes from.
  world.x.release_ref(lhs + HEADER);
  assert.equal(world.view.getUint32(table + 640 + 8, true), lhs);
  world.x.free_class(rhs);
  assert.equal(world.x.new_24(24, 0) - HEADER, rhs);
  assert.equal(world.x.new_24(24, 0) - HEADER, lhs);
  assert.equal(world.view.getUint32(table + 640 + 8, true), 0);
  assert.equal(world.view.getUint16(page + 12, true), 2);
  // The page's last slot is std's.
  world.view.setUint16(page + 14, (65536 - 32) / 16, true);
  world.x.new_24(24, 0);
  assert.deepEqual(world.log, [[32, 2]]);
});

/** A node: the next one and a text, released by the glue in slot 0. */
function node(world, next, text, flags = 0) {
  const at = Number(world.x.new(world.ptr(3 * world.word), 1 + flags));
  world.store(at, Number(next));
  world.store(at + world.word, Number(text[0]));
  world.store(at + 2 * world.word, Number(text[1]));
  return world.ptr(at);
}

each("a long chain is freed without native recursion", ALL, (kind) => {
  const world = new World(kind);
  const text = world.text("shared");
  let head = 0;
  for (let k = 0; k < 200_000; k++) {
    world.retain(Number(text[0]));
    head = node(world, head, text, k % 2 ? CYCLIC : 0);
  }
  world.x.retain_node(head);
  assert.equal(world.count(Number(text[0])), 200_002);
  world.release(Number(text[0]));
  world.release(world.load(Number(head)));
  world.x.release_ref(head);
  assert.equal(world.count(Number(text[0])), 1);
  assert.equal(world.settle(), 1);
  assert.equal(world.x.Releasing.value, 0);
  world.drop(text);
  world.done();
});

each(
  "the collector's hooks run an object's glue",
  ["wasm32", "wasm64", "threads", "checked"],
  (kind) => {
    const seen = [];
    const world = new World(kind, { visit: (lhs) => (seen.push(Number(lhs)), 1) });
    const text = world.text("held");
    const inner = node(world, 0, world.text("inner"));
    const outer = node(world, inner, text, CYCLIC);
    world.x.collect_all();
    const [, ...objects] = world.log.at(-1);
    const [trace, release, free] = objects.map((object) =>
      world.x.table.get(world.view.getUint32(object, true)),
    );
    const zero = world.ptr(0);
    trace(zero, world.ptr(Number(outer) - HEADER), zero);
    // Tracing hands over each reference and changes no count.
    assert.deepEqual(new Set(seen), new Set([Number(inner), Number(text[0])]));
    assert.equal(world.count(Number(inner)), 1);
    release(zero, inner, zero);
    release(zero, text[0], zero);
    free(zero, world.ptr(Number(outer) - HEADER), zero);
    world.done();
  },
);

each("lists count their elements", ALL, (kind) => {
  const world = new World(kind);
  const list = Number(world.x.texts(3));
  assert(world.view.getUint32(list, true) >= 3);
  assert.equal(world.view.getUint32(list + 4, true), 0);
  const texts = ["a", "bc", "def"].map((body) => world.text(body));
  texts.forEach(([at, count], k) => {
    world.store(list + 16 + 2 * k * world.word, Number(at));
    world.store(list + 16 + (2 * k + 1) * world.word, Number(count));
  });
  world.view.setUint32(list + 4, 3, true);
  world.x.copy_texts(world.ptr(list + 16), 3);
  for (const [at] of texts) {
    assert.equal(world.count(Number(at)), 2);
  }
  world.drop(texts[1]);
  world.x.release_ref(world.ptr(list));
  assert.equal(world.settle(), 2);
  world.drop(texts[0]);
  world.drop(texts[2]);

  const nodes = Number(world.x.nodes(2));
  world.store(nodes + 16, Number(node(world, 0, world.text("x"))));
  world.store(nodes + 16 + world.word, 0);
  world.view.setUint32(nodes + 4, 2, true);
  world.x.release_ref(world.ptr(nodes));
  world.x.release_ref(world.x.ints(0));
  world.done();
  assert.match(
    world.trap(() => world.x.texts(-1)),
    /a list does not fit the heap/,
  );
});

each("a spilled value's hook runs in a frame", ALL, (kind) => {
  const seen = [];
  const world = new World(kind, {
    hook: (at) => {
      at = Number(at);
      seen.push(world.load(at), world.load(at + world.word), world.view.getBigInt64(at - 8, true));
    },
  });
  world.x.Stack.value = world.ptr(8192);
  world.x.StackLimit.value = world.ptr(8100);
  world.x.release_spilled(world.ptr(5), world.ptr(6));
  assert.deepEqual(seen, [5, 6, 0n]);
  assert.equal(Number(world.x.Stack.value), 8192);
  world.x.StackLimit.value = world.ptr(8190);
  assert.match(
    world.trap(() => world.x.release_spilled(world.ptr(5), world.ptr(6))),
    /stack-exhausted/,
  );
});

each("append grows in place, or moves to twice the room", ALL, (kind) => {
  const world = new World(kind);
  let body = world.text("ab");
  const first = body[0];
  const right = world.text("cdefg");
  body = world.x.append(...body, ...right);
  assert.equal(body[0], first);
  assert.equal(world.read(body), "abcdefg");
  // Another owner: the bytes move and the first keeps its own.
  world.retain(Number(body[0]));
  const old = body;
  body = world.x.append(...body, ...right);
  assert.notEqual(body[0], old[0]);
  assert.equal(world.read(body), "abcdefgcdefg");
  assert.equal(world.read(old), "abcdefg");
  assert.equal(world.count(Number(old[0])), 1);
  assert.deepEqual(world.x.append(...body, world.ptr(16), world.ptr(0)), body);
  // A static left side is copied; one past its room moves.
  const fixed = [world.put(64, encoder.encode("st")), world.ptr(2)];
  const joined = world.x.append(...fixed, ...right);
  assert.equal(world.read(joined), "stcdefg");
  const long = world.text("z".repeat(500));
  body = world.x.append(...body, ...long);
  assert.equal(world.read(body), "abcdefgcdefg" + "z".repeat(500));
  for (const one of [body, old, right, joined, long]) {
    world.drop(one);
  }
  world.done();
});

each("digits", ALL, (kind) => {
  const world = new World(kind);
  const show = (name, value) => {
    const [offset, count] = world.x[name](value, world.ptr(64));
    return world.read([64 + Number(offset), count]);
  };
  for (const num of [0n, 7n, -7n, 10n, 1234567890123n, 2n ** 63n - 1n, -(2n ** 63n)]) {
    assert.equal(show("fmt_i64", num), String(num));
  }
  for (const num of [0n, 99n, 2n ** 64n - 1n]) {
    assert.equal(show("fmt_u64", BigInt.asIntN(64, num)), String(num));
  }
});

each("texts cross in a buffer that grows", ALL, (kind) => {
  const world = new World(kind, {
    count: (count) => count,
    echo: (count) => {
      const body = world.buffer(count);
      const out = new Uint8Array(world.x.buffer.buffer);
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
  const big = world.text("q".repeat(200_000));
  assert.equal(world.x.to_buf(...big), 200_000);
  assert.equal(world.buffer(200_000), "q".repeat(200_000));
  assert.equal(world.x.prim_int(...big), 200_000);
  for (const body of ["x", "y".repeat(300)]) {
    const text = world.text(body);
    const back = world.x.prim_text(...text);
    assert.equal(world.read(back), body.toUpperCase());
    world.drop(back);
    world.drop(text);
  }
  assert.equal(Number(world.x.prim_text(world.ptr(16), world.ptr(0))[1]), 0);
  world.drop(big);
  world.done();
});

each("a panic reports and traps", ALL, (kind) => {
  const report = (run) => {
    const world = new World(kind);
    return world.trap(() => run(world));
  };
  assert.equal(
    report((world) => world.x.panic()),
    "it broke\n",
  );
  assert.equal(
    report((world) => world.x.panic_str(...world.text("why"))),
    "explicit-panic: why\n",
  );
  assert.equal(
    report((world) => world.x.panic_with(...world.text("category"), ...world.text("message"))),
    "category: message\n",
  );
  assert.equal(
    report((world) => world.x.panic_with(...world.text("category"), world.ptr(16), world.ptr(0))),
    "category\n",
  );
});

each("equality", ALL, (kind) => {
  const world = new World(kind);
  const lhs = world.text("a string of twenty by");
  const rhs = world.text("a string of twenty by");
  const third = world.text("a string of twenty bx");
  assert.equal(world.x.str_eq(...lhs, ...rhs), 1);
  assert.equal(world.x.str_eq(...lhs, ...lhs), 1);
  assert.equal(world.x.str_eq(...lhs, ...third), 0);
  assert.equal(world.x.str_eq(...lhs, lhs[0], world.ptr(3)), 0);
});

/** A repeatable stream of numbers below `count` (xorshift32). */
function random(seed) {
  let item = seed;
  return (count) => {
    item ^= item << 13;
    item ^= item >>> 17;
    item ^= item << 5;
    return (item >>> 0) % count;
  };
}

each("byte scans find what a byte loop finds", ALL, (kind) => {
  const world = new World(kind);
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
  const has = (set, rhs) => (set[rhs >> 6] >> BigInt(rhs & 63)) & 1n;
  for (let round = 0; round < 3000; round++) {
    const len = next(70);
    const from = next(len + 3);
    const at = 2048 + next(16);
    // Mostly bytes in no set, so that a scan passes some vectors.
    const text = Uint8Array.from({ length: len }, () => (next(12) ? 0x62 + next(2) : next(256)));
    world.bytes.fill(0x30, 2000, 2200);
    world.put(at, text);
    const want = (hit) => {
      for (let i = from; i < len; i++) {
        if (hit(i)) {
          return i;
        }
      }
      return len;
    };
    const args = [world.ptr(at), world.ptr(len), world.ptr(from)];
    for (const [name, set] of Object.entries(sets)) {
      const expected = want((i) => has(set, text[i]));
      assert.equal(Number(world.x[name](...args)), expected, `${name} ${from} ${text}`);
      const words = set.map((item) => BigInt.asIntN(64, item));
      assert.equal(
        Number(world.x.index_set(...args, ...words)),
        expected,
        `index_set ${from} ${text}`,
      );
    }
    const [lhs, rhs, gap] = [text[next(len || 1)] ?? 1, text[next(len || 1)] ?? 2, next(20)];
    assert.equal(
      Number(world.x.index(...args, lhs)),
      want((i) => text[i] === lhs),
    );
    assert.equal(
      Number(world.x.index_pair(...args, lhs, rhs, world.ptr(gap))),
      want((i) => i + gap < len && text[i] === lhs && text[i + gap] === rhs),
      `index_pair ${from} ${lhs} ${rhs} ${gap} ${text}`,
    );
    const other = text.slice(0, next(4) ? len : next(len + 1));
    if (other.length && next(3)) {
      other[next(other.length)] ^= 1 << next(8);
    }
    world.put(3000, other);
    let same = 0;
    while (same < Math.min(len, other.length) && text[same] === other[same]) {
      same++;
    }
    assert.equal(
      Number(
        world.x.mismatch(world.ptr(at), world.ptr(len), world.ptr(3000), world.ptr(other.length)),
      ),
      same,
      `mismatch ${text} / ${other}`,
    );
  }
});

each("copies and fills of every small length", ALL, (kind) => {
  const world = new World(kind);
  const end = world.x.heap.buffer.byteLength;
  world.x.buffer.grow(1);
  for (let count = 0; count < 70; count++) {
    for (const shift of [-5, 0, 3, 40]) {
      const model = Uint8Array.from({ length: 256 }, (_, k) => (k * 7 + count) & 255);
      world.put(2048, model);
      world.x.copy(world.ptr(2048 + 64 + shift), world.ptr(2048 + 64), world.ptr(count));
      model.copyWithin(64 + shift, 64, 64 + count);
      assert.deepEqual(world.bytes.slice(2048, 2304), model, `copy ${count} by ${shift}`);
      world.x.fill(world.ptr(2048 + 9), 0x1a5, world.ptr(count));
      model.fill(0xa5, 9, 9 + count);
      assert.deepEqual(world.bytes.slice(2048, 2304), model, `fill ${count}`);
    }
    world.x.copy_out(5, world.ptr(2048), count);
    assert.deepEqual(
      new Uint8Array(world.x.buffer.buffer, 5, count),
      world.bytes.slice(2048, 2048 + count),
    );
    if (count === 0) {
      continue;
    }
    // One byte past either end traps and writes nothing.
    const before = world.bytes.slice(end - 64);
    world.trap(() => world.x.copy(world.ptr(end - count + 1), world.ptr(2048), world.ptr(count)));
    world.trap(() => world.x.copy(world.ptr(2048), world.ptr(end - count + 1), world.ptr(count)));
    world.trap(() => world.x.fill(world.ptr(end - count + 1), 1, world.ptr(count)));
    world.trap(() => world.x.copy(world.ptr(-1), world.ptr(2048), world.ptr(count)));
    assert.deepEqual(world.bytes.slice(end - 64), before);
  }
});

/** A context's entries: its key, data and vtable. */
function entries(world, context) {
  const at = Number(context);
  if (at === 0) {
    return [];
  }
  const size = 8 + 2 * world.word;
  return Array.from({ length: world.view.getUint32(at + 4, true) }, (_, k) => {
    const entry = at + 16 + k * size;
    return [
      BigInt.asIntN(64, world.view.getBigInt64(entry, true)),
      world.load(entry + 8),
      world.load(entry + 8 + world.word),
    ];
  });
}

/** A context of `rows` before a copy of `rest`. */
function context(world, rows, rest = 0) {
  const made = world.x.ctx_new(rows.length, world.ptr(Number(rest)));
  rows.forEach(([key, data, vtable], k) => {
    const entry = Number(made) + 16 + k * (8 + 2 * world.word);
    world.view.setBigInt64(entry, key, true);
    world.store(entry + 8, data);
    world.store(entry + 8 + world.word, vtable);
  });
  return made;
}

each("contexts", ALL, (kind) => {
  const world = new World(kind);
  const held = Number(world.x.new(world.ptr(8), 0));
  const inner = context(world, [[3n, held, 512]]);
  const outer = context(
    world,
    [
      [-16n, 0, 544],
      [3n, 0, 600],
    ],
    inner,
  );
  assert.deepEqual(entries(world, outer), [
    [-16n, 0, 544],
    [3n, 0, 600],
    [3n, held, 512],
  ]);
  assert.equal(world.count(held), 2);
  const found = Number(world.x.ctx_find(outer, 3n));
  assert.equal(world.load(found + 24 + world.word), 600);
  world.trap(() => world.x.ctx_find(outer, 4n));
  world.trap(() => world.x.ctx_find(world.ptr(0), 3n));
  world.x.release_ref(inner);
  assert.equal(world.count(held), 1);
  world.x.release_ref(outer);
  world.done();
});

each("a row adapter builds the context its code asks for", ALL, (kind) => {
  const calls = [];
  const world = new World(kind, {
    row_target: (env, item, ctx) => (
      calls.push([Number(env), item, entries(world, ctx)]),
      item + 1n
    ),
  });
  const object = Number(world.x.new(world.ptr(8), 0));
  // The adapter's own object, then the closure it wraps, whose code is in
  // slot 1.
  const inner = 128;
  const env = 160;
  world.view.setUint32(inner, 1, true);
  world.store(env + world.word, inner);
  // Key 3's vtable holds its supertrait's at 4.
  world.view.setUint32(516, 700, true);
  const given = context(world, [
    [5n, object, 544],
    [3n, object, 512],
    [3n, 0, 900],
    [-16n, 0, 800],
    [42n, object, 60],
  ]);
  world.retain(object);
  world.retain(object);
  const before = world.count(object);
  const wanted = [
    [7n, object, 700],
    [3n, object, 512],
    [9n, 0, 800],
    [5n, object, 544],
  ];
  assert.equal(world.x.adapt(world.ptr(env), 10n, given), 11n);
  assert.equal(world.x.adapt_closed(world.ptr(env), 20n, given), 21n);
  assert.deepEqual(calls, [
    [inner, 10n, [...wanted, ...entries(world, given)]],
    [inner, 20n, wanted],
  ]);
  assert.equal(world.count(object), before);
  const short = context(world, [[5n, 0, 1]]);
  world.trap(() => world.x.adapt(world.ptr(env), 1n, short));
});

each("a root's own providers are not foreign to a step", ALL, (kind) => {
  const world = new World(kind, {
    wrap: () => [world.x.new(world.ptr(8), 0), world.ptr(544)],
    main: (...given) => {
      const [d0, v0, d1, v1, ctx] = given;
      const own = entries(world, ctx);
      assert.deepEqual([d0, v0, v1].map(Number), [0, 512, 544]);
      assert.equal(world.count(Number(d1)), 1);
      assert.deepEqual(
        own.map(([key, , vtable]) => [key, vtable]),
        [
          [3n, 512],
          [7n, 700],
          [5n, 544],
          [8n, 720],
        ],
      );
      assert.equal(own[2][1], own[3][1]);
      assert.equal(world.count(own[2][1]), 2);
      const ask = (third) => world.read(world.x.step_foreign(third));
      assert.equal(ask(ctx), "");
      assert.equal(ask(world.ptr(0)), "");
      const over = context(world, [[3n, 0, 640]], ctx);
      assert.equal(ask(over), "Three");
      // An entry that another shadows does not count.
      const back = context(world, [own[0]], over);
      world.retain(own[0][1]);
      assert.equal(ask(back), "");
      const unknown = context(world, [[42n, 0, 640]]);
      assert.equal(ask(unknown), "a key of its row");
      for (const third of [over, back, unknown]) {
        world.x.release_ref(third);
      }
      world.log.push("main");
    },
  });
  world.view.setUint32(516, 700, true);
  world.view.setUint32(544, 720, true);
  const collected = kind === "acyclic" ? [] : ["collect"];
  assert.equal(world.x.poll(0), 0);
  assert.deepEqual(world.log.splice(0), ["main", "init"]);
  assert.equal(world.x.collect_poll(0), 0);
  assert.deepEqual(
    world.log.splice(0).map((item) => (Array.isArray(item) ? item[0] : item)),
    ["main", "init", ...collected],
  );
  assert.equal(world.x.checked_poll(0), 0);
  assert.deepEqual(
    world.log.map((item) => (Array.isArray(item) ? item[0] : item)),
    ["main", "init", ...collected, "audit"],
  );
  assert.equal(world.x.Forbid.value, 0);
  world.done();
});

each("a test program runs one case of many", ALL, (kind) => {
  const world = new World(kind);
  for (const k of [0, 1, 255, 256, 299]) {
    assert.equal(world.x.test_poll(k, 0), 0);
    world.x.test_init(k);
    assert.deepEqual(
      world.log.filter((item) => typeof item === "string" && item.startsWith("case")),
      [`case${k}`, `case${k}`],
    );
    world.log.length = 0;
  }
  // Of 300 cases in parts of 256, the second part ends at 299.
  for (const k of [300, 512, -1]) {
    world.trap(() => world.x.test_poll(k, 0));
    world.trap(() => world.x.test_init(k));
  }
});

each("a group's units and their dependencies start once, in order", ALL, (kind) => {
  const world = new World(kind);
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
  [...offsets, ...targets].forEach((item, k) => world.view.setUint32(256 + 4 * k, item, true));
  world.bytes.fill(0, 448, 456);
  world.x.test_init_walk(0);
  assert.deepEqual(world.log.splice(0), ["case0", "case2", "case4"]);
  world.x.test_init_walk(1);
  assert.deepEqual(world.log.splice(0), ["case1", "case3"]);
  world.x.test_init_walk(1);
  assert.deepEqual(world.log, []);
});

each("a teardown releases each binding once", ALL, (kind) => {
  const world = new World(kind);
  const globals = Object.keys(world.x).filter((name) => /torage/.test(name));
  assert.equal(globals.length, 3);
  const [at, count] = world.text("bound");
  const [first, second, number] = globals.sort();
  world.x[first].value = at;
  world.x[second].value = count;
  world.x[number].value = 99;
  world.x.teardown();
  world.done();
  assert.deepEqual(
    [first, second, number].map((name) => Number(world.x[name].value)),
    [0, 0, 7],
  );
  world.x.teardown();
});

each("small entries", ALL, (kind) => {
  const world = new World(kind);
  world.x.init();
  assert.deepEqual(world.log.splice(0), ["init", "case0"]);
  assert.equal(world.x.can_cancel(), kind === "threads" ? 1 : 0);
  world.x.cancellation_root();
  world.x.opaque_ref(world.ptr(40));
  assert.deepEqual(world.log.splice(0), [["opaque", 40]]);
  world.view.setInt32(80, 12, true);
  world.x.handle_release(world.ptr(80));
  assert.deepEqual(world.log.splice(0), [["handle", 12]]);
  world.x.forbid_check();
  world.x.Forbid.value = 1;
  assert.match(
    world.trap(() => world.x.forbid_check()),
    /suspension-forbidden-context/,
  );
  world.x.reset();
  world.x.forbid_check();
  assert.equal(world.x.path_is_windows(), 1);
  assert.equal(world.x.path_is_windows(), 1);
  assert.deepEqual(world.log, ["dialect"]);
  const seeds = new Set(Array.from({ length: 100 }, () => world.x.map_seed()));
  assert.equal(seeds.size, 100);
  assert.deepEqual([...seeds][0], new World(kind).x.map_seed());
  world.trap(() => world.x.dyn_trap(world.ptr(0)));
});

each("a type's descriptor holds its key and its name", ALL, (kind) => {
  const world = new World(kind);
  const at = Number(world.x.type_id());
  const string = (k) =>
    world.read([world.load(at + 2 * k * world.word), world.load(at + (2 * k + 1) * world.word)]);
  assert.deepEqual([string(0), string(1)], ["app.Point", "Point"]);
  assert.equal(Number(world.x.runtime_type(world.ptr(9))), at);
});

each("a slot gives its target the counts it owns", ALL, (kind) => {
  const world = new World(kind, {
    // Owns its receiver and the text, and gives the text back borrowed.
    slot_target: (...given) => {
      const [data, count, vtable, item, at, len] = given;
      assert.deepEqual([world.read([data, count]), Number(vtable), item], ["self", 544, 8n]);
      assert.equal(world.count(Number(data)), 2);
      assert.equal(world.count(Number(at)), 2);
      world.release(Number(data));
      world.release(Number(at));
      return [at, len];
    },
    read_target: (at, count, item) => {
      assert.equal(world.count(Number(at)), 2);
      return item + BigInt(world.read([at, count]).length);
    },
  });
  const self = world.text("self");
  world.store(64, Number(self[0]));
  world.store(64 + world.word, Number(self[1]));
  const text = world.text("argument");
  const back = world.x.slot(world.ptr(64), 8n, ...text);
  assert.equal(world.read(back), "argument");
  assert.equal(world.count(Number(self[0])), 1);
  assert.equal(world.count(Number(text[0])), 2);
  assert.equal(world.x.read(world.ptr(64), 5n), 9n);
  assert.equal(world.count(Number(self[0])), 1);
  for (const one of [self, text, back]) {
    world.drop(one);
  }
  world.done();
});

each("a thread runs its closure, frees its tables and leaves by exit", ALL, (kind) => {
  const bodies = [];
  const world = new World(kind, {
    thread_body: (env, block, context) => bodies.push([env, block, context].map(Number)),
  });
  // The block: the frames' top and limit, the closures of `run` and `exit`,
  // the state. Both closures' code is in slot 2.
  const block = 900;
  const [run, exit] = [960, 968];
  world.view.setUint32(run, 2, true);
  world.view.setUint32(exit, 2, true);
  [70000, 60000, run, exit].forEach((item, k) => world.store(block + k * world.word, item));
  world.x.WakeTab.value = world.ptr(world.alloc(64));
  world.x.WakeCap.value = 8;
  world.x.thread(world.ptr(block), 0);
  assert.deepEqual(bodies, [
    [run, block, 0],
    [exit, block, 0],
  ]);
  assert.deepEqual([world.x.Stack.value, world.x.StackLimit.value].map(Number), [70000, 60000]);
  assert.deepEqual([world.x.WakeTab.value, world.x.WakeCap.value].map(Number), [0, 0]);
  world.done();
  // A stop sets the state's two low bits and runs nothing.
  world.view.setUint32(block + 4 * world.word, 4, true);
  world.x.thread(world.ptr(block), 2);
  assert.equal(world.view.getUint32(block + 4 * world.word, true), 7);
  assert.equal(bodies.length, 2);
});
