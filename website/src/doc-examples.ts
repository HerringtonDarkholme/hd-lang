// Check each distinct input once with the exact compiler and std shipped by
// the site. Reading a page should need neither WebAssembly nor a worker.
import { once } from "node:events";
import { existsSync } from "node:fs";
import { readFile, readdir, writeFile } from "node:fs/promises";
import { availableParallelism } from "node:os";
import { join } from "node:path";
import { isMainThread, parentPort, Worker, workerData } from "node:worker_threads";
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

interface Assets {
  readonly wasm: Uint8Array<ArrayBuffer>;
  readonly std: Uint8Array<ArrayBuffer>;
}

/**
 * Links each of `inputs`, on a thread per core. Each thread holds a compiler
 * and takes the next input when it has linked one. Few inputs start fewer
 * threads.
 *
 * cost: one link per input, about 130 ms, over the threads; one compiler each,
 * which spends 2 s on std first.
 */
async function linkAll(assets: Assets, inputs: readonly string[]): Promise<LinkResult[]> {
  const results: LinkResult[] = [];
  let next = 0;
  const run = async (): Promise<void> => {
    const worker = new Worker(new URL(import.meta.url), { workerData: assets });
    try {
      while (next < inputs.length) {
        const index = next;
        next += 1;
        // `once` fails when the thread does.
        const linked = once(worker, "message");
        worker.postMessage(inputs[index]);
        [results[index]] = await linked;
      }
    } finally {
      await worker.terminate();
    }
  };
  const threads = Math.min(availableParallelism(), Math.ceil(inputs.length / 16));
  await Promise.all(Array.from({ length: threads }, run));
  return results;
}

if (!isMainThread && parentPort) {
  const port = parentPort;
  const { wasm, std } = workerData as Assets;
  const compiler = instantiateCompiler(wasm, std);
  port.on("message", async (input: string) => {
    const { instance } = await compiler;
    port.postMessage(links(instance.exports as unknown as CompilerExports, input));
  });
}

/**
 * Whether each of `examples` can run on the page; one that cannot is given its
 * diagnostic. Undefined without a playground build in `assets`.
 */
export async function checkExamples(
  assets: string,
  examples: readonly Example[],
): Promise<boolean[] | undefined> {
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
  const results = new Map<string, LinkResult>();
  previous = { wasm, std, results };
  const inputs = new Set(examples.filter((example) => runnable(example)).map(exampleInput));
  const fresh: string[] = [];
  for (const input of inputs) {
    const known = prior?.get(input);
    if (known === undefined) {
      fresh.push(input);
    } else {
      results.set(input, known);
    }
  }
  if (fresh.length > 0) {
    const linked = await linkAll(
      {
        wasm: decompress(wasm) as Uint8Array<ArrayBuffer>,
        std: await readFile(join(assets, std)),
      },
      fresh,
    );
    fresh.forEach((input, index) => results.set(input, linked[index]!));
  }
  return examples.map((example) => {
    delete example.diagnostic;
    const ok = runnable(example) && results.get(exampleInput(example))!;
    if (typeof ok === "object") {
      example.diagnostic = ok.diagnostic;
      return false;
    }
    return ok;
  });
}

export async function checkDocExamples(dir: string, assets: string): Promise<void> {
  // cost: one walk of generated page data, one link per distinct new input.
  const pages: { path: string; data: { examples: (Example & { linked?: boolean })[] } }[] = [];
  for (const file of await readdir(dir, { recursive: true })) {
    if (!file.endsWith(".json") || file.startsWith("search/")) {
      continue;
    }
    const path = join(dir, file);
    const data = JSON.parse(await readFile(path, "utf8"));
    if (data.examples?.length) {
      pages.push({ path, data });
    }
  }
  const examples = pages.flatMap((page) => page.data.examples);
  const linked = await checkExamples(assets, examples);
  if (!linked) {
    return;
  }
  examples.forEach((example, index) => {
    if (linked[index]) {
      example.linked = true;
    }
  });
  for (const { path, data } of pages) {
    await writeFile(path, JSON.stringify(data));
  }
}
