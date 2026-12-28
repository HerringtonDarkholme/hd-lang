// Runs the module `argv[3]` of `src/counting.hd` on the host `argv[2]`,
// `host/core.ts`, and prints its counter and how often it asked for the seed of
// its maps, then what it printed. The seed is `argv[4]`, if there is one.
import { readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';
const { createCoreHost } = await import(pathToFileURL(process.argv[2]));
const module = new WebAssembly.Module(readFileSync(process.argv[3]));
let out = '';
let err = '';
const print = { out: (t) => { out += t; }, err: (t) => { err += t; } };
const host = createCoreHost(print, { module, grants: { Console: true } });
const random = host.imports['hd:rt'].hash_seed;
let asked = 0;
host.imports['hd:rt'].hash_seed = () => {
  asked += 1;
  return process.argv[4] === undefined ? random() : BigInt(process.argv[4]);
};
try {
  const instance = new WebAssembly.Instance(module, host.imports);
  const { status } = await host.run(instance, 'hd.init', 'hd.poll');
  if (status !== 0) throw Error(`status ${status}: ${err}`);
  process.stdout.write(`${instance.exports.counted.value} ${asked}\n${out}`);
} finally { host.close(); }
