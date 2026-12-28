// Runs a module that `src/counting.hd` gave a counter on Node, and prints the
// counter and how often it asked for the seed of its maps, then what the module
// printed: `node counted.ts HOST_CORE_TS MODULE [SEED]`.
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const [core, wasm, seed] = process.argv.slice(2) as [string, string, string?];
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
const runtime = host.imports["hd:rt"];
const random: () => bigint = runtime.hash_seed;
let asked = 0;
runtime.hash_seed = () => {
  asked += 1;
  return seed === undefined ? random() : BigInt(seed);
};
try {
  const instance = new WebAssembly.Instance(module, host.imports);
  const { status } = await host.run(instance, "hd.init", "hd.poll");
  if (status !== 0) {
    throw Error(`status ${status}: ${err}`);
  }
  const { value } = instance.exports["counted"] as WebAssembly.Global;
  process.stdout.write(`${value} ${asked}\n${out}`);
} finally {
  host.close();
}
