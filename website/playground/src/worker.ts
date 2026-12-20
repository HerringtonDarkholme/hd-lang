// oxlint-disable-next-line typescript/triple-slash-reference -- Root tooling also imports this worker outside the playground tsconfig.
/// <reference path="./env.d.ts" />
// The compiler worker: the compiler runs here so the page stays responsive.
// It runs no program: Run and Test answer with what they built
// (`compiled`), which the run worker (run-worker.ts) runs, so stopping a
// runaway program leaves this worker and its warm store.
//
// Run, Check and Test go to the Rust compiler (rust-runner.ts), whose
// wasm, hd_web.wasm, sits beside this script; the worker loads it once and
// says it is ready after that. Only a WAT request loads hd_wat.wasm,
// which prints the compiler's program bytes. REPL requests go to repl-host.ts,
// which runs the compiler's REPL session and the JS session that runs its
// modules in this worker too. A hover or completion goes to lsp-host.ts,
// the language server in the same compiler wasm.

import { compileRequest, encodeReplStart, encodeReplInput, STATUS } from "./compiler-wire.ts";
import type { Project } from "./project.ts";
import type { RunMode, RunResult, WatResult } from "./runner.ts";
import {
  answer,
  resolved,
  type PositionMessage,
  type PositionRequest,
  type ResolveRequest,
} from "./lsp-host.ts";
import { createReplHost, type ReplMessage, type ReplRequest } from "./repl-host.ts";
import { createRustRunner, type CompiledRun } from "./rust-runner.ts";

export type WorkerRequest =
  | { readonly kind: "example"; readonly id: number; readonly input: string }
  | {
      readonly kind: "project";
      readonly id: number;
      readonly mode: RunMode;
      readonly project: Project;
    }
  /** The WAT of the module `project` compiles to; replies `wat`. */
  | { readonly kind: "wat"; readonly id: number; readonly project: Project }
  | PositionRequest
  | ResolveRequest
  | ReplRequest;

export type WorkerMessage =
  | { readonly kind: "example"; readonly id: number; readonly capabilities?: string[] }
  | { readonly kind: "ready" }
  | {
      readonly kind: "stdout";
      readonly id: number;
      readonly line: string;
      readonly debug?: boolean;
    }
  | { readonly kind: "result"; readonly id: number; readonly result: RunResult }
  /** A project to run, for the run worker. */
  | { readonly kind: "compiled"; readonly id: number; readonly run: CompiledRun }
  | { readonly kind: "wat"; readonly id: number; readonly result: WatResult }
  | { readonly kind: "wat-loading"; readonly id: number }
  | PositionMessage
  | ReplMessage;

interface WorkerScope {
  onmessage: ((event: MessageEvent<WorkerRequest>) => void) | null;
  postMessage(message: WorkerMessage, transfer?: Transferable[]): void;
}

const scope = self as unknown as WorkerScope;
import stdAsset from "../assets/hd-std.json" with { type: "json" };
const rust = createRustRunner(
  fetch(new URL("./hd_web.wasm", import.meta.url)).then((response) => {
    if (!response.ok) {
      throw new Error(`hd_web.wasm: HTTP ${response.status}`);
    }
    return response.arrayBuffer();
  }),
  fetch(new URL(stdAsset.file, import.meta.url)).then((response) => {
    if (!response.ok) {
      throw new Error(`std bundle: HTTP ${response.status}`);
    }
    return response.arrayBuffer();
  }),
);

const repl = createReplHost(rust.compiler, (message, transfer) =>
  scope.postMessage(message, transfer),
);

scope.onmessage = async ({ data: request }) => {
  if (request.kind === "example") {
    // The docs own a separate worker. Never instantiate or execute user code.
    const { id, input } = request;
    try {
      const compiler = await rust.compiler;
      const start = compileRequest(compiler, encodeReplStart({}));
      if (start.status === STATUS.ok) {
        const built = compileRequest(compiler, encodeReplInput(input));
        if (built.status === STATUS.ok && built.wasm.length) {
          const imports = WebAssembly.Module.imports(
            new WebAssembly.Module(built.wasm as Uint8Array<ArrayBuffer>),
          );
          const capabilities = imports
            .map((item) => item.module)
            .filter((name) => name !== "hd:rt" && name !== "hd:prim")
            .map((name) => (name.startsWith("hd:") ? name.slice(3) : ""));
          scope.postMessage({ kind: "example", id, capabilities });
          return;
        }
      }
    } catch {
      // A failed compile or unreadable import list leaves Copy available.
    }
    scope.postMessage({ kind: "example", id });
  } else if (request.kind.startsWith("repl-")) {
    await repl.handle(request as ReplRequest);
  } else if (request.kind === "project") {
    const { id, mode, project } = request;
    const built = await rust.compileProject(project, mode);
    if ("mode" in built) {
      scope.postMessage({ kind: "compiled", id, run: built }, [
        built.compiled.wasm.buffer as ArrayBuffer,
      ]);
    } else {
      scope.postMessage({ kind: "result", id, result: built });
    }
  } else if (request.kind === "hover" || request.kind === "complete") {
    scope.postMessage(await answer(rust.compiler, request));
  } else if (request.kind === "resolve") {
    scope.postMessage(await resolved(rust.compiler, request));
  } else if (request.kind === "wat") {
    const result = await rust.watProject(request.project, () =>
      scope.postMessage({ kind: "wat-loading", id: request.id }),
    );
    scope.postMessage({ kind: "wat", id: request.id, result });
  }
};
void rust.ready.then(() => scope.postMessage({ kind: "ready" }));
