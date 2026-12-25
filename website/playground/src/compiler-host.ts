import { decompress } from "fzstd";
import { runStage, startStage } from "../../../host/stage.ts";
import type { ResidentStage, StageCaller } from "../../../host/stage.ts";
import type { CompilerExports } from "./compiler-wire.ts";

type Ask = NonNullable<StageCaller["ask"]>;

/** What a stage gave while `work` ran: a status byte, 0, and each column as
 * its tag, its element width and its length in bytes, `u32`s, and its bytes;
 * or 1 and why the stage failed. `hd_web`'s `stage.rs` reads it. */
class Answers {
  readonly #parts: Uint8Array[] = [];

  /** The caller of a stage whose columns these are. */
  caller(ask: Ask): StageCaller {
    return {
      ask,
      column: (tag, width, bytes) => {
        const head = new DataView(new ArrayBuffer(12));
        head.setUint32(0, tag, true);
        head.setUint32(4, width, true);
        head.setUint32(8, bytes.length, true);
        // The view is the stage's memory, valid during this call only.
        this.#parts.push(new Uint8Array(head.buffer), bytes.slice());
      },
      hashSeed: () => crypto.getRandomValues(new BigInt64Array(1))[0]!,
    };
  }

  of(work: () => void): Uint8Array<ArrayBuffer> {
    const parts = this.#parts;
    parts.splice(0, parts.length, Uint8Array.of(0));
    try {
      work();
    } catch (error) {
      const why = error instanceof Error ? error.message : String(error);
      parts.splice(0, parts.length, Uint8Array.of(1), new TextEncoder().encode(why));
    }
    const answer = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
    let at = 0;
    for (const part of parts.splice(0)) {
      answer.set(part, at);
      at += part.length;
    }
    return answer;
  }
}

// The compiler's web host operations, over its own exports.
//
// NFC normalization: Rust lends the input for one call and owns the output
// buffer. A zero-capacity call queries the required UTF-8 length; a later
// call fills that buffer.
//
// The stages, which are written in hd: Rust lends their modules, which its own
// data holds packed in one frame (`scripts/pack-stage.ts`), and names one by
// its place in the unpacked frame. The first call unpacks the frame, about
// 0.15 s, and the first call with a module compiles it. `stage` runs a
// fresh instance on one job. `start_stage` names an instance that lives
// until `end_stage` and does a job in each `run_job`, which starts it if none
// did, so a stage that cannot start fails its job. What a job asks is answered
// by the compiler, whose call the job is in: `hd_ask` is called inside it.
// An answer waits here until Rust takes it into a buffer of its length.
export function compilerImports(
  getExports: () => Pick<CompilerExports, "memory" | "hd_ask_input" | "hd_ask" | "hd_ask_output">,
): WebAssembly.Imports {
  const decoder = new TextDecoder("utf-8", { fatal: true });
  const encoder = new TextEncoder();
  // The unpacked frame, and its modules by where they start in it. The page
  // keeps it: which stages a compile needs is not known before.
  let frame: Uint8Array<ArrayBuffer> | undefined;
  const modules = new Map<number, WebAssembly.Module>();
  const residents = new Map<number, (job: Uint8Array) => Uint8Array>();
  let started = 0;
  let answer: Uint8Array = new Uint8Array(0);
  // Rust's memory may grow in any call, so each view is a fresh one.
  const view = (at: number, bytes: number) =>
    new Uint8Array(getExports().memory.buffer, at >>> 0, bytes >>> 0);
  // A copy: a stage runs, and asks, while the compiler's memory changes.
  const lent = (at: number, bytes: number) => view(at, bytes).slice();
  const compiled = (packed: number, packedLength: number, at: number, length: number) => {
    let module = modules.get(at);
    if (module === undefined) {
      // It allocates what it returns, which its type does not say.
      frame ??= decompress(lent(packed, packedLength)) as Uint8Array<ArrayBuffer>;
      module = new WebAssembly.Module(frame.subarray(at, at + length));
      modules.set(at, module);
    }
    return module;
  };
  const ask: Ask = (request) => {
    const compiler = getExports();
    view(compiler.hd_ask_input(request.length), request.length).set(request);
    const length = compiler.hd_ask();
    return view(compiler.hd_ask_output(), length);
  };
  return {
    hd_web: {
      nfc_utf8(input: number, length: number, output: number, capacity: number): number {
        const bytes = encoder.encode(decoder.decode(view(input, length)).normalize("NFC"));
        if (capacity >>> 0 !== 0 && capacity >>> 0 >= bytes.length) {
          view(output, bytes.length).set(bytes);
        }
        return bytes.length;
      },
      // oxlint-disable-next-line max-params -- the import takes three slices of the compiler's memory.
      stage(
        packed: number,
        packedLength: number,
        at: number,
        length: number,
        input: number,
        inputLength: number,
      ): number {
        const code = compiled(packed, packedLength, at, length);
        // It asks for its one job, and then for another, which there is not.
        const jobs = [lent(input, inputLength)];
        const answers = new Answers();
        const next: Ask = () => jobs.pop() ?? new Uint8Array(0);
        answer = answers.of(() => runStage(code, answers.caller(next)));
        return answer.length;
      },
      start_stage(packed: number, packedLength: number, at: number, length: number): number {
        const code = compiled(packed, packedLength, at, length);
        const answers = new Answers();
        let stage: ResidentStage | undefined;
        started += 1;
        residents.set(started, (job) =>
          answers.of(() => {
            stage ??= startStage(code, answers.caller(ask));
            stage.run(job);
          }),
        );
        return started;
      },
      run_job(stage: number, job: number, length: number): number {
        answer = residents.get(stage)!(lent(job, length));
        return answer.length;
      },
      end_stage(stage: number): void {
        residents.delete(stage);
      },
      take_answer(output: number): void {
        view(output, answer.length).set(answer);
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
        throw new Error("the compiler called its host before it was ready");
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
