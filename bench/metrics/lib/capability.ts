// What the `hd` under test offers, found from its documented help text and
// from what its runs write. Pillar 2 metrics use these probes to report
// `n/a` for a feature this hd lacks. Each probe runs once per hd command.

import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { freshCache, type HdCommand, runHd, runProblem } from "./hd.ts";
import { listTree, makeTempDir } from "./tmp.ts";
import { materialize } from "./gen.ts";

// Transitional shared memo for the sequential native controller and remaining
// TS measurements. This directory lives only for one suite, never across runs.
let memoDirectory: string | undefined;
export function setCapabilityMemo(directory: string): void {
  memoDirectory = directory;
}
async function shared<Probe>(
  hd: HdCommand,
  key: string,
  produce: () => Promise<Probe>,
  codec: { decode: (value: unknown) => Probe; encode: (value: Probe) => unknown },
): Promise<Probe> {
  if (!memoDirectory) {
    return produce();
  }
  const file = join(memoDirectory, `${key}.json`);
  // cost: exactly one named file lookup; no cache directory scan.
  if (existsSync(file)) {
    const saved = JSON.parse(readFileSync(file, "utf8")) as {
      hd: string;
      value: unknown;
      error: string | null;
    };
    if (saved.hd === hd.display) {
      if (saved.error !== null) {
        throw new Error(saved.error);
      }
      return codec.decode(saved.value);
    }
  }
  mkdirSync(memoDirectory, { recursive: true });
  try {
    const value = await produce();
    writeFileSync(
      file,
      JSON.stringify({ hd: hd.display, value: codec.encode(value), error: null }),
    );
    return value;
  } catch (error) {
    writeFileSync(
      file,
      JSON.stringify({
        hd: hd.display,
        value: null,
        error: error instanceof Error ? error.message : String(error),
      }),
    );
    throw error;
  }
}

/** The commands whose help text the probes read. */
const HELP_COMMANDS = ["check", "test", "build", "clean", "cache gc", "add", "fetch", "repl"];

const helpTexts = new Map<string, Promise<{ readonly all: string; readonly check: string }>>();

/**
 * The text of `hd help` and of `hd help COMMAND` for the commands the
 * probes read; a command whose help fails adds nothing. `check` is the
 * text of `hd help check` alone.
 */
export function helpText(hd: HdCommand): Promise<{ readonly all: string; readonly check: string }> {
  let found = helpTexts.get(hd.display);
  if (!found) {
    found = shared(
      hd,
      "help",
      async () => {
        const cwd = makeTempDir("help");
        const texts: string[] = [];
        let check = "";
        for (const command of [undefined, ...HELP_COMMANDS]) {
          const result = await runHd(hd, command ? ["help", command] : ["help"], {
            cwd,
            timeoutMs: 30_000,
          });
          if (result.status !== 0) {
            continue;
          }
          texts.push(result.stdout);
          if (command === "check") {
            check = result.stdout;
          }
        }
        return { all: texts.join("\n"), check };
      },
      { decode: (value) => value as { all: string; check: string }, encode: (value) => value },
    );
    helpTexts.set(hd.display, found);
  }
  return found;
}

/** How to run `hd check` with a given number of threads. */
export interface ThreadControl {
  /** The flag or variable, for a report. */
  readonly name: string;
  readonly args: (threads: number) => string[];
  readonly env: (threads: number) => Record<string, string>;
  /** The control to use when this one is a flag the hd rejects. */
  readonly fallback?: ThreadControl;
}

/**
 * The documented thread control of `hd check`: a `--jobs`, `--threads` or
 * `-j` flag in `hd help check`, else an `HD_THREADS`, `HD_JOBS` or
 * `HD_PARALLELISM` variable named in any help text. The flag comes first
 * because it is the documented command-line control; an older hd lists a
 * flag it rejects, so the variable stays as `fallback`. Undefined when none
 * is documented.
 */
export function findThreadControl(checkHelp: string, allHelp: string): ThreadControl | undefined {
  const name = /\b(HD_(?:THREADS|JOBS|PARALLELISM|NUM_THREADS))\b/.exec(allHelp)?.[1];
  const variable: ThreadControl | undefined = name
    ? { name, args: () => [], env: (threads) => ({ [name]: String(threads) }) }
    : undefined;
  const named = (pattern: string) =>
    new RegExp(`(?:^|\\s)(${pattern})(?=[\\s=,]|$)`, "m").exec(checkHelp)?.[1];
  const flag = named("--jobs|--threads") ?? named("-j");
  if (flag) {
    return {
      name: flag,
      args: (threads) => (flag === "-j" ? [`-j${threads}`] : [`${flag}=${threads}`]),
      env: () => ({}),
      ...(variable ? { fallback: variable } : {}),
    };
  }
  return variable;
}

/** Where a compilation cache lives, as found by `findCompileCache`. */
export interface CompileCache {
  /** `HD_CACHE`, or `package` for files the check wrote inside the package. */
  readonly where: "HD_CACHE" | "package";
  /** The paths the check wrote, relative to that directory. */
  readonly paths: readonly string[];
}

const compileCaches = new Map<string, Promise<CompileCache | string | undefined>>();

/**
 * Whether `hd check` keeps a compilation cache: the files a check of the
 * small package writes under a fresh `HD_CACHE`, or inside the package.
 * The package has no dependencies, so nothing there is a fetched version.
 * Returns undefined when the check writes nothing, and a reason when the
 * check fails.
 */
export function findCompileCache(hd: HdCommand): Promise<CompileCache | string | undefined> {
  let found = compileCaches.get(hd.display);
  if (!found) {
    found = shared(
      hd,
      "compile",
      async () => {
        const { dir, pkg } = materialize("small", "compile-cache-probe");
        const env = freshCache();
        const result = await runHd(hd, ["check"], { cwd: dir, env, timeoutMs: 60_000 });
        const problem = runProblem(result, 60_000, "the cache probe's hd check");
        if (problem) {
          return problem;
        }
        const cached = listTree(env.HD_CACHE!);
        if (cached.length) {
          return { where: "HD_CACHE", paths: cached };
        }
        const written = listTree(dir).filter((path) => !pkg.files.has(path));
        if (written.length) {
          return { where: "package", paths: written };
        }
        return undefined;
      },
      {
        decode: (value) => {
          const saved = value as { where: string; paths: string[]; problem: string | null };
          return (
            saved.problem ??
            (saved.where
              ? { where: saved.where as CompileCache["where"], paths: saved.paths }
              : undefined)
          );
        },
        encode: (value) => ({
          where: typeof value === "object" ? value.where : "",
          paths: typeof value === "object" ? value.paths : [],
          problem: typeof value === "string" ? value : null,
        }),
      },
    );
    compileCaches.set(hd.display, found);
  }
  return found;
}
