// A model of what the runtime's functions ask of std and the host, for the
// tests that run them: an allocator that refuses a double free, a use of a
// freed count and a leak.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");

/** What a module gives and takes, as the module names it. */
export type Dynamic = ReturnType<typeof JSON.parse>;
/** An address or a length as a module takes it: a `bigint` on wasm64. */
export type Pointer = number | bigint;
/** A counted string: its address and its length. */
export type Text = [Pointer, Pointer];
/** The functions that a test gives in place of the model's. */
export type Given = Record<string, Dynamic>;

/** A module of `modules`, which has one for each kind of program. */
export function moduleOf(
  modules: Map<string, WebAssembly.Module>,
  kind: string,
): WebAssembly.Module {
  const module = modules.get(kind);
  assert(module, `no module is for ${kind}`);
  return module;
}

/** The modules that executable `name` of the package writes, by name. */
export function load(name: string): Map<string, WebAssembly.Module> {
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
        const [kind = "", hex = ""] = line.split(" ");
        return [kind, new WebAssembly.Module(Buffer.from(hex, "hex"))];
      }),
  );
}

export const HEADER = 8;
export const CYCLIC = 0x8000_0000;
/** The buffer of a string that has room after it (`std.rt.tail`). */
const ROOMY = 0x2_0000;
// std's metadata: 20 classes' freed lists, a word a class, from `FREED` on.
const TABLE = 65536 * 3;
const FREED = 640;
export const encoder = new TextEncoder();
export const decoder = new TextDecoder();

/** An instance over a model of std: blocks by address, each with a count. */
export class World {
  wide: boolean;
  word: 4 | 8;
  /** The size of each live block. */
  live = new Map<number, number>();
  /** The block that each 16 bytes belong to. */
  granules = new Map<number, number>();
  top = 65536 * 4;
  stderr: string[] = [];
  log: Dynamic[] = [];
  candidates = new Set<number>();
  std: Given;
  /** The module's exports, which differ by module. */
  wasm: Record<string, Dynamic>;

  constructor(module: WebAssembly.Module, kind: string, given: Given = {}) {
    this.wide = kind === "wasm64";
    this.word = this.wide ? 8 : 4;
    const pointer = (item: number) => this.ptr(item);
    const std: Given = {
      alloc: (count: Pointer) => pointer(this.alloc(Number(count))),
      free: (rhs: Pointer) => this.free(Number(rhs)),
      raw_free: (rhs: Pointer) => this.free(Number(rhs)),
      retain: (lhs: Pointer) => this.retain(Number(lhs)),
      retain_known: (lhs: Pointer) => this.retain(Number(lhs)),
      release: (lhs: Pointer) => pointer(this.release(Number(lhs))),
      release_known: (lhs: Pointer) => pointer(this.release(Number(lhs))),
      cycle_release: (lhs: Pointer) =>
        pointer(this.wasm.Tracing.value && this.std.visit(lhs) ? 0 : this.release(Number(lhs))),
      block_of: (lhs: Pointer) => pointer(this.blockOf(Number(lhs))),
      block_bytes: (rhs: Pointer) => pointer(this.size(Number(rhs))),
      text_after: (at: Pointer, len: Pointer, total: Pointer) =>
        pointer(this.textAfter(Number(at), Number(len), Number(total))),
      collect: (...hooks: Pointer[]) => this.log.push(["collect", ...hooks.map(Number)]),
      adopt_deferred: () => pointer(0),
      due: () => 0,
      opaque: (lhs: Pointer) => this.log.push(["opaque", Number(lhs)]),
      visit: () => 0,
      small_metadata: () => pointer(TABLE),
      small_alloc: (count: Pointer) => pointer(this.alloc(Number(count))),
      audit: () => this.log.push("audit"),
      observe_unique: (count: number) => count,
      drain_quarantine: () => this.log.push("drain_quarantine"),
      collected: () => {},
      init: () => this.log.push("init"),
    };
    this.std = { ...std, ...given };
    const names: Record<string, (name: string) => Dynamic> = {
      std: (name) => this.std[name] ?? (() => this.log.push(name)),
      "hd:rt": (name) =>
        (
          ({
            panic: () => {},
            stderr: (count: number) => this.stderr.push(this.buffer(count)),
            hash_seed: () => 77n,
            path_is_windows: () => (this.log.push("dialect"), 1),
          }) as Given
        )[name],
      "hd:prim": (name) => given[name] ?? (() => 0),
      "app/handles": () => (handle: number) => this.log.push(["handle", handle]),
    };
    const imports: Record<string, Given> = {};
    for (const item of WebAssembly.Module.imports(module)) {
      (imports[item.module] ??= {})[item.name] =
        given.hosts?.[item.module]?.[item.name] ?? names[item.module](item.name);
    }
    const { exports } = new WebAssembly.Instance(module, imports);
    // The probe names a global as its listing does.
    this.wasm = Object.fromEntries(
      Object.entries(exports).map(([name, item]) => [name.replace("Global.", ""), item]),
    );
    this.wasm.heap.grow(this.ptr(64));
  }

  ptr(item: number): Dynamic {
    return this.wide ? BigInt(item) : item;
  }

  get view(): DataView {
    return new DataView(this.wasm.heap.buffer);
  }

  get bytes(): Uint8Array {
    return new Uint8Array(this.wasm.heap.buffer);
  }

  /** The size of the live block at `block`. */
  size(block: number): number {
    const size = this.live.get(block);
    assert(size !== undefined, `${block} is no live block`);
    return size;
  }

  alloc(size: number): number {
    const bytes = Math.max(16, (size + 15) & ~15);
    const at = this.top;
    this.top += bytes;
    const short = this.top - this.wasm.heap.buffer.byteLength;
    if (short > 0) {
      this.wasm.heap.grow(this.ptr(Math.ceil(short / 65536) + 64));
    }
    this.bytes.fill(0xdd, at, at + bytes);
    this.live.set(at, bytes);
    for (let k = at; k < at + bytes; k += 16) {
      this.granules.set(k / 16, at);
    }
    return at;
  }

  free(block: number): void {
    const size = this.live.get(block);
    assert(size !== undefined, `freed ${block}, which is no live block`);
    this.bytes.fill(0xee, block, block + size);
    this.live.delete(block);
  }

  /** Takes the blocks that wait on std's freed lists as freed. */
  settle(): number {
    for (let list = TABLE + FREED; list < TABLE + FREED + 128; list += 4) {
      for (let next, rhs = this.view.getUint32(list, true); rhs; rhs = next) {
        next = this.view.getUint32(rhs, true);
        this.free(rhs);
      }
      this.view.setUint32(list, 0, true);
    }
    return this.live.size;
  }

  blockOf(address: number): number {
    const block = this.granules.get(Math.floor(address / 16));
    if (block === undefined) {
      return 0;
    }
    assert(this.live.has(block), `${address} is in lhs freed block`);
    return block;
  }

  /** A copy of the string at `address` with room for twice as many bytes,
   * whose buffer says where its bytes and its room end (`std.rt.tail`). */
  textAfter(address: number, count: number, total: number): number {
    const block = this.alloc(HEADER + 2 * this.word + Math.max(total, 2 * count));
    const at = block + HEADER + 2 * this.word;
    this.view.setInt32(block, 1, true);
    this.view.setUint32(block + 4, ROOMY, true);
    this.store(block + HEADER, at + total);
    this.store(block + HEADER + this.word, block + this.size(block));
    this.bytes.copyWithin(at, address, address + count);
    return at;
  }

  count(address: number): number {
    return this.view.getInt32(this.blockOf(address), true);
  }

  retain(address: number): void {
    const block = this.blockOf(address);
    if (block) {
      this.view.setInt32(block, this.count(block) + 1, true);
    }
  }

  release(address: number): number {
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

  load(at: number): number {
    return this.wide ? Number(this.view.getBigUint64(at, true)) : this.view.getUint32(at, true);
  }

  store(at: number, item: number): void {
    if (this.wide) {
      this.view.setBigUint64(at, BigInt(item), true);
    } else {
      this.view.setUint32(at, item, true);
    }
  }

  buffer(count: number): string {
    return decoder.decode(new Uint8Array(this.wasm.buffer.buffer, 0, count));
  }

  /** A counted string: its address and length as the module takes them. */
  text(body: string): Text {
    const bytes = encoder.encode(body);
    const at = Number(this.wasm.str(this.ptr(bytes.length)));
    this.bytes.set(bytes, at);
    return [this.ptr(at), this.ptr(bytes.length)];
  }

  read([at, count]: readonly Pointer[]): string {
    return decoder.decode(this.bytes.slice(Number(at), Number(at) + Number(count)));
  }

  /** Bytes at a place of the test's own. */
  put(at: number, bytes: Uint8Array): Pointer {
    this.bytes.set(bytes, at);
    return this.ptr(at);
  }

  drop(value: Pointer | Pointer[]): void {
    this.wasm.release_ref(Array.isArray(value) ? value[0] : value);
  }

  done(): void {
    this.settle();
    assert.deepEqual([...this.live.keys()], [], "blocks left");
  }

  trap(run: () => unknown): string {
    assert.throws(run, WebAssembly.RuntimeError);
    return this.stderr.join("");
  }
}
