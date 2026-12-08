// V8 execution capability for hd benchmark drivers. HD selects fixtures,
// schedules repetitions and computes statistics; each call here activates once.
import { readFileSync } from "node:fs";
import { pathToFileURL, fileURLToPath } from "node:url";
import { createInterface } from "node:readline";
import { createHost } from "./node.ts";
let module: WebAssembly.Module | undefined;
let main: (() => unknown) | undefined;
interface RunInput {
  args?: string[];
  program?: string;
  read?: string[];
}
let input: RunInput = {};
export async function activate(
  module: WebAssembly.Module,
  warm = false,
  input: RunInput = {},
): Promise<{ ms: number; status: number; out: string; err: string; stderr: string }> {
  let out = "",
    errors = "";
  let start = warm ? performance.now() : 0;
  const host = createHost(
    {
      out: (text) => {
        if (warm) {
          out += text;
        }
      },
      err: (text) => {
        errors += text;
      },
    },
    {
      ...(warm ? { module } : {}),
      args: input.args ?? [],
      program: input.program ?? "",
      grants: { FsRead: input.read ?? [] },
    },
  );
  let ms: number, status: number;
  try {
    const instance = await WebAssembly.instantiate(module, host.imports);
    if (!warm) {
      start = performance.now();
    }
    ({ status } = await host.run(instance, "hd.init", "hd.poll"));
    ms = performance.now() - start;
  } finally {
    host.close();
  }
  if (warm) {
    ms = performance.now() - start;
  }
  if (!warm && status !== 0) {
    throw new Error(`hd case exited with status ${status}:\n${errors}`);
  }
  return { ms, status, out, err: errors, stderr: errors };
}

async function serve(): Promise<void> {
  for await (const line of createInterface({ input: process.stdin, crlfDelay: Infinity })) {
    const request = JSON.parse(line) as { op: string; path: string; input?: RunInput };
    try {
      let reply: unknown;
      if (request.op === "stop") {
        process.stdout.write("{}\n");
        break;
      } else if (request.op === "compile") {
        module = await WebAssembly.compile(readFileSync(request.path));
        input = request.input ?? {};
        reply = {};
      } else if (request.op === "load-js") {
        const loaded = await import(pathToFileURL(request.path).href);
        if (typeof loaded.main !== "function") {
          throw new Error(`${request.path} must export function main()`);
        }
        main = loaded.main;
        reply = {};
      } else if (request.op === "js") {
        if (!main) {
          throw new Error("no JS main loaded");
        }
        const start = performance.now();
        main();
        reply = { ms: performance.now() - start };
      } else if (request.op === "wasm" || request.op === "warm") {
        if (!module) {
          throw new Error("no Wasm module compiled");
        }
        reply = await activate(module, request.op === "warm", input);
      } else {
        throw new Error(`unknown benchmark capability ${request.op}`);
      }
      process.stdout.write(JSON.stringify(reply) + "\n");
    } catch (error) {
      process.stdout.write(JSON.stringify({ error: String(error) }) + "\n");
    }
  }
}
if (process.argv[1] === fileURLToPath(import.meta.url)) {
  await serve();
}
