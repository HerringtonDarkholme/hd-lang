import { decompress } from "fzstd";
import { runStage } from "../../../host/stage.ts";

/** What a stage gave: a status byte, 0, and each column as its tag, its
 * element width and its length in bytes, `u32`s, and its bytes; or 1 and why
 * the stage failed. `hd_web`'s `stage.rs` reads it. */
export function stageAnswer(
  module: WebAssembly.Module,
  source: Uint8Array,
): Uint8Array<ArrayBuffer> {
  const parts: Uint8Array[] = [Uint8Array.of(0)];
  // A stage that takes jobs gets one, and then an empty one, which ends it.
  let job = source;
  try {
    runStage(module, {
      source,
      ask() {
        const next = job;
        job = new Uint8Array(0);
        return next;
      },
      column(tag, width, bytes) {
        const head = new DataView(new ArrayBuffer(12));
        head.setUint32(0, tag, true);
        head.setUint32(4, width, true);
        head.setUint32(8, bytes.length, true);
        // The view is the stage's memory, valid during this call only.
        parts.push(new Uint8Array(head.buffer), bytes.slice());
      },
      hashSeed: () => crypto.getRandomValues(new BigInt64Array(1))[0]!,
    });
  } catch (error) {
    const why = error instanceof Error ? error.message : String(error);
    parts.splice(0, parts.length, Uint8Array.of(1), new TextEncoder().encode(why));
  }
  const answer = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let at = 0;
  for (const part of parts) {
    answer.set(part, at);
    at += part.length;
  }
  return answer;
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
export function compilerImports(getMemory: () => WebAssembly.Memory): WebAssembly.Imports {
  const decoder = new TextDecoder("utf-8", { fatal: true });
  const encoder = new TextEncoder();
  // By address: a module never moves in the compiler's data.
  const stages = new Map<number, WebAssembly.Module>();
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
        // A copy each: the stage runs while the compiler's memory waits.
        const lent = (at: number, bytes: number) =>
          new Uint8Array(getMemory().buffer, at >>> 0, bytes >>> 0).slice();
        let compiled = stages.get(module);
        if (compiled === undefined) {
          // It allocates what it returns, which its type does not say.
          const unpacked = decompress(lent(module, moduleLength)) as Uint8Array<ArrayBuffer>;
          compiled = new WebAssembly.Module(unpacked);
          stages.set(module, compiled);
        }
        answer = stageAnswer(compiled, lent(input, length));
        return answer.length;
      },
      take_answer(output: number): void {
        new Uint8Array(getMemory().buffer, output >>> 0, answer.length).set(answer);
        answer = new Uint8Array(0);
      },
    },
  };
}

function linker() {
  let memory: WebAssembly.Memory | undefined;
  return {
    imports: compilerImports(() => {
      if (memory === undefined) {
        throw new Error("the compiler called NFC before its memory was ready");
      }
      return memory;
    }),
    attach(instance: WebAssembly.Instance): void {
      memory = instance.exports.memory as WebAssembly.Memory;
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
  const exports = instance.exports as unknown as import("./compiler-wire.ts").CompilerExports;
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
