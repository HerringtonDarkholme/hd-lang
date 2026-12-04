// Capture raw counter exports from the existing Node runner. HD decodes bits.
import { writeSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
const original = WebAssembly.instantiate;
let instance: WebAssembly.Instance | undefined;
WebAssembly.instantiate = (async (...args: Parameters<typeof original>) => {
  const result = (await Reflect.apply(original, WebAssembly, args)) as
    | WebAssembly.Instance
    | WebAssembly.WebAssemblyInstantiatedSource;
  instance = result instanceof WebAssembly.Instance ? result : result.instance;
  return result;
}) as typeof original;
process.on("exit", () => {
  const exports = instance?.exports ?? {};
  const retained = exports["hd.retained"] as (() => bigint) | undefined;
  const released = exports["hd.released"] as (() => bigint) | undefined;
  writeSync(
    2,
    "PROBE " +
      JSON.stringify(
        retained && released ? { retained: String(retained()), released: String(released()) } : {},
      ) +
      "\n",
  );
});
const runner = join(dirname(fileURLToPath(import.meta.url)), "run.ts");
process.argv = [process.argv[0]!, runner, ...process.argv.slice(2)];
await import(pathToFileURL(runner).href);
