// The JavaScript host of a compiler stage ported to hd: what a stage's
// module imports, over a caller that supplies its input and takes its
// columns. `hd` without Wasmtime runs its stages through it in a Node
// process (stage-node.ts), as `crates/hd_command/src/engine/wasmtime/stage.rs`
// does in process.
//
// A stage calls a few functions of its own package host trait. Each number
// type list is lent (module.host.package.native-references): its address
// and length in the guest heap, `hd.heap`. Every other argument, and each
// result, crosses in the exchange memory, `hd.x`, as unsigned LEB128.
//
// cost: O(1) per host call, besides one copy of each list, which the
// caller makes from the view it is given.

/** What a stage's calls do. A view is valid only during its call. */
export interface StageCaller {
  /** The text a syntax stage reads. */
  source?: Uint8Array;
  /** Takes column `tag`, of elements of `width` bytes. */
  column(tag: number, width: number, bytes: Uint8Array): void;
  /** The answer to a stage's request. */
  ask?(request: Uint8Array): Uint8Array;
  /** The key of the instance's hash maps. */
  hashSeed(): bigint;
  /** Whether the paths it names are those of Windows. */
  windowsPaths?: boolean;
}

type Memory = WebAssembly.Memory;

/** What `hd.poll` gives while the program waits. */
const PENDING = -1;

/** Runs one fresh instance of `module` to its end. Throws, with the
 * stage's own panic report when there is one, if it does not end well. */
export function runStage(module: WebAssembly.Module, caller: StageCaller): void {
  if (startStage(module, caller)()) {
    throw new Error("the stage waits for a job, and it had its last");
  }
}

/** Starts an instance of `module` that takes jobs (`host.Page`), and gives
 * what runs it until it waits for the next job, which `caller.ask` answers
 * once this is called again: true, or false when the stage ended. Throws as
 * `runStage` does. */
export function startStage(module: WebAssembly.Module, caller: StageCaller): () => boolean {
  let heap: Memory;
  let exchange: Memory;
  let reported = "";
  let held: Uint8Array = new Uint8Array(0);
  const decoder = new TextDecoder();
  // The guest may have grown its memory since the last call, which
  // detaches the old buffer, so no view is kept.
  const lent = (at: number, bytes: number): Uint8Array =>
    new Uint8Array(heap.buffer, at >>> 0, bytes);
  const reply = (bytes: Uint8Array, start: number): number => {
    const need = start + bytes.length - exchange.buffer.byteLength;
    if (need > 0) {
      exchange.grow(Math.ceil(need / 65536));
    }
    new Uint8Array(exchange.buffer).set(bytes, start);
    return start + bytes.length;
  };
  const unsigned = (value: number): Uint8Array => {
    const out: number[] = [];
    let rest = value;
    while (rest > 127) {
      out.push((rest % 128) | 128);
      rest = Math.floor(rest / 128);
    }
    out.push(rest);
    return Uint8Array.from(out);
  };
  const tag = (): number => {
    const bytes = new Uint8Array(exchange.buffer);
    let value = 0;
    // A `u32` is at most five bytes.
    for (let k = 0; k < 5; k++) {
      value += (bytes[k]! & 127) * 128 ** k;
      if (bytes[k]! < 128) {
        break;
      }
    }
    return value;
  };
  const column =
    (width: number) =>
    (at: number, length: number): number => {
      caller.column(tag(), width, lent(at, length * width));
      return 0;
    };
  const fill = (at: number, length: number, bytes: Uint8Array): number => {
    if (length !== bytes.length) {
      throw new Error(`the stage's list holds ${length} bytes; the input has ${bytes.length}`);
    }
    lent(at, length).set(bytes);
    return 0;
  };
  const text = (length: number): string =>
    decoder.decode(new Uint8Array(exchange.buffer, 0, length));
  const cased = (value: string): number => {
    const bytes = new TextEncoder().encode(value);
    return reply(bytes, reply(unsigned(bytes.length), 0));
  };
  const source = caller.source ?? new Uint8Array(0);
  const trait = {
    source_len: () => reply(unsigned(source.length), 0),
    source: (at: number, length: number) => fill(at, length, source),
    bytes: column(1),
    halves: column(2),
    words: column(4),
    ask: (at: number, length: number) => {
      if (!caller.ask) {
        throw new Error("the stage makes a request, which its caller does not answer");
      }
      held = caller.ask(lent(at, length));
      return reply(unsigned(held.length), 0);
    },
    answer: (at: number, length: number) => {
      const answer = held;
      held = new Uint8Array(0);
      return fill(at, length, answer);
    },
    // Pending, as operation 0: one wait at a time.
    "ready.start": () => [1, 0],
    "ready.finish": () => 0,
  };
  const imports: WebAssembly.Imports = {
    "hd:rt": {
      hash_seed: () => caller.hashSeed(),
      // A stage's one wait is for a job, which nothing cancels.
      abort: () => {},
      path_is_windows: () => Number(caller.windowsPaths ?? false),
      // The report follows on standard error, until the trap.
      panic: () => {
        reported += "panic: ";
      },
      stderr: (length: number) => {
        reported += text(length);
      },
    },
    "hd:prim": {
      string_lower: (length: number) => cased(text(length).toLowerCase()),
      string_upper: (length: number) => cased(text(length).toUpperCase()),
    },
  };
  for (const { module: name } of WebAssembly.Module.imports(module)) {
    if (name.startsWith("hd:pkg:")) {
      imports[name] = trait;
    }
  }
  const attempt = <T>(step: () => T): T => {
    try {
      return step();
    } catch (error) {
      throw new Error(reported.trim() || String(error), { cause: error });
    }
  };
  let waits = false;
  const exports = attempt(() => {
    const instance = new WebAssembly.Instance(module, imports);
    heap = instance.exports["hd.heap"] as Memory;
    exchange = instance.exports["hd.x"] as Memory;
    (instance.exports["hd.init"] as () => void)();
    return instance.exports;
  });
  return () => {
    const status = attempt(() => {
      if (waits) {
        // The wait is over: its number goes in the exchange memory.
        new DataView(exchange.buffer).setInt32(0, 0, true);
        (exports["hd.wake"] as (count: number) => void)(1);
      }
      return (exports["hd.poll"] as (context: number) => number)(0);
    });
    waits = status === PENDING;
    if (!waits && status !== 0) {
      throw new Error(`${reported}the stage ended with poll status ${status}`);
    }
    return waits;
  };
}
