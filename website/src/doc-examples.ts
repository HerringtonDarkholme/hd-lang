// Check each distinct input once with the exact compiler and std shipped by
// the site. Reading a page should need neither WebAssembly nor a worker.
import { existsSync } from "node:fs";
import { readFile, readdir, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { decompress } from "fzstd";
import {
  exampleInput,
  granted,
  runnable,
  type Example,
} from "../../crates/hd_command/doc-ui/src/examples.ts";
import { instantiateCompiler } from "../playground/src/compiler-host.ts";
import {
  compileRequest,
  encodeReplStart,
  encodeReplInput,
  STATUS,
  type CompilerExports,
} from "../playground/src/compiler-wire.ts";

type LinkResult = boolean | { diagnostic: string };

function links(compiler: CompilerExports, input: string): LinkResult {
  if (compileRequest(compiler, encodeReplStart({})).status !== STATUS.ok) {
    return false;
  }
  const built = compileRequest(compiler, encodeReplInput(input));
  if (built.status !== STATUS.ok || !built.wasm.length) {
    const code = built.json.diagnostics?.find((item) => item.severity === "error")?.code;
    return code ? { diagnostic: code } : false;
  }
  const imports = WebAssembly.Module.imports(
    new WebAssembly.Module(built.wasm as Uint8Array<ArrayBuffer>),
  );
  return granted(
    imports
      .map((item) => item.module)
      .filter((name) => name !== "hd:rt" && name !== "hd:prim")
      .map((name) => (name.startsWith("hd:") ? name.slice(3) : "")),
  );
}

// The dev server rebuilds on every edit. Keep only the last build's
// results, keyed by the complete input and the actual compiler assets.
let previous: { wasm: Buffer; std: string; results: Map<string, LinkResult> } | undefined;

export async function exampleChecker(assets: string) {
  if (!existsSync(assets)) {
    return undefined;
  }
  // cost: scan only the playground assets once per build.
  const files = await readdir(assets);
  const std = files.find((name) => /^hd-std-[0-9a-f]{64}\.bundle$/.test(name));
  if (!std || !files.includes("hd_web.wasm.zst")) {
    return undefined;
  }
  const wasm = await readFile(join(assets, "hd_web.wasm.zst"));
  const prior = previous?.std === std && previous.wasm.equals(wasm) ? previous.results : undefined;
  const cache = new Map<string, LinkResult>();
  previous = { wasm, std, results: cache };
  const { instance } = await instantiateCompiler(
    decompress(wasm) as Uint8Array<ArrayBuffer>,
    await readFile(join(assets, std)),
  );
  return (example: Example): boolean => {
    delete example.diagnostic;
    if (!runnable(example)) {
      return false;
    }
    const input = exampleInput(example);
    let ok = cache.get(input);
    if (ok === undefined) {
      ok = prior?.get(input) ?? links(instance.exports as unknown as CompilerExports, input);
      cache.set(input, ok);
    }
    if (typeof ok === "object") {
      example.diagnostic = ok.diagnostic;
      return false;
    }
    return ok;
  };
}

export async function checkDocExamples(dir: string, assets: string): Promise<void> {
  const check = await exampleChecker(assets);
  if (!check) {
    return;
  }
  // cost: one walk of generated page data, one link per distinct new input.
  for (const file of await readdir(dir, { recursive: true })) {
    if (!file.endsWith(".json") || file.startsWith("search/")) {
      continue;
    }
    const path = join(dir, file);
    const data = JSON.parse(await readFile(path, "utf8"));
    if (!data.examples?.length) {
      continue;
    }
    for (const example of data.examples) {
      if (check(example)) {
        example.linked = true;
      }
    }
    await writeFile(path, JSON.stringify(data));
  }
}
