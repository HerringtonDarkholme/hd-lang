// Puts functions of one Wasm module in place of those of another, by name:
// what the tests need of a linker. The functions keep their index, so
// nothing that calls them changes; what they call past the ones replaced is
// added at the module's end. Wasm32 only.
import assert from "node:assert/strict";

const [TYPE, IMPORT, FUNCTION, TABLE, MEMORY, GLOBAL] = [1, 2, 3, 4, 5, 6];
const [EXPORT, ELEMENT, CODE, DATA] = [7, 9, 10, 11];

class Reader {
  constructor(bytes, at = 0, end = bytes.length) {
    Object.assign(this, { bytes, at, end });
  }

  get more() {
    return this.at < this.end;
  }

  byte() {
    assert(this.at < this.end);
    this.at += 1;
    return this.bytes[this.at - 1];
  }

  /** An unsigned number in LEB128. */
  num() {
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
  skipSigned() {
    while (this.byte() >= 128) {
      // Its last byte is below 128.
    }
  }

  take(count) {
    this.at += count;
    assert(this.at <= this.end);
    return this.bytes.subarray(this.at - count, this.at);
  }

  text() {
    return Buffer.from(this.take(this.num())).toString();
  }

  list(item) {
    return Array.from({ length: this.num() }, () => item(this));
  }
}

export const leb = (value) => {
  const out = [];
  let rest = value;
  for (; rest >= 128; rest = Math.floor(rest / 128)) {
    out.push((rest % 128) | 128);
  }
  return [...out, rest];
};

const sleb = (value) => {
  const out = [];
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

const wasmText = (text) => {
  const bytes = Buffer.from(text);
  return [...leb(bytes.length), ...bytes];
};

const slice = (reader, read) => {
  const from = reader.at;
  read(reader);
  return reader.bytes.subarray(from, reader.at);
};

const skipInit = (reader) => {
  while (instruction(reader).code !== 0x0b) {
    // An initializer ends at its `end`.
  }
};

const isMemory = (code) => code >= 0x28 && code <= 0x3e;

/** The immediates of the vector instruction `sub`. */
function vector(reader, sub) {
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
function prefixed(reader, prefix, sub) {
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

function memoryArg(reader) {
  if (reader.num() & 64) {
    reader.num();
  }
  reader.num();
}

/** Opcodes that a signed number follows: blocks' types and constants. */
const SIGNED = new Set([0x02, 0x03, 0x04, 0x41, 0x42]);

/** Reads what follows the opcode `code`, and gives the index it names. */
function immediates(reader, code) {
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

function instruction(reader) {
  const from = reader.at;
  const code = reader.byte();
  const { index, table } = immediates(reader, code);
  return { code, index, table, bytes: reader.bytes.subarray(from, reader.at) };
}

/** A module's parts, with each function's name. */
export function parse(bytes) {
  const module = {
    types: [],
    imports: [],
    functions: [],
    custom: [],
    names: [],
    globals: [],
    elements: [],
    data: [],
  };
  const reader = new Reader(bytes, 8);
  const read = {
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
      module.functions = part.list((item) => ({ type: item.num() }));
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
      assert(read[id], `section ${id}`);
      read[id](part);
    }
  }
  return module;
}

function functionNames(part) {
  const names = [];
  while (part.more) {
    const id = part.byte();
    const size = part.num();
    if (id === 1) {
      for (const [index, name] of part.list((item) => [item.num(), item.text()])) {
        names[index] = name;
      }
    } else {
      part.take(size);
    }
  }
  return names;
}

/** A function's locals, as bytes, and its instructions. */
export function decode(body) {
  const reader = new Reader(body);
  const locals = slice(reader, () => reader.list((item) => [item.num(), item.byte()]));
  const code = [];
  while (reader.more) {
    code.push(instruction(reader));
  }
  return { locals, code };
}

const isCall = (code) => code === 0x10 || code === 0x12;
const isGlobal = (code) => code === 0x23 || code === 0x24;

/** One module into which functions of another are put. */
export class Linking {
  /** `into`'s functions take the place of the same ones of `from`. */
  constructor(into, from) {
    Object.assign(this, { into, from });
    this.globals = new Map();
    this.added = new Map();
    this.kept = into.functions.length;
  }

  /** The function index in `into` of what `from` imports, by `std`. */
  bind(std) {
    this.imported = this.from.imports.map(({ from, name }) => {
      const own = this.into.imports.findIndex((item) => item.from === from && item.name === name);
      return own >= 0 ? own : std(from, name);
    });
  }

  body(index) {
    return this.from.functions[index - this.from.imports.length].body;
  }

  /**
   * Learns which global of `into` each one of `from` is, where function
   * `mine` reads and writes as many as function `theirs`, in one order.
   */
  learn(mine, theirs) {
    const uses = (body) => decode(body).code.filter((item) => isGlobal(item.code));
    const lhs = uses(this.body(mine));
    const rhs = uses(this.into.functions[theirs - this.into.imports.length].body);
    if (lhs.length !== rhs.length || lhs.some((item, at) => item.code !== rhs[at].code)) {
      return;
    }
    for (const [at, item] of lhs.entries()) {
      const known = this.globals.get(item.index) ?? rhs[at].index;
      assert.equal(known, rhs[at].index, `two globals for one of ${this.name(mine)}`);
      this.globals.set(item.index, known);
    }
  }

  /** Whether function `index` of `into` calls one of `targets`. */
  calls(index, targets) {
    const { code } = decode(this.into.functions[index - this.into.imports.length].body);
    return code.some((item) => isCall(item.code) && targets.has(item.index));
  }

  type(index) {
    const { types } = this.into;
    const type = this.from.types[index];
    const at = types.findIndex((item) => item.equals(type));
    return at >= 0 ? at : types.push(type) - 1;
  }

  /** Whether `into` has all that function `index` of `from` gets to. */
  fits(index, seen = new Set()) {
    const open = [index];
    while (open.length) {
      const at = open.pop();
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
        if (isGlobal(item.code) && !this.globals.has(item.index)) {
          return false;
        }
        if (isCall(item.code)) {
          open.push(item.index);
        }
      }
    }
    return true;
  }

  /** The index in `into` of function `index` of `from`, which it gets. */
  target(index) {
    if (index < this.from.imports.length) {
      const at = this.imported[index];
      const { from, name } = this.from.imports[index];
      assert(at !== undefined, `the program has no ${from}.${name}`);
      return at;
    }
    if (!this.added.has(index)) {
      const { functions, imports } = this.into;
      const { type } = this.from.functions[index - this.from.imports.length];
      this.added.set(index, imports.length + functions.push({ type: this.type(type) }) - 1);
      this.pending.push(index);
    }
    return this.added.get(index);
  }

  /** Function `index`'s body, in the numbers of `into`. */
  moved(index) {
    const { locals, code } = decode(this.body(index));
    const parts = code.map((item) => {
      if (isCall(item.code)) {
        return [item.code, ...leb(this.target(item.index))];
      }
      if (item.code === 0x11 || item.code === 0x13) {
        return [item.code, ...leb(this.type(item.index)), ...leb(item.table)];
      }
      if (isGlobal(item.code)) {
        const global = this.globals.get(item.index);
        assert(global !== undefined, `global ${item.index} of ${this.name(index)} is not known`);
        return [item.code, ...leb(global)];
      }
      return item.bytes;
    });
    return Buffer.concat([locals, ...parts.map((part) => Uint8Array.from(part))]);
  }

  name(index) {
    return this.from.exports.find((item) => item.kind === 0 && item.index === index)?.name;
  }

  /**
   * Puts `pairs` in place: each a function of `from` and the one of `into`
   * whose index it takes. The table slots of `from` from `slot` on go along
   * when a function put in place names one.
   */
  replace(pairs, slot) {
    this.pending = [];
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
    while (this.pending.length) {
      const index = this.pending.pop();
      const body = this.moved(index);
      const { functions, imports } = this.into;
      const own = functions[this.added.get(index) - imports.length];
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
export function write(module) {
  const sections = [];
  const section = (id, parts) => {
    const body = Buffer.concat(parts.map((part) => Uint8Array.from(part)));
    sections.push(Uint8Array.from([id, ...leb(body.length)]), body);
  };
  const list = (id, items) => section(id, [leb(items.length), ...items]);
  const number = (item) => leb(item.type);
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
