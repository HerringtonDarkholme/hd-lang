// Runs every pass of `pkg.wasm_opt` on the hand-written functions, on a
// 32-bit and on a 64-bit heap, through `run.ts` (#3384). CI's check of the
// optimizer: it fails when a pass writes an invalid module, changes what a
// function does, leaves every function alone, or meets one it cannot read.
//
//     cd selfhost; node tests/wasm_opt/all.ts [FLAG OF `hd run`]..
import { spawn } from "node:child_process";
import { closeSync, mkdtempSync, openSync, rmSync } from "node:fs";
import { text } from "node:stream/consumers";
import { tmpdir } from "node:os";
import { join } from "node:path";

/** Lists of passes with how `run.ts` makes a count for them (its header). */
const GROUPS: { flags: string[]; passes: string[] }[] = [
  {
    flags: [],
    passes: [
      "constant",
      "locals",
      "blocks",
      "last-blocks",
      "coalesce",
      "count-pairs",
      "static-counts",
      "quiet",
      "buried-drops",
      "minmax",
      "shrink-frame",
      "loop-bases",
      "tables",
      "tail-calls",
      "rotate",
    ],
  },
  { flags: ["--counts", "1"], passes: ["inline-counts", "count-tests"] },
  { flags: ["--counts", "1", "--tracing", "0"], passes: ["optimize", "optimize-calls"] },
];
const FILES = ["cases.txt", "cases64.txt"];
const here = import.meta.dirname;
const root = join(here, "../..");
const engine = process.argv.slice(2);

const temporary = mkdtempSync(join(tmpdir(), "wasm-opt-"));

/** Runs `command`; what it wrote, except what went to the file `to`. */
async function run(
  command: string,
  args: string[],
  to?: number,
): Promise<{ status: number | null; stdout: string; stderr: string }> {
  const child = spawn(command, args, { cwd: root, stdio: ["ignore", to ?? "pipe", "pipe"] });
  const status = new Promise<number | null>((resolve, reject) => {
    child.once("error", reject);
    child.once("close", resolve);
  });
  const [stdout, stderr] = await Promise.all([
    child.stdout ? text(child.stdout) : "",
    child.stderr ? text(child.stderr) : "",
  ]);
  return { status: await status, stdout, stderr };
}

/** Runs `passes` on `file`, with `out` for the module; gives what is wrong. */
async function check(
  out: string,
  file: string,
  passes: string[],
  flags: string[],
): Promise<string[]> {
  const to = openSync(out, "w");
  const made = await run(
    "hd",
    ["run", "--release", ...engine, "wasm-opt", "--", passes.join(","), join(here, file)],
    to,
  );
  closeSync(to);
  if (made.status !== 0) {
    return [`${file}: wasm-opt ${passes.join(",")}: status ${made.status}\n${made.stderr}`];
  }
  const ran = await run(process.execPath, [
    join(here, "run.ts"),
    out,
    "--inputs",
    "40",
    "--fuel",
    "4000",
    ...flags,
  ]);
  process.stderr.write(ran.stderr);
  process.stdout.write(`${file}\n${ran.stdout}`);
  // A pass that left every function alone has no line of totals, or, as the only
  // one, whose line does not name it, one of no change.
  const totals = new Set(ran.stdout.split("\n").map((line) => line.split(" ", 1)[0]));
  const idle = passes.length === 1
    ? passes.filter(() => !/"changed":[1-9]/.test(ran.stdout))
    : passes.filter((pass) => !totals.has(pass));
  return [
    ...(ran.status === 0 ? [] : [`${file}: ${passes.join(",")}: see above`]),
    ...idle.map((pass) => `${file}: ${pass} changed no function`),
  ];
}

try {
  const checks = FILES.flatMap((file) => GROUPS.map((group) => ({ file, ...group })));
  const start = (at: number): Promise<string[]> => {
    const { file, passes, flags } = checks[at]!;
    return check(join(temporary, `out${at}`), file, passes, flags);
  };
  // The first one also compiles wasm-opt, which the others then find built.
  // cost: one compile, the time of the first run, and of the longest after it.
  const first = await start(0);
  const others = await Promise.all(checks.slice(1).map((_, at) => start(at + 1)));
  const found = [first, ...others];
  const failed = found.flat();
  for (const why of failed) {
    console.error(`FAILED ${why}`);
  }
  process.exitCode = failed.length === 0 ? 0 : 1;
} finally {
  rmSync(temporary, { recursive: true });
}
