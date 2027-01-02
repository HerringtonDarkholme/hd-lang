// What Node runs first, in the program's thread and in each other: the
// module `__module` of the host, from `host.js` (`scripts/ship-host.ts` puts
// this in the file of each module that Node starts).
//
// It keeps V8's code of the host between runs: that of every function the
// run called, where Node's own compile cache (`module.enableCompileCache`)
// has only what V8 compiled before the first call. Each run has the host in
// a directory of its own, whose link `code` goes to one place in the cache
// of `hd`. Without the link nothing is kept.
//
// A file there is named by its module, the text of the host (`__host`) and
// V8's own tag, which has its version, its flags and the processor's
// features. V8 checks the tag again, and runs what it reads: so only the
// user's own private file counts, and it has reached the disk before it has
// its name.
//
// cost: one file read, and one written by the first run of a version.
import {
  closeSync,
  fstatSync,
  openSync,
  readdirSync,
  readFileSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { cachedDataVersionTag, setFlagsFromString } from "node:v8";
import { Script } from "node:vm";

declare const __module: string;
declare const __host: string;
declare const __thread: boolean;

// The flags that `hd` gives Node are for the start of V8 (`flags` of
// `selfhost/src/unified/node.hd`): this thread's stack and its young
// generation have their size by now. V8 refuses code that was compiled
// under other flags, that of Node's builtins too, so they go back to V8's
// defaults.
if (!__thread) {
  setFlagsFromString("--stack-size=984");
  setFlagsFromString("--min-semi-space-size=0");
}

// A version that nothing wrote for so long goes; one still in use is
// compiled and written again.
const KEPT_MS = 30 * 24 * 60 * 60 * 1000;
const directory = `${__dirname}/code`;
const kept = `${directory}/${__module.slice(0, -3)}-${__host}-${cachedDataVersionTag()}`;

function readKept(): Buffer | undefined {
  let fd = -1;
  try {
    fd = openSync(kept, "r");
    const { uid, mode } = fstatSync(fd);
    const own = process.platform === "win32" || (uid === process.geteuid!() && !(mode & 0o77));
    return own ? readFileSync(fd) : undefined;
  } catch {
    return undefined;
  } finally {
    if (fd >= 0) {
      closeSync(fd);
    }
  }
}

// Nothing is wrong if it cannot write there, or if another run does too.
function keep(script: Script): void {
  const written = `${kept}-${process.pid}-${process.hrtime.bigint()}`;
  try {
    writeFileSync(written, script.createCachedData(), { flag: "wx", flush: true, mode: 0o600 });
    renameSync(written, kept);
    for (const name of readdirSync(directory)) {
      const path = `${directory}/${name}`;
      if (Date.now() - statSync(path).mtimeMs > KEPT_MS) {
        rmSync(path);
      }
    }
  } catch {
    rmSync(written, { force: true });
  }
}

const filename = `${__dirname}/host.js`;
const cachedData = readKept();
// The host is ASCII. What stands before it adds no line.
const text = `(function (require, module, __dirname, load) {${readFileSync(filename, "latin1")}\n})`;
const script = new Script(text, { filename, cachedData });
if (cachedData === undefined || script.cachedDataRejected) {
  process.on("exit", () => keep(script));
}
const host = { exports: (name: string): unknown => name };
// A script has no `import` of its own without a warning that it is experimental.
const load = (name: string): Promise<unknown> => import(name);
script.runInThisContext()(require, host, __dirname, load);
module.exports = host.exports(__module);
