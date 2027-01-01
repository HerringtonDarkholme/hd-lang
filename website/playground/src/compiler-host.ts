// The host of the playground's compiler, `bin/page_stage.hd` of selfhost/: one hd
// program, which waits for a job, does it and waits for the next
// (website/playground/DESIGN.md). It asks its host for nothing but the next job.

import { startStage } from "../../../host/stage.ts";
import type { ResidentStage } from "../../../host/stage.ts";
import { STATUS, type Compiled, type Compiler, type WireResponse } from "./compiler-wire.ts";

/** The last byte of a job (`KIND_*` of selfhost/src/lsp/web_session.hd). */
const WIRE = 0;
const ENGINE = 1;
const WAT = 2;

/** The columns of an answer (selfhost/src/bin/page_stage.hd). */
const STATUS_COLUMN = 0;
const TEXT_COLUMN = 1;
const CHECKED_COLUMN = 3;

/** A job: `request` and its kind. */
function jobOf(kind: number, request: Uint8Array): Uint8Array {
  const job = new Uint8Array(request.length + 1);
  job.set(request);
  job[request.length] = kind;
  return job;
}

/** The parts one after another; a part that is alone is not copied. */
function joined(parts: Uint8Array<ArrayBuffer>[]): Uint8Array<ArrayBuffer> {
  if (parts.length === 1) {
    return parts[0]!;
  }
  const all = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let at = 0;
  for (const part of parts) {
    all.set(part, at);
    at += part.length;
  }
  return all;
}

/**
 * An instance of the compiler, over the bundle of std `std`. Throws when the
 * bundle does not read.
 *
 * A request that panics or overflows the stack ends the instance. Its answer is a
 * refusal that says why, and the next request starts an instance again, which has
 * no entries and no REPL session.
 */
export function startCompiler(module: WebAssembly.Module, std: BufferSource): Compiler {
  const bundle = ArrayBuffer.isView(std)
    ? new Uint8Array(std.buffer, std.byteOffset, std.byteLength)
    : new Uint8Array(std);
  let status: number = STATUS.ok;
  let text = "";
  let checked = "";
  let memoryBytes = 0;
  let programs: Uint8Array<ArrayBuffer>[] = [];
  const start = (): ResidentStage => {
    const started = startStage(module, {
      ask: () => {
        throw new Error("the page's compiler asks its host for nothing");
      },
      column: (tag, bytes) => {
        // The view is the program's memory, valid during this call only.
        memoryBytes = bytes.buffer.byteLength;
        if (tag === STATUS_COLUMN) {
          status = bytes[0]!;
        } else if (tag === TEXT_COLUMN) {
          text = new TextDecoder().decode(bytes);
        } else if (tag === CHECKED_COLUMN) {
          checked = new TextDecoder().decode(bytes);
        } else {
          programs.push(bytes.slice() as Uint8Array<ArrayBuffer>);
        }
      },
      hashSeed: () => crypto.getRandomValues(new BigInt64Array(1))[0]!,
    });
    started.run(bundle);
    return started;
  };
  let running: ResidentStage | undefined;
  try {
    running = start();
  } catch (error) {
    throw new Error(`cannot initialize compiler std: ${reason(error)}`, { cause: error });
  }
  /** Does a job, whose answer the columns above have. Throws when it ends the instance. */
  const run = (job: Uint8Array): void => {
    programs = [];
    checked = "";
    try {
      running ??= start();
      running.run(job);
    } catch (error) {
      running = undefined;
      throw error;
    }
  };
  const answer = (job: Uint8Array): Compiled => {
    try {
      run(job);
    } catch (error) {
      return {
        status: STATUS.malformed,
        json: { error: reason(error) },
        wasm: new Uint8Array(0),
        checked: [],
      };
    }
    return {
      status,
      json: JSON.parse(text) as WireResponse,
      wasm: joined(programs),
      checked: checked === "" ? [] : checked.split("\n"),
    };
  };
  return {
    memoryBytes: () => memoryBytes,
    compile: (request) => answer(jobOf(WIRE, request)),
    engine() {
      const built = answer(jobOf(ENGINE, new Uint8Array(0)));
      if (built.status !== STATUS.ok) {
        throw new Error(`the property engine did not build: ${built.json.error}`);
      }
      return built.wasm;
    },
    wat(wasm) {
      run(jobOf(WAT, wasm));
      if (status !== STATUS.ok) {
        throw new Error(text);
      }
      return text;
    },
  };
}

const reason = (error: unknown): string => (error instanceof Error ? error.message : String(error));

/** Compiles the module `bytes` and starts it. */
export async function loadCompiler(bytes: BufferSource, std: BufferSource): Promise<Compiler> {
  return startCompiler(await WebAssembly.compile(bytes), std);
}
