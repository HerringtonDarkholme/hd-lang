// Runs a module on Node with a host whose paths have the separator SEP, and prints
// what came of it as JSON, for `tests/guest.hd`:
// `node guest.ts HOST_CORE_TS MODULE SEP`.
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const [core, wasm, sep] = process.argv.slice(2) as [string, string, string];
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
const host = createCoreHost(
  print,
  { module, grants: { Console: true, Clock: true } },
  { sep, providers: () => ({ traits: {} }) },
);
const runtime = host.imports["hd:rt"];
const dialect: () => number = runtime.path_is_windows;
let asked = 0;
runtime.path_is_windows = () => {
  asked += 1;
  return dialect();
};
try {
  const instance = new WebAssembly.Instance(module, host.imports);
  const { status } = await host.run(instance, "hd.init", "hd.poll");
  // The program is over, so there is nothing to cancel.
  const cancel = instance.exports["hd.cancel"] as (() => void) | undefined;
  cancel?.();
  const counter = instance.exports["hd.all_polls"] as WebAssembly.Global | undefined;
  const polls = counter?.value ?? null;
  process.stdout.write(JSON.stringify({ status, out, err, asked, polls }));
} finally {
  host.close();
}
