// Puts functions of one Wasm module in place of those of another, by name:
// what the tests need of a linker. The functions keep their index, so
// nothing that calls them changes; what they call past the ones replaced is
// added at the module's end. Wasm32 only.
import assert from "node:assert/strict";

const [TYPE, IMPORT, FUNCTION, TABLE, MEMORY, GLOBAL] = [1, 2, 3, 4, 5, 6];
const [EXPORT, ELEMENT, CODE, DATA] = [7, 9, 10, 11];

/** Bytes of a section, or what makes them. */
type Bytes = Uint8Array | number[];

interface Import {
  from: string;
  name: string;
  type: number;
}
interface Export {
  name: string;
  kind: number;
  index: number;
}
/** A function of a module; one that `Linking` adds gets its body last. */
interface Func {
  type: number;
  body: Uint8Array;
}
interface Memory {
  flags: number;
  min: number;
  rest: number | undefined;
}
export interface Module {
  types: Buffer[];
  imports: Import[];
  functions: Func[];
  table: { min: number; bounded: boolean };
  memories: Memory[];
  globals: Buffer[];
  exports: Export[];
  elements: { first: number; functions: number[] }[];
  data: Buffer[];
  custom: { name: string; bytes: Uint8Array }[];
  /** Each function's name, by its index, where the module gives one. */
  names: (string | undefined)[];
}

interface Instruction {
  code: number;
  /** What it names: a function, a type, a local, a global or a label. */
  index?: number;
  table?: number;
  bytes: Uint8Array;
}

const EMPTY = new Uint8Array(0);

class Reader {
  bytes: Uint8Array;
  at: number;
  end: number;

  constructor(bytes: Uint8Array, at = 0, end = bytes.length) {
    this.bytes = bytes;
    this.at = at;
    this.end = end;
  }

  get more(): boolean {
    return this.at < this.end;
  }

  byte(): number {
    assert(this.at < this.end);
    this.at += 1;
    return this.bytes[this.at - 1];
  }

  /** An unsigned number in LEB128. */
  num(): number {
    let out = 0;
    for (let unit = 1; ; unit *= 128) {
      const byte = this.byte();
      out += (byte & 127) * unit;
      if (byte < 128) {
        return out;
      }
    }
  }

  /** A signed one of at most 64 bits, which only its bytes tell. */
  skipSigned(): void {
    while (this.byte() >= 128) {
      // Its last byte is below 128.
    }
  }

  take(count: number): Uint8Array {
    this.at += count;
    assert(this.at <= this.end);
    return this.bytes.subarray(this.at - count, this.at);
  }

  text(): string {
    return Buffer.from(this.take(this.num())).toString();
  }

  list<Item>(item: (reader: Reader) => Item): Item[] {
    return Array.from({ length: this.num() }, () => item(this));
  }
}

export const leb = (value: number): number[] => {
  const out: number[] = [];
  let rest = value;
  for (; rest >= 128; rest = Math.floor(rest / 128)) {
    out.push((rest % 128) | 128);
  }
  return [...out, rest];
};

const sleb = (value: number): number[] => {
  const out: number[] = [];
  let rest = value;
  for (;;) {
    const low = rest & 127;
    rest >>= 7;
    if ((rest === 0 && low < 64) || (rest === -1 && low >= 64)) {
      return [...out, low];
    }
    out.push(low | 128);
  }
};

const wasmText = (text: string): number[] => {
  const bytes = Buffer.from(text);
  return [...leb(bytes.length), ...bytes];
};

const slice = (reader: Reader, read: (reader: Reader) => unknown): Uint8Array => {
  const from = reader.at;
  read(reader);
  return reader.bytes.subarray(from, reader.at);
};

const skipInit = (reader: Reader): void => {
  while (instruction(reader).code !== 0x0b) {
    // An initializer ends at its `end`.
  }
};

const isMemory = (code: number): boolean => code >= 0x28 && code <= 0x3e;

/** The immediates of the vector instruction `sub`. */
function vector(reader: Reader, sub: number): void {
  const lane = sub >= 84 && sub <= 91;
  if (sub <= 11 || lane || sub === 92 || sub === 93) {
    memoryArg(reader);
  }
  if (lane || (sub >= 21 && sub <= 34)) {
    reader.byte();
  }
  if (sub === 12 || sub === 13) {
    reader.take(16);
  }
}

/** The immediates after the prefixed opcode `sub` of `prefix`. */
function prefixed(reader: Reader, prefix: number, sub: number): void {
  if (prefix === 0xfd) {
    vector(reader, sub);
  } else if (prefix === 0xfe && sub !== 3) {
    memoryArg(reader);
  } else if (prefix === 0xfe) {
    reader.byte();
  } else if (sub === 10) {
    reader.num();
    reader.num();
  } else if (sub === 11) {
    reader.num();
  } else {
    assert(sub <= 7 || sub >= 19, `instruction fc ${sub}`);
  }
}

function memoryArg(reader: Reader): void {
  if (reader.num() & 64) {
    reader.num();
  }
  reader.num();
}

/** Opcodes that a signed number follows: blocks' types and constants. */
const SIGNED = new Set([0x02, 0x03, 0x04, 0x41, 0x42]);

/** Reads what follows the opcode `code`, and gives the index it names. */
function immediates(reader: Reader, code: number): { index?: number; table?: number } {
  if ([0x0c, 0x0d, 0x10, 0x12, 0x20, 0x21, 0x22, 0x23, 0x24, 0x3f, 0x40].includes(code)) {
    return { index: reader.num() };
  }
  if (code === 0x11 || code === 0x13) {
    return { index: reader.num(), table: reader.num() };
  }
  if (code >= 0xfc) {
    prefixed(reader, code, reader.num());
    return {};
  }
  if (code === 0x0e) {
    reader.list((inner) => inner.num());
    reader.num();
  } else if (SIGNED.has(code)) {
    reader.skipSigned();
  } else if (isMemory(code)) {
    memoryArg(reader);
  } else if (code === 0x43 || code === 0x44) {
    reader.take(code === 0x43 ? 4 : 8);
  } else {
    assert(code <= 0xc4 && code !== 0x1c && (code < 0x25 || code > 0x26), `instruction ${code}`);
  }
  return {};
}

function instruction(reader: Reader): Instruction {
  const from = reader.at;
  const code = reader.byte();
  const { index, table } = immediates(reader, code);
  return { code, index, table, bytes: reader.bytes.subarray(from, reader.at) };
}

/** A module's parts, with each function's name. */
export function parse(bytes: Uint8Array): Module {
  const module: Module = {
    types: [],
    imports: [],
    functions: [],
    table: { min: 0, bounded: false },
    memories: [],
    globals: [],
    exports: [],
    elements: [],
    data: [],
    custom: [],
    names: [],
  };
  const reader = new Reader(bytes, 8);
  const read: Record<number, (part: Reader) => void> = {
    [TYPE]: (part) => {
      module.types = part.list((item) =>
        Buffer.from(
          slice(item, () => {
            assert.equal(item.byte(), 0x60);
            item.list((inner) => inner.byte());
            item.list((inner) => inner.byte());
          }),
        ),
      );
    },
    [IMPORT]: (part) => {
      module.imports = part.list((item) => {
        const [from, name] = [item.text(), item.text()];
        assert.equal(item.byte(), 0, "only functions are imported");
        return { from, name, type: item.num() };
      });
    },
    [FUNCTION]: (part) => {
      module.functions = part.list((item) => ({ type: item.num(), body: EMPTY }));
    },
    [TABLE]: (part) => {
      assert.equal(part.num(), 1);
      assert.equal(part.byte(), 0x70);
      const bounded = part.num() === 1;
      module.table = { min: part.num(), bounded };
    },
    [MEMORY]: (part) => {
      module.memories = part.list((item) => {
        const flags = item.byte();
        const min = item.num();
        return { flags, min, rest: flags & 1 ? item.num() : undefined };
      });
    },
    [GLOBAL]: (part) => {
      module.globals = part.list((item) =>
        Buffer.from(slice(item, () => (item.take(2), skipInit(item)))),
      );
    },
    [EXPORT]: (part) => {
      module.exports = part.list((item) => ({
        name: item.text(),
        kind: item.byte(),
        index: item.num(),
      }));
    },
    [ELEMENT]: (part) => {
      module.elements = part.list((item) => {
        assert.equal(item.num(), 0, "an active segment of functions");
        assert.equal(item.byte(), 0x41);
        const first = item.num() % 2 ** 32;
        assert.equal(item.byte(), 0x0b);
        return { first, functions: item.list((inner) => inner.num()) };
      });
    },
    [CODE]: (part) => {
      const { functions } = module;
      for (const [index, body] of part.list((item) => item.take(item.num())).entries()) {
        functions[index].body = body;
      }
    },
    [DATA]: (part) => {
      module.data = part.list((item) =>
        Buffer.from(
          slice(item, () => {
            assert.equal(item.num(), 0, "an active segment of memory 0");
            skipInit(item);
            item.take(item.num());
          }),
        ),
      );
    },
  };
  while (reader.more) {
    const id = reader.byte();
    const part = new Reader(bytes, reader.at, 0);
    const size = reader.num();
    part.at = reader.at;
    part.end = reader.at + size;
    reader.at = part.end;
    if (id === 0) {
      const name = part.text();
      if (name === "name") {
        module.names = functionNames(part);
      } else {
        module.custom.push({ name, bytes: part.take(part.end - part.at) });
      }
    } else {
      const section = read[id];
      assert(section, `section ${id}`);
      section(part);
    }
  }
  return module;
}

function functionNames(part: Reader): Module["names"] {
  const names: Module["names"] = [];
  while (part.more) {
    const id = part.byte();
    const size = part.num();
    if (id === 1) {
      for (const [index, name] of part.list((item) => [item.num(), item.text()] as const)) {
        names[index] = name;
      }
    } else {
      part.take(size);
    }
  }
  return names;
}

/** A function's locals, as bytes, and its instructions. */
export function decode(body: Uint8Array): { locals: Uint8Array; code: Instruction[] } {
  const reader = new Reader(body);
  const locals = slice(reader, () => reader.list((item) => [item.num(), item.byte()]));
  const code: Instruction[] = [];
  while (reader.more) {
    code.push(instruction(reader));
  }
  return { locals, code };
}

type Named = Instruction & { index: number };
const isCall = (item: Instruction): item is Named => item.code === 0x10 || item.code === 0x12;
const isCallIndirect = (item: Instruction): item is Named & { table: number } =>
  item.code === 0x11 || item.code === 0x13;
const isGlobal = (item: Instruction): item is Named => item.code === 0x23 || item.code === 0x24;

/** One module into which functions of another are put. */
export class Linking {
  into: Module;
  from: Module;
  /** The global of `into` that each known one of `from` is. */
  globals = new Map<number, number>();
  /** The function of `into` that each one put in place becomes. */
  added = new Map<number, number>();
  /** The function of `into` that each import of `from` is. */
  imported: (number | undefined)[] = [];
  pending: number[] = [];

  /** `into`'s functions take the place of the same ones of `from`. */
  constructor(into: Module, from: Module) {
    this.into = into;
    this.from = from;
  }

  /** The function index in `into` of what `from` imports, by `std`. */
  bind(std: (module: string, name: string) => number | undefined): void {
    this.imported = this.from.imports.map(({ from, name }) => {
      const own = this.into.imports.findIndex((item) => item.from === from && item.name === name);
      return own >= 0 ? own : std(from, name);
    });
  }

  /**
   * Gives import `name` of `from`, which `into` has no function for, one that
   * gives the global that function `theirs` of `into` reads, its only one.
   */
  read(name: string, theirs: number): void {
    const { functions, imports } = this.into;
    const { code } = decode(functions[theirs - imports.length].body);
    const [global, ...others] = code.filter(isGlobal);
    assert(global && others.length === 0, `${name} is not the one global that is read`);
    const at = this.from.imports.findIndex((item) => item.name === name);
    const body = Uint8Array.from([0, 0x23, ...leb(global.index), 0x0b]);
    const type = this.type(this.from.imports[at].type);
    this.imported[at] = imports.length + functions.push({ type, body }) - 1;
  }

  body(index: number): Uint8Array {
    return this.from.functions[index - this.from.imports.length].body;
  }

  /**
   * Learns which global of `into` each one of `from` is, where function
   * `mine` reads and writes as many as function `theirs`, in one order.
   */
  learn(mine: number, theirs: number): void {
    const uses = (body: Uint8Array) => decode(body).code.filter(isGlobal);
    const lhs = uses(this.body(mine));
    const rhs = uses(this.into.functions[theirs - this.into.imports.length].body);
    if (lhs.length !== rhs.length || lhs.some((item, at) => item.code !== rhs[at].code)) {
      return;
    }
    for (const [at, item] of lhs.entries()) {
      const own = rhs[at].index;
      const known = this.globals.get(item.index) ?? own;
      assert.equal(known, own, `two globals for one of ${this.name(mine)}`);
      this.globals.set(item.index, known);
    }
  }

  /** Whether function `index` of `into` calls one of `targets`. */
  calls(index: number, targets: Set<number | undefined>): boolean {
    const { code } = decode(this.into.functions[index - this.into.imports.length].body);
    return code.some((item) => isCall(item) && targets.has(item.index));
  }

  type(index: number): number {
    const { types } = this.into;
    const type = this.from.types[index];
    const at = types.findIndex((item) => item.equals(type));
    return at >= 0 ? at : types.push(type) - 1;
  }

  /** Whether `into` has all that function `index` of `from` gets to. */
  fits(index: number, seen = new Set<number>()): boolean {
    const open = [index];
    for (let at = open.pop(); at !== undefined; at = open.pop()) {
      if (seen.has(at)) {
        continue;
      }
      seen.add(at);
      if (at < this.from.imports.length) {
        if (this.imported[at] === undefined) {
          return false;
        }
        continue;
      }
      for (const item of decode(this.body(at)).code) {
        if (isGlobal(item) && !this.globals.has(item.index)) {
          return false;
        }
        if (isCall(item)) {
          open.push(item.index);
        }
      }
    }
    return true;
  }

  /** The index in `into` of function `index` of `from`, which it gets. */
  target(index: number): number {
    if (index < this.from.imports.length) {
      const at = this.imported[index];
      const { from, name } = this.from.imports[index];
      assert(at !== undefined, `the program has no ${from}.${name}`);
      return at;
    }
    let at = this.added.get(index);
    if (at === undefined) {
      const { functions, imports } = this.into;
      const { type } = this.from.functions[index - this.from.imports.length];
      at = imports.length + functions.push({ type: this.type(type), body: EMPTY }) - 1;
      this.added.set(index, at);
      this.pending.push(index);
    }
    return at;
  }

  /** Function `index`'s body, in the numbers of `into`. */
  moved(index: number): Buffer {
    const { locals, code } = decode(this.body(index));
    const parts = code.map((item): Bytes => {
      if (isCall(item)) {
        return [item.code, ...leb(this.target(item.index))];
      }
      if (isCallIndirect(item)) {
        return [item.code, ...leb(this.type(item.index)), ...leb(item.table)];
      }
      if (isGlobal(item)) {
        const global = this.globals.get(item.index);
        assert(global !== undefined, `global ${item.index} of ${this.name(index)} is not known`);
        return [item.code, ...leb(global)];
      }
      return item.bytes;
    });
    return Buffer.concat([locals, ...parts.map((part) => Uint8Array.from(part))]);
  }

  name(index: number): string | undefined {
    return this.from.exports.find((item) => item.kind === 0 && item.index === index)?.name;
  }

  /**
   * Puts `pairs` in place: each a function of `from` and the one of `into`
   * whose index it takes. The table slots of `from` from `slot` on go along
   * when a function put in place names one.
   */
  replace(pairs: [number, number][], slot: number): void {
    for (const [mine, theirs] of pairs) {
      this.added.set(mine, theirs);
      this.pending.push(mine);
    }
    const table = (this.from.elements[0]?.functions ?? []).map((index, at) => ({
      index,
      at: slot + at,
    }));
    // A slot whose function asks for what the program does not have stays
    // null: no function put in place gets to it.
    const named = table.filter(({ index }) => this.fits(index));
    for (const { index } of named) {
      this.target(index);
    }
    for (let index = this.pending.pop(); index !== undefined; index = this.pending.pop()) {
      const body = this.moved(index);
      const { functions, imports } = this.into;
      const own = functions[this.target(index) - imports.length];
      own.body = body;
      own.type = this.type(this.from.functions[index - this.from.imports.length].type);
    }
    for (const { index, at } of named) {
      this.into.elements.push({ first: at, functions: [this.target(index)] });
    }
    this.into.table.min = slot + table.length;
    this.into.data.push(...this.from.data);
  }
}

/** The bytes of `module`, without the sections that say where code lies. */
export function write(module: Module): Buffer<ArrayBuffer> {
  const sections: Uint8Array[] = [];
  const section = (id: number, parts: Bytes[]): void => {
    const body = Buffer.concat(parts.map((part) => Uint8Array.from(part)));
    sections.push(Uint8Array.from([id, ...leb(body.length)]), body);
  };
  const list = (id: number, items: Bytes[]): void => section(id, [leb(items.length), ...items]);
  const number = (item: { type: number }): number[] => leb(item.type);
  list(TYPE, module.types);
  list(
    IMPORT,
    module.imports.map((item) => [
      ...wasmText(item.from),
      ...wasmText(item.name),
      0,
      ...number(item),
    ]),
  );
  list(FUNCTION, module.functions.map(number));
  const { min, bounded } = module.table;
  list(TABLE, [bounded ? [0x70, 1, ...leb(min), ...leb(min)] : [0x70, 0, ...leb(min)]]);
  list(
    MEMORY,
    module.memories.map(({ flags, min: pages, rest }) => [
      flags,
      ...leb(pages),
      ...(rest === undefined ? [] : leb(rest)),
    ]),
  );
  list(GLOBAL, module.globals);
  list(
    EXPORT,
    module.exports.map(({ name, kind, index }) => [...wasmText(name), kind, ...leb(index)]),
  );
  list(
    ELEMENT,
    module.elements.map(({ first, functions }) => [
      0,
      0x41,
      ...sleb(first),
      0x0b,
      ...leb(functions.length),
      ...functions.flatMap(leb),
    ]),
  );
  list(
    CODE,
    module.functions.map(({ body }) => Buffer.concat([Uint8Array.from(leb(body.length)), body])),
  );
  list(DATA, module.data);
  for (const { name, bytes } of module.custom) {
    section(0, [wasmText(name), bytes]);
  }
  return Buffer.concat([Uint8Array.from([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0]), ...sections]);
}
