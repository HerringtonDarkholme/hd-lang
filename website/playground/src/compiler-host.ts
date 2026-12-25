import { decompress } from "fzstd";
import { runStage, startStage } from "../../../host/stage.ts";
import type { CompilerExports } from "./compiler-wire.ts";

/** What a stage gave: a status byte, 0, and each column as its tag, its
 * element width and its length in bytes, `u32`s, and its bytes; or 1 and why
 * the stage failed. `hd_web`'s `stage.rs` reads it. */
class Answer {
  #parts: Uint8Array[] = [Uint8Array.of(0)];

  column(tag: number, width: number, bytes: Uint8Array): void {
    const head = new DataView(new ArrayBuffer(12));
    head.setUint32(0, tag, true);
    head.setUint32(4, width, true);
    head.setUint32(8, bytes.length, true);
    // The view is the stage's memory, valid during this call only.
    this.#parts.push(new Uint8Array(head.buffer), bytes.slice());
  }

  /** What was given since the last call, once `run` ends. */
  of(run: () => void): Uint8Array<ArrayBuffer> {
    try {
      run();
    } catch (error) {
      const why = error instanceof Error ? error.message : String(error);
      this.#parts = [Uint8Array.of(1), new TextEncoder().encode(why)];
    }
    const parts = this.#parts;
    this.#parts = [Uint8Array.of(0)];
    const answer = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
    let at = 0;
    for (const part of parts) {
      answer.set(part, at);
      at += part.length;
    }
    return answer;
  }
}

const hashSeed = (): bigint => crypto.getRandomValues(new BigInt64Array(1))[0]!;

/** Runs a job of one stage's instance: the job's bytes, and the answer to
 * each question it asks. */
type RunJob = (
  job: Uint8Array,
  answers: (request: Uint8Array) => Uint8Array,
) => Uint8Array<ArrayBuffer>;

/** Starts an instance of `module`, which keeps what it learns between jobs. */
export function startJobs(module: WebAssembly.Module): RunJob {
  const answer = new Answer();
  const next = new TextDecoder();
  let waiting: Uint8Array | undefined;
  let ask: (request: Uint8Array) => Uint8Array;
  let advance: (() => boolean) | undefined;
  return (job, answers) =>
    answer.of(() => {
      ask = answers;
      waiting = job;
      if (!advance) {
        advance = startStage(module, {
          column: (tag, width, bytes) => answer.column(tag, width, bytes),
          ask(request) {
            if (waiting && next.decode(request) === "next") {
              const taken = waiting;
              waiting = undefined;
              return taken;
            }
            return ask(request);
          },
          hashSeed,
        });
        // To where it first waits.
        advance();
      }
      if (!advance() || waiting) {
        throw new Error("the stage ended before its jobs did");
      }
    });
}

// The compiler's web host operations.
//
// NFC normalization: Rust lends the input for one call and owns the output
// buffer. A zero-capacity call queries the required UTF-8 length; a later
// call fills that buffer.
//
// The stages, which are written in hd: Rust lends a stage's module, which its
// own data holds packed (`scripts/pack-stage.ts`), and the stage's input. The
// first call with a module unpacks and compiles it, about 0.1 s for the
// largest. The answer waits here until Rust takes it into a buffer of its
// length.
//
// The optimizer's stage takes jobs, so an instance of it lives here from its
// first job until Rust closes it. A question it asks during a job goes to
// `hd_answer`, with the word Rust gave for the job.
export function compilerImports(getExports: () => CompilerExports): WebAssembly.Imports {
  const getMemory = (): WebAssembly.Memory => getExports().memory;
  const decoder = new TextDecoder("utf-8", { fatal: true });
  const encoder = new TextEncoder();
  const lent = (at: number, bytes: number): Uint8Array<ArrayBuffer> =>
    // A copy: the compiler's memory may grow while a stage runs.
    new Uint8Array(getMemory().buffer, at >>> 0, bytes >>> 0).slice();
  // By address: a module never moves in the compiler's data.
  const stages = new Map<number, WebAssembly.Module>();
  const stageAt = (at: number, bytes: number): WebAssembly.Module => {
    let module = stages.get(at);
    if (module === undefined) {
      // It allocates what it returns, which its type does not say.
      const unpacked = decompress(lent(at, bytes)) as Uint8Array<ArrayBuffer>;
      module = new WebAssembly.Module(unpacked);
      stages.set(at, module);
    }
    return module;
  };
  const instances = new Map<number, RunJob>();
  let started = 0;
  let answer = new Uint8Array(0);
  return {
    hd_web: {
      nfc_utf8(input: number, length: number, output: number, capacity: number): number {
        const text = decoder.decode(new Uint8Array(getMemory().buffer, input >>> 0, length >>> 0));
        const bytes = encoder.encode(text.normalize("NFC"));
        if (capacity >>> 0 !== 0 && capacity >>> 0 >= bytes.length) {
          new Uint8Array(getMemory().buffer, output >>> 0, bytes.length).set(bytes);
        }
        return bytes.length;
      },
      stage(module: number, moduleLength: number, input: number, length: number): number {
        const given = new Answer();
        const source = lent(input, length);
        // The code stage takes jobs: this one, and then an empty one, which
        // ends it.
        let job = source;
        answer = given.of(() =>
          runStage(stageAt(module, moduleLength), {
            source,
            ask() {
              const next = job;
              job = new Uint8Array(0);
              return next;
            },
            column: (tag, width, bytes) => given.column(tag, width, bytes),
            hashSeed,
          }),
        );
        return answer.length;
      },
      start(module: number, moduleLength: number): number {
        started += 1;
        instances.set(started, startJobs(stageAt(module, moduleLength)));
        return started;
      },
      job(instance: number, job: number, length: number, asker: number): number {
        const run = instances.get(instance)!;
        answer = run(lent(job, length), (request) => {
          const { hd_request, hd_answer, hd_answer_len } = getExports();
          const at = hd_request(request.length) >>> 0;
          new Uint8Array(getMemory().buffer, at, request.length).set(request);
          const given = hd_answer(asker);
          return lent(given, hd_answer_len());
        });
        return answer.length;
      },
      close(instance: number): void {
        instances.delete(instance);
      },
      take_answer(output: number): void {
        new Uint8Array(getMemory().buffer, output >>> 0, answer.length).set(answer);
        answer = new Uint8Array(0);
      },
    },
  };
}

function linker() {
  let exports: CompilerExports | undefined;
  return {
    imports: compilerImports(() => {
      if (exports === undefined) {
        throw new Error("the compiler called its page before its memory was ready");
      }
      return exports;
    }),
    attach(instance: WebAssembly.Instance): void {
      exports = instance.exports as unknown as CompilerExports;
    },
  };
}

/** Loads a compiler over the same imports in a worker and in Node tests. */
export async function instantiateCompiler(bytes: BufferSource, std: BufferSource) {
  const host = linker();
  const loaded = await WebAssembly.instantiate(bytes, host.imports);
  host.attach(loaded.instance);
  initializeStd(loaded.instance, std);
  return loaded;
}

/** The website's synchronous syntax checker already has a compiled module. */
export function instantiateCompilerModule(
  module: WebAssembly.Module,
  std: BufferSource,
): WebAssembly.Instance {
  const host = linker();
  const instance = new WebAssembly.Instance(module, host.imports);
  host.attach(instance);
  initializeStd(instance, std);
  return instance;
}

export function initializeStd(instance: WebAssembly.Instance, source: BufferSource): void {
  const exports = instance.exports as unknown as CompilerExports;
  const bytes = ArrayBuffer.isView(source)
    ? new Uint8Array(source.buffer, source.byteOffset, source.byteLength)
    : new Uint8Array(source);
  const pointer = exports.hd_input(bytes.byteLength) >>> 0;
  new Uint8Array(exports.memory.buffer, pointer, bytes.byteLength).set(bytes);
  if (exports.hd_std() !== 0) {
    const error = new TextDecoder().decode(
      new Uint8Array(
        exports.memory.buffer,
        exports.hd_output(0) >>> 0,
        exports.hd_output_len(0) >>> 0,
      ),
    );
    throw new Error(`cannot initialize compiler std: ${error}`);
  }
}
