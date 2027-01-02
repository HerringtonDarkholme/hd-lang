// What Node runs first, in the program's thread and in each other: the
// module `__module` of the host, from `host.js` (`scripts/ship-host.ts` puts
// this in the file of each module that Node starts).
//
// `hd` writes the host once, into its cache, where each version has a
// directory of its own (`selfhost/src/unified/node_host.hd`). Where the
// directory has one called `code`, this keeps V8's code of the host there:
// that of every function the run called, where Node's own compile cache
// (`module.enableCompileCache`) has only what V8 compiled before the first
// call.
//
// A file there is named by its module and V8's own tag, which has its
// version, its flags and the processor's features. V8 checks the tag again,
// and runs what it reads: so only the user's own private file counts, and it
// has reached the disk before it has its name.
//
// A version of the host goes 30 days after its last use, and whoever clears
// the cache may take it from a program that runs: a thread or a process that
// starts later has its file written again (`fileOf`).
//
// cost: one file read, and one written by the first run of a version; the
// first run of a day also marks it.
import {
  closeSync,
  existsSync,
  fstatSync,
  mkdirSync,
  openSync,
  readdirSync,
  readFileSync,
  renameSync,
  rmSync,
  statSync,
  utimesSync,
  writeFileSync,
} from "node:fs";
import { basename, dirname } from "node:path";
import { pathToFileURL } from "node:url";
import { cachedDataVersionTag, setFlagsFromString } from "node:v8";
import { Script } from "node:vm";

declare const __module: string;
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

const DAY_MS = 24 * 60 * 60 * 1000;
const directory = `${__dirname}/code`;
const kept = `${directory}/${basename(__filename, ".cjs")}-${cachedDataVersionTag()}`;

function readKept(): Buffer | undefined {
  let fd = -1;
  try {
    fd = openSync(kept, "r");
    const { uid, mode, mtimeMs } = fstatSync(fd);
    const own = process.platform === "win32" || (uid === process.geteuid!() && !(mode & 0o77));
    if (own && Date.now() - mtimeMs > DAY_MS) {
      utimesSync(kept, new Date(), new Date());
    }
    return own ? readFileSync(fd) : undefined;
  } catch {
    return undefined;
  } finally {
    if (fd >= 0) {
      closeSync(fd);
    }
  }
}

// Whether nothing used the version of the host in `path` for so long.
function unused(path: string): boolean {
  const code = `${path}/code`;
  const used = [code, ...readdirSync(code).map((name) => `${code}/${name}`)];
  return used.every((name) => Date.now() - statSync(name).mtimeMs > 30 * DAY_MS);
}

// Nothing is wrong if it cannot write there, or if another run does too.
function keep(script: Script): void {
  const written = `${kept}-${process.pid}-${process.hrtime.bigint()}`;
  try {
    writeFileSync(written, script.createCachedData(), { flag: "wx", flush: true, mode: 0o600 });
    renameSync(written, kept);
    for (const name of readdirSync(dirname(__dirname))) {
      const version = `${dirname(__dirname)}/${name}`;
      if (unused(version)) {
        rmSync(version, { recursive: true });
      }
    }
  } catch {
    rmSync(written, { force: true });
  }
}

const filename = `${__dirname}/host.js`;
const own = readFileSync(__filename, "latin1");
const body = readFileSync(filename, "latin1");
const cachedData = readKept();
// The host is ASCII. What stands before it adds no line.
const text = `(function (require, module, fileOf, load) {${body}\n})`;
const script = new Script(text, { filename, cachedData });
if (existsSync(directory) && (cachedData === undefined || script.cachedDataRejected)) {
  process.on("exit", () => keep(script));
}

// The file by which Node starts `module` of the host as another thread or
// process, as a URL.
function fileOf(module: string): string {
  const path = `${__dirname}/${module.slice(0, -3)}-thread.cjs`;
  for (const [file, content] of [
    [filename, body],
    [
      path,
      own.replace(
        /^const __module.*$/m,
        () => `const __module = ${JSON.stringify(module)}, __thread = true;`,
      ),
    ],
  ]) {
    if (!existsSync(file)) {
      mkdirSync(__dirname, { recursive: true });
      const written = `${file}-${process.pid}-${process.hrtime.bigint()}`;
      writeFileSync(written, content, { mode: 0o600 });
      renameSync(written, file);
    }
  }
  return pathToFileURL(path).href;
}

const host = { exports: (name: string): unknown => name };
// A script has no `import` of its own without a warning that it is experimental.
const load = (name: string): Promise<unknown> => import(name);
script.runInThisContext()(require, host, fileOf, load);
module.exports = host.exports(__module);
