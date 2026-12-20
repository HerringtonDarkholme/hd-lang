// The worker side of the editor's hover: one hover request to the compiler
// wasm (goal 8, crates/hd_web/src/wire.rs), answered by the language
// server `hd lsp` runs (crates/hd_web/src/lsp.rs). Positions are UTF-16
// code units, the protocol's default encoding and CodeMirror's.

import { compileRequest, encodeHover, type CompilerExports } from "./compiler-wire.ts";
import type { Project } from "./project.ts";

/** A hover's request, page to worker; it answers `hover` with the Markdown or null. */
export interface HoverRequest {
  readonly kind: "hover";
  readonly id: number;
  readonly project: Project;
  readonly file: string;
  /** 0-based line. */
  readonly line: number;
  /** 0-based UTF-16 column. */
  readonly character: number;
}

export interface HoverMessage {
  readonly kind: "hover";
  readonly id: number;
  readonly markdown: string | null;
}

/** The Markdown `request` answers, or null at no name or on a refused request. */
export async function hover(
  compiler: Promise<CompilerExports>,
  { project, file, line, character }: HoverRequest,
): Promise<string | null> {
  const { json } = compileRequest(
    await compiler,
    encodeHover(project.files, file, line, character),
  );
  return json.hover ?? null;
}
