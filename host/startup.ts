// The Node startup selector. Programs whose only host imports are the two
// panic-reporting leaves run without loading the provider host; every other
// program gets node.ts unchanged.
import { runStatus } from "./gen/run-status.ts";
import * as messages from "./gen/messages.ts";
import { HostContract, PROGRAM_TIME_LIMIT } from "./run-support.ts";
import type { RunResult, Sink } from "./core.ts";
import type { HostEnv } from "./node.ts";

type Dynamic = ReturnType<typeof JSON.parse>;

export interface StartupEnv extends HostEnv {
  deadline?: number | null;
}

interface StartupHost {
  imports: WebAssembly.Imports;
  run(
    instance: WebAssembly.Instance,
    init: string,
    poll: string,
    options?: Dynamic,
  ): Promise<RunResult>;
  prime(instance: WebAssembly.Instance): void;
  close(): void;
  leaks(): [string, number][];
}

const decoder = new TextDecoder("utf-8", { ignoreBOM: true });
const wasmFrames = (error: Error): [number, number][] =>
  Array.from(
    String(error.stack ?? "").matchAll(/wasm-function\[(\d+)\]:0x([0-9a-f]+)/g),
    (match) => [Number(match[1]), parseInt(match[2], 16)] as [number, number],
  );
export const panicOfReport = (report: string): { category: string; message: string } => {
  const text = report.endsWith("\n") ? report.slice(0, -1) : report;
  const colon = text.indexOf(": ");
  return colon < 0
    ? { category: text, message: "" }
    : { category: text.slice(0, colon), message: text.slice(colon + 2) };
};

const startupImports = (module: WebAssembly.Module): boolean =>
  WebAssembly.Module.imports(module).every(
    ({ module, name, kind }) =>
      kind === "function" && module === "hd:rt" && (name === "panic" || name === "stderr"),
  );

function startupFailure(
  error: unknown,
  sink: Sink,
  reported: boolean,
): { panic: string | null; frames: [number, number][] } {
  if (error instanceof HostContract) {
    const panic = `${messages.CONTRACT_CATEGORY}: ${error.message}\n`;
    sink.err(`panic: ${panic}`);
    return { panic, frames: [] };
  }
  if (error instanceof RangeError && /call stack size/i.test(error.message)) {
    const panic = `${messages.STACK_CATEGORY}: ${messages.STACK}\n`;
    sink.err(`panic: ${panic}`);
    return { panic, frames: wasmFrames(error) };
  }
  if (!(error instanceof WebAssembly.RuntimeError)) {
    throw error;
  }
  if (!reported) {
    sink.err(`internal error: ${error.message}\n`);
  }
  return { panic: null, frames: wasmFrames(error) };
}

function createStartupOnlyHost(sink: Sink, deadline: number | null): StartupHost {
  let memory: WebAssembly.Memory | null = null;
  let reported = false;
  let panic: string | null = null;
  const imports: WebAssembly.Imports = {
    "hd:rt": {
      stderr(len: number) {
        reported = true;
        const text = decoder.decode(new Uint8Array(memory!.buffer, 0, len));
        sink.err(text);
        if (panic !== null) {
          panic += text;
        }
      },
      panic() {
        reported = true;
        sink.err("panic: ");
        panic = "";
      },
    },
  };
  const prime = (instance: WebAssembly.Instance): void => {
    const exported = instance.exports["hd.x"];
    memory = exported instanceof WebAssembly.Memory ? exported : null;
  };
  const run = async (
    instance: WebAssembly.Instance,
    init: string,
    poll: string,
  ): Promise<RunResult> => {
    prime(instance);
    let status = 0;
    let trapped = false;
    let cancelled = false;
    let frames: [number, number][] = [];
    try {
      (instance.exports[init] as CallableFunction)();
      status = (instance.exports[poll] as CallableFunction)(0) as number;
      if (typeof status !== "number" || (status | 0) !== status) {
        throw new HostContract("root poll returned an invalid status");
      }
      if (status === -1) {
        // req.entry.deadlock: the spec's category, as every host reports it.
        panic = `${messages.DEADLOCK_CATEGORY}: ${messages.DEADLOCK}\n`;
        sink.err(`panic: ${panic}`);
        status = runStatus("Panic");
        trapped = true;
      } else if (status === -2 || status === -3) {
        sink.err(status === -2 ? messages.CANCELLED : messages.ABANDONED);
        status = runStatus("Cancelled");
        cancelled = true;
      }
    } catch (error) {
      const failure = startupFailure(error, sink, reported);
      panic = failure.panic ?? panic;
      frames = failure.frames;
      status = runStatus("Panic");
      trapped = true;
    }
    if (deadline !== null && performance.timeOrigin + performance.now() > deadline) {
      sink.err(PROGRAM_TIME_LIMIT);
      panic = PROGRAM_TIME_LIMIT.slice("panic: ".length);
      status = runStatus("Panic");
      trapped = true;
      frames = [];
    }
    return {
      status,
      trapped,
      ended: false,
      frames,
      panic: trapped && panic !== null ? panicOfReport(panic) : null,
      cancelled: cancelled && !trapped,
    };
  };
  return { imports, run, prime, close() {}, leaks: () => [] };
}

export async function createStartupHost(
  module: WebAssembly.Module,
  sink: Sink,
  env: StartupEnv = {},
): Promise<StartupHost> {
  const cycles = WebAssembly.Module.customSections(module, "hd.cycles").length;
  if (
    startupImports(module) &&
    cycles === 0 &&
    !env.providers &&
    !env.packageBindings &&
    !env.processLauncher
  ) {
    return createStartupOnlyHost(sink, env.deadline ?? null);
  }
  const { createHost } = await import("./node.ts");
  return createHost(sink, { ...env, module });
}
