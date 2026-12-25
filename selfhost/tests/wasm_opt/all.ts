// Runs every pass of `pkg.wasm_opt` on the hand-written functions, on a
// 32-bit and on a 64-bit heap, through `run.ts` (#3384). CI's check of the
// optimizer: it fails when a pass writes an invalid module, changes what a
// function does, leaves every function alone, or meets one it cannot read.
//
//     cd selfhost; node tests/wasm_opt/all.ts [FLAG OF `hd run`]..
import { spawnSync } from "node:child_process";
import { closeSync, mkdtempSync, openSync, rmSync } from "node:fs";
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
      "byte-searches",
      "empty-loops",
      "minmax",
      "shrink-frame",
      "loop-bases",
      "fill",
      "tables",
      "tail-calls",
      "rotate",
      "peel",
      "version-bounds",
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

/** Runs `passes` on `file`; gives what is wrong. */
function check(file: string, passes: string[], flags: string[]): string[] {
  const out = join(temporary, "out");
  const to = openSync(out, "w");
  const made = spawnSync(
    "hd",
    ["run", "--release", ...engine, "wasm-opt", "--", passes.join(","), join(here, file)],
    { cwd: root, stdio: ["ignore", to, "pipe"], encoding: "utf8" },
  );
  closeSync(to);
  if (made.status !== 0 || !/^refused 0$/m.test(made.stderr)) {
    return [`${file}: wasm-opt ${passes.join(",")}: status ${made.status}\n${made.stderr}`];
  }
  const ran = spawnSync(
    process.execPath,
    [join(here, "run.ts"), out, "--inputs", "40", "--fuel", "4000", ...flags],
    { stdio: ["ignore", "pipe", "inherit"], encoding: "utf8" },
  );
  process.stdout.write(`${file}\n${ran.stdout}`);
  // A pass that left every function alone has no line of totals.
  const totals = new Set(ran.stdout.split("\n").map((line) => line.split(" ", 1)[0]));
  const idle = passes.filter((pass) => !totals.has(pass));
  return [
    ...(ran.status === 0 ? [] : [`${file}: ${passes.join(",")}: see above`]),
    ...idle.map((pass) => `${file}: ${pass} changed no function`),
  ];
}

try {
  const failed = FILES.flatMap((file) =>
    GROUPS.flatMap(({ flags, passes }) => check(file, passes, flags)),
  );
  for (const why of failed) {
    console.error(`FAILED ${why}`);
  }
  process.exitCode = failed.length === 0 ? 0 : 1;
} finally {
  rmSync(temporary, { recursive: true });
}
