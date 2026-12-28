// Runs the module `argv[3]` on the host `argv[2]`, `host/core.ts`, whose paths have
// the separator `argv[4]`, and prints what came of it as JSON.
import { readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';
const { createCoreHost } = await import(pathToFileURL(process.argv[2]));
const module = new WebAssembly.Module(readFileSync(process.argv[3]));
let out = '';
let err = '';
const host = createCoreHost(
  { out: (t) => { out += t; }, err: (t) => { err += t; } },
  { module, grants: { Console: true, Clock: true } },
  { sep: process.argv[4], providers: () => ({ traits: {} }) },
);
const dialect = host.imports['hd:rt'].path_is_windows;
let asked = 0;
host.imports['hd:rt'].path_is_windows = () => {
  asked += 1;
  return dialect();
};
try {
  const instance = new WebAssembly.Instance(module, host.imports);
  const { status } = await host.run(instance, 'hd.init', 'hd.poll');
  // The program is over, so there is nothing to cancel.
  instance.exports['hd.cancel']?.();
  const polls = instance.exports['hd.all_polls']?.value ?? null;
  process.stdout.write(JSON.stringify({ status, out, err, asked, polls }));
} finally { host.close(); }
