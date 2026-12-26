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

/** Runs one fresh instance of `module` to its end. Throws, with the
 * stage's own panic report when there is one, if it does not end well. */
export function runStage(module: WebAssembly.Module, caller: StageCaller): void {
  const { poll, failed } = instance(module, caller, () => {
    throw new Error("the stage waits for a job, and this one has none");
  });
  const status = poll();
  if (status !== 0) {
    throw failed(`the stage ended with poll status ${status}`);
  }
}

/** A stage that lives between jobs and suspends for each (`host.Page` of
 * `selfhost/src/host.hd`), where its caller cannot hold it inside a call. */
export interface ResidentStage {
  /** Does one job, whose columns and requests go to the caller. Throws as
   * [`runStage`] does; the instance is of no more use then. */
  run(job: Uint8Array): void;
}

/** What a pending root poll gives. */
const PENDING = -1;

/** The handle of the job a stage waits for: it waits for one at a time. */
const JOB = 1;

/** Starts an instance of `module`, which waits for its first job. */
export function startStage(module: WebAssembly.Module, caller: StageCaller): ResidentStage {
  let next: Uint8Array | undefined;
  const { poll, wake, failed } = instance(module, caller, () => {
    const job = next;
    next = undefined;
    if (!job) {
      throw new Error("the stage took a job that was not given");
    }
    return job;
  });
  const waits = () => {
    const status = poll();
    if (status !== PENDING) {
      throw failed(`the stage ended with poll status ${status}, before its last job`);
    }
  };
  waits();
  return {
    run(job) {
      next = job;
      wake(JOB);
      waits();
    },
  };
}

/** An instance of a stage: `poll` runs it until it ends or waits, `wake`
 * completes what it waits for, and `failed` is the error for `why`, after
 * what the stage reported. */
interface Instance {
  poll(): number;
  wake(handle: number): void;
  failed(why: string): Error;
}

/** Makes an instance of `module`, whose jobs `job` gives as it takes them. */
function instance(
  module: WebAssembly.Module,
  caller: StageCaller,
  job: () => Uint8Array,
): Instance {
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
  const counted = (bytes: Uint8Array): number => reply(bytes, reply(unsigned(bytes.length), 0));
  const cased = (value: string): number => counted(new TextEncoder().encode(value));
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
    // A pending call is status 1 and its handle; the instance is polled
    // again once it is complete, and takes its result by `.finish`.
    "next.start": () => [1, JOB],
    "next.finish": () => counted(job()),
  };
  const imports: WebAssembly.Imports = {
    "hd:rt": {
      hash_seed: () => caller.hashSeed(),
      // A stage that ends drops its pending wait, which holds nothing here.
      abort: () => {},
      // Which facts are evaluated, for a report that names them: a stage's
      // report needs its message alone.
      fact: () => {},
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
  // A trap in the stage is the error, or what the stage said before it.
  const guarded = <Outcome>(step: () => Outcome): Outcome => {
    try {
      return step();
    } catch (error) {
      throw new Error(reported.trim() || String(error), { cause: error });
    }
  };
  const exports = guarded(() => {
    const made = new WebAssembly.Instance(module, imports).exports;
    heap = made["hd.heap"] as Memory;
    exchange = made["hd.x"] as Memory;
    (made["hd.init"] as () => void)();
    return made;
  });
  return {
    poll: () => guarded(() => (exports["hd.poll"] as (context: number) => number)(0)),
    // The completed handles are words at the start of the exchange memory.
    wake: (handle) =>
      guarded(() => {
        new DataView(exchange.buffer).setInt32(0, handle, true);
        (exports["hd.wake"] as (count: number) => void)(1);
      }),
    failed: (why) => new Error(`${reported}${why}`),
  };
}
