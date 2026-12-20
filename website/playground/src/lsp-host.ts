// The worker side of the editor's hover and completion: one request to the
// compiler wasm (goals 8 to 10, crates/hd_web/src/wire.rs), answered by the
// language server `hd lsp` runs (crates/hd_web/src/lsp.rs). Positions are
// UTF-16 code units, the protocol's default encoding and CodeMirror's.

import {
  GOAL,
  compileRequest,
  encodePosition,
  encodeResolve,
  type CompilerExports,
  type WireCompletion,
} from "./compiler-wire.ts";
import type { Project } from "./project.ts";

/**
 * A hover or completion request, page to worker. A hover answers `hover`
 * with the Markdown or null; a completion answers `complete` with its items.
 */
export interface PositionRequest {
  readonly kind: "hover" | "complete";
  readonly id: number;
  readonly project: Project;
  readonly file: string;
  /** 0-based line. */
  readonly line: number;
  /** 0-based UTF-16 column. */
  readonly character: number;
}

/**
 * The documentation of an item the last completion offered, page to
 * worker; it answers `resolve` with the Markdown or null.
 */
export interface ResolveRequest {
  readonly kind: "resolve";
  readonly id: number;
  readonly label: string;
  readonly key: readonly number[];
}

export type PositionMessage =
  | { readonly kind: "hover"; readonly id: number; readonly markdown: string | null }
  | { readonly kind: "complete"; readonly id: number; readonly items: readonly WireCompletion[] }
  | { readonly kind: "resolve"; readonly id: number; readonly markdown: string | null };

/** What a resolve request answers: no build, no files. */
export async function resolved(
  compiler: Promise<CompilerExports>,
  { id, label, key }: ResolveRequest,
): Promise<PositionMessage> {
  const { json } = compileRequest(await compiler, encodeResolve(label, key));
  return { kind: "resolve", id, markdown: json.documentation ?? null };
}

/** What `request` answers; a refused request answers null or no items. */
export async function answer(
  compiler: Promise<CompilerExports>,
  { kind, id, project, file, line, character }: PositionRequest,
): Promise<PositionMessage> {
  const goal = kind === "hover" ? GOAL.hover : GOAL.complete;
  const { json } = compileRequest(
    await compiler,
    encodePosition(goal, project.files, file, { line, character }),
  );
  return kind === "hover"
    ? { kind, id, markdown: json.hover ?? null }
    : { kind, id, items: json.completion ?? [] };
}
