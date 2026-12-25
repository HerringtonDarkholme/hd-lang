// A model of what the runtime's functions ask of std and the host, for the
// tests that run them: an allocator that refuses a double free, a use of a
// freed count and a leak.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");

/** The modules that executable `name` of the package writes, by name. */
export function load(name) {
  const lines = execFileSync(process.env.HD ?? "hd", ["run", name], {
    cwd: root,
    encoding: "utf8",
    maxBuffer: 1 << 28,
    timeout: 300_000,
  });
  return new Map(
    lines
      .trim()
      .split("\n")
      .map((line) => {
        const [kind, hex] = line.split(" ");
        return [kind, new WebAssembly.Module(Buffer.from(hex, "hex"))];
      }),
  );
}

export const HEADER = 8;
export const CYCLIC = 0x8000_0000;
// std's metadata: 20 classes' freed lists, a word a class, from `FREED` on.
const TABLE = 65536 * 3;
const FREED = 640;
export const encoder = new TextEncoder();
export const decoder = new TextDecoder();

/** An instance over a model of std: blocks by address, each with a count. */
export class World {
  constructor(module, kind, given = {}) {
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
    for (const item of WebAssembly.Module.imports(module)) {
      (imports[item.module] ??= {})[item.name] =
        given.hosts?.[item.module]?.[item.name] ?? names[item.module](item.name);
    }
    const { exports } = new WebAssembly.Instance(module, imports);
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
