import { readCompilerStd } from "./std-assets.ts";
import { existsSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";

import { instantiateCompilerModule } from "../playground/src/compiler-host.ts";

import { syntaxDiagnosticCodes } from "./syntax-diagnostics.ts";
import {
  compileRequest,
  type CompilerExports,
  encodeRequest,
  GOAL,
} from "../playground/src/compiler-wire.ts";

const REPO_DIR = resolve(import.meta.dirname, "../..");
/** The compiler wasm the playground serves; a build output (`pnpm run build:web-compiler`). */
const COMPILER_WASM = join(REPO_DIR, "website/playground/assets/hd_web.wasm");
const FILE = "src/main.hd";

let compiler: CompilerExports | undefined;
let syntaxCodes: ReadonlySet<string> | undefined;
const cache = new Map<string, boolean>();

function load(): { exports: CompilerExports; syntax: ReadonlySet<string> } {
  if (compiler === undefined) {
    if (!existsSync(COMPILER_WASM)) {
      throw new Error(
        `Missing documentation compiler ${COMPILER_WASM}; run pnpm run build:web-compiler or provide the prebuilt compiler and std assets before building the website`,
      );
    }
    const module = new WebAssembly.Module(readFileSync(COMPILER_WASM));
    compiler = instantiateCompilerModule(module, readCompilerStd())
      .exports as unknown as CompilerExports;
    syntaxCodes = syntaxDiagnosticCodes(
      readFileSync(join(REPO_DIR, "spec/README.md"), "utf8"),
      readFileSync(join(REPO_DIR, "spec/conformance/cases.tsv"), "utf8"),
      (path) => readFileSync(join(REPO_DIR, "spec/conformance", path), "utf8"),
    );
  }
  return { exports: compiler, syntax: syntaxCodes! };
}

/**
 * Whether the Rust compiler accepts `code` as a complete source file as far as
 * syntax goes: its parser reports no lexical or grammar diagnostic. Other
 * errors, such as names the block does not define, do not count. The site
 * asks the compiler wasm in this process; a CLI call per block would be slow.
 *
 * cost: one parse per distinct block, and no check of it (`GOAL.parse`).
 */
export function parsesAsHd(code: string): boolean {
  let parses = cache.get(code);
  if (parses === undefined) {
    const { exports, syntax } = load();
    const { json } = compileRequest(exports, encodeRequest({ [FILE]: code }, FILE, GOAL.parse));
    parses = !(json.diagnostics ?? []).some(({ code: name }) => name !== null && syntax.has(name));
    cache.set(code, parses);
  }
  return parses;
}
