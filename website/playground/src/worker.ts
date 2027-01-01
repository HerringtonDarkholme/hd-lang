// oxlint-disable-next-line typescript/triple-slash-reference -- Root tooling also imports this worker outside the playground tsconfig.
/// <reference path="./env.d.ts" />
// The compiler worker: the compiler runs here so the page stays responsive.
// It runs no program: Run and Test answer with what they built
// (`compiled`), which the run worker (run-worker.ts) runs, so stopping a
// runaway program leaves this worker and its warm store.
//
// Run, Check, Test and the WAT view go to the compiler (project-runner.ts),
// whose wasm sits beside this script with the std it was built with; the worker
// loads them once and says it is ready after that. REPL requests go to repl-host.ts,
// which runs the compiler's REPL session and the JS session that runs its
// modules in this worker too. A hover or completion goes to lsp-host.ts,
// the language server in the same compiler wasm.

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
import { createProjectRunner, type CompiledRun } from "./project-runner.ts";

export type WorkerRequest =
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
  | PositionMessage
  | ReplMessage;

interface WorkerScope {
  onmessage: ((event: MessageEvent<WorkerRequest>) => void) | null;
  postMessage(message: WorkerMessage, transfer?: Transferable[]): void;
}

const scope = self as unknown as WorkerScope;
import { decompress } from "fzstd";
import assets from "../assets/hd-std.json" with { type: "json" };

/** The file `name` beside this script, whose kind is `what`. */
async function fetched(name: string, what: string): Promise<ArrayBuffer> {
  const response = await fetch(new URL(name, import.meta.url));
  if (!response.ok) {
    throw new Error(`${what}: HTTP ${response.status}`);
  }
  return response.arrayBuffer();
}

const runner = createProjectRunner(
  // It allocates what it returns, which its type does not say.
  fetched(`${assets.compiler}.zst`, "compiler").then(
    (packed) => decompress(new Uint8Array(packed)) as Uint8Array<ArrayBuffer>,
  ),
  fetched(assets.file, "std bundle"),
);

const repl = createReplHost(runner.compiler, (message, transfer) =>
  scope.postMessage(message, transfer),
);

scope.onmessage = async ({ data: request }) => {
  if (request.kind.startsWith("repl-")) {
    await repl.handle(request as ReplRequest);
  } else if (request.kind === "project") {
    const { id, mode, project } = request;
    const built = await runner.compileProject(project, mode);
    if ("mode" in built) {
      scope.postMessage({ kind: "compiled", id, run: built }, [
        built.compiled.wasm.buffer as ArrayBuffer,
      ]);
    } else {
      scope.postMessage({ kind: "result", id, result: built });
    }
  } else if (request.kind === "hover" || request.kind === "complete") {
    scope.postMessage(await answer(runner.compiler, request));
  } else if (request.kind === "resolve") {
    scope.postMessage(await resolved(runner.compiler, request));
  } else if (request.kind === "wat") {
    const result = await runner.watProject(request.project);
    scope.postMessage({ kind: "wat", id: request.id, result });
  }
};
void runner.ready.then(() => scope.postMessage({ kind: "ready" }));
