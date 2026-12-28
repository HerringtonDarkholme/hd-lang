// Runs a module that `src/counting.hd` gave a counter on Node, and prints the
// counter, then what the module printed: `node counted.ts HOST_CORE_TS MODULE`.
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const [core, wasm] = process.argv.slice(2) as [string, string];
const { createCoreHost } = await import(pathToFileURL(core).href);
const module = new WebAssembly.Module(readFileSync(wasm));
let out = "";
let err = "";
const print = {
  out: (text: string) => {
    out += text;
  },
  err: (text: string) => {
    err += text;
  },
};
const host = createCoreHost(print, { module, grants: { Console: true } });
try {
  const instance = new WebAssembly.Instance(module, host.imports);
  const { status } = await host.run(instance, "hd.init", "hd.poll");
  if (status !== 0) {
    throw Error(`status ${status}: ${err}`);
  }
  const { value } = instance.exports["counted"] as WebAssembly.Global;
  process.stdout.write(`${value}\n${out}`);
} finally {
  host.close();
}
