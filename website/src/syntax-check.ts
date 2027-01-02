import { readCompiler } from "./std-assets.ts";
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";

import { startCompiler } from "../playground/src/compiler-host.ts";

import { syntaxDiagnosticCodes } from "./syntax-diagnostics.ts";
import { type Compiler, encodeRequest, GOAL } from "../playground/src/compiler-wire.ts";

const REPO_DIR = resolve(import.meta.dirname, "../..");
const FILE = "src/main.hd";

let compiler: Compiler | undefined;
let syntaxCodes: ReadonlySet<string> | undefined;
const cache = new Map<string, boolean>();

function load(): { compiler: Compiler; syntax: ReadonlySet<string> } {
  if (compiler === undefined) {
    // The compiler the playground serves (`pnpm run build:web-compiler`).
    const { module, std } = readCompiler();
    compiler = startCompiler(new WebAssembly.Module(module), std);
    syntaxCodes = syntaxDiagnosticCodes(
      readFileSync(join(REPO_DIR, "spec/README.md"), "utf8"),
      readFileSync(join(REPO_DIR, "spec/conformance/cases.tsv"), "utf8"),
      (path) => readFileSync(join(REPO_DIR, "spec/conformance", path), "utf8"),
    );
  }
  return { compiler, syntax: syntaxCodes! };
}

/**
 * Whether the compiler accepts `code` as a complete source file as far as
 * syntax goes: its parser reports no lexical or grammar diagnostic. Other
 * errors, such as names the block does not define, do not count. The site
 * asks the compiler wasm in this process; a CLI call per block would be slow.
 *
 * cost: one parse per distinct block, and no check of it (`GOAL.parse`).
 */
export function parsesAsHd(code: string): boolean {
  let parses = cache.get(code);
  if (parses === undefined) {
    const { compiler, syntax } = load();
    const { json } = compiler.compile(encodeRequest({ [FILE]: code }, FILE, GOAL.parse));
    parses = !(json.diagnostics ?? []).some(({ code: name }) => name !== null && syntax.has(name));
    cache.set(code, parses);
  }
  return parses;
}
