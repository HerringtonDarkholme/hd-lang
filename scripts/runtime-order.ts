// Writes `crates/hd_host/src/bin/static_runtime/start.ld`: the functions that
// the start of a program runs, for the linker to put next to each other in the
// static runtime (crates/hd_host/DESIGN.md, "Standalone executables"). Linux
// maps code 64 KiB at a time, so a program's memory and its page faults
// follow how many such windows its start reaches, and not how much it runs.
//
//   node scripts/runtime-order.ts HD     with the path of an `hd` of this
//                                        checkout; needs valgrind, and the
//                                        target x86_64-unknown-linux-musl
//
// Run it again when a start runs other functions than it did. A list that is
// out of date costs no more than a few windows: a name that matches nothing is
// ignored, and a function that it does not name stays where it was. So one
// list serves each processor.
//
// cost: one build of the runtime and a second of valgrind.
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const target = "x86_64-unknown-linux-musl";
const list = join(root, "crates/hd_host/src/bin/static_runtime/start.ld");

// No more than what most programs do: a function that only some of them run
// (the arguments' has 35 KB) moves the rest apart.
const program = `use std.console.{ConsoleInput, read_line}

pub fn main!() -> void $ Console + ConsoleInput:
    while true:
        let .Ok(.Some(line)) = read_line!() else:
            break
        println("answer \${line.len()}")
`;

type Section = { at: number; size: number; pattern: string };

/** The code sections of a linker map that have a place, by their place. */
function sections(map: string): Section[] {
  const found: Section[] = [];
  const row = /^ (\.text\S*)\s+0x([0-9a-f]+)\s+0x([0-9a-f]+) (.+)$/gm;
  for (const [, name = "", at = "", size = "", file = ""] of map.matchAll(row)) {
    const section = { at: parseInt(at, 16), size: parseInt(size, 16) };
    if (section.at === 0 || section.size === 0) {
      continue;
    }
    const named = pattern(name, file);
    if (named !== undefined) {
      found.push({ ...section, pattern: named });
    }
  }
  return found.sort((one, other) => one.at - other.at);
}

/** What names a section in every build: a name in Rust has the hash of each
 * crate, which is another for each target and version. A function of musl in
 * assembly has the name of its object. The C library's own start, which is no
 * member of a library, has none and stays where it is. */
function pattern(name: string, file: string): string | undefined {
  if (name !== ".text") {
    return `*(${name.replace(/Cs[0-9A-Za-z]+_/g, "Cs*_").replace(/\.llvm\.\d+$/, "*")})`;
  }
  const member = /\((.+)\)$/.exec(file)?.[1];
  return member === undefined ? undefined : `*:${member}(.text)`;
}

/** The addresses that a profile of callgrind has costs for in `object`. */
function ran(profile: string, object: string): Set<number> {
  const names = new Map<string, string>();
  const all = new Set<number>();
  let at = 0;
  let here = false;
  for (const line of profile.split("\n")) {
    const named = /^ob=(\(\d+\))(?: (.*))?$/.exec(line);
    if (named) {
      const [, key = "", name] = named;
      if (name !== undefined) {
        names.set(key, name);
      }
      here = names.get(key) === object;
      continue;
    }
    const inside = /^cob=(\(\d+\)) (.*)$/.exec(line);
    if (inside) {
      names.set(inside[1] ?? "", inside[2] ?? "");
    }
    // An address is whole, or a step from the last one.
    const cost = /^(0x|\+|-|\*)([0-9a-f]*) /.exec(line);
    if (!cost) {
      continue;
    }
    const step = parseInt(cost[2] || "0", cost[1] === "0x" ? 16 : 10);
    const from = cost[1] === "0x" ? 0 : at;
    at = cost[1] === "-" ? from - step : from + step;
    if (here) {
      all.add(at);
    }
  }
  return all;
}

function main(): void {
  const hd = process.argv[2];
  if (hd === undefined) {
    throw new Error("usage: node scripts/runtime-order.ts HD");
  }
  const work = mkdtempSync(join(tmpdir(), "runtime-order-"));
  try {
    const map = join(work, "map");
    const name = "hd-runtime-min-offline";
    const script = join(root, "scripts/static-runtime.sh");
    const args = [script, "--config", "profile.runtime.strip='none'"];
    // Valgrind knows the code of `.text` alone.
    const env = { ...process.env, HD_RUNTIME_UNORDERED: "1", HD_RUNTIME_MAP: map };
    // cost: one build of the runtime, run by hand.
    execFileSync("bash", args, { cwd: root, env, stdio: "inherit", timeout: 1_200_000 });
    const runtime = join(root, "target", target, "runtime", name);
    mkdirSync(join(work, "src"));
    const grants = "Console = true\nConsoleInput = true\n";
    writeFileSync(join(work, "hd.toml"), `[package]\nname = "start"\n\n[capabilities]\n${grants}`);
    writeFileSync(join(work, "src/main.hd"), program);
    // cost: one build of a six-line program.
    execFileSync(resolve(hd), ["build", "--release", "--engine", "native"], {
      cwd: work,
      env: { ...process.env, HD_RUNTIME: runtime },
      stdio: "inherit",
      timeout: 300_000,
    });
    const built = join(work, "build/release/start");
    const profile = join(work, "profile");
    const tool = ["--tool=callgrind", "--dump-instr=yes", `--callgrind-out-file=${profile}`, "-q"];
    // cost: one start of that program, about a second.
    execFileSync("valgrind", [...tool, built], { input: "a\nb\n", timeout: 120_000 });
    const all = sections(readFileSync(map, "utf8"));
    // By `strcmp` the C library finds the kernel's own functions, which valgrind hides.
    const used = new Set(["*:strcmp.lo(.text)"]);
    for (const at of ran(readFileSync(profile, "utf8"), built)) {
      const section = all.findLast((section) => section.at <= at);
      if (section !== undefined && at < section.at + section.size) {
        used.add(section.pattern);
      }
    }
    if (used.size < 100) {
      throw new Error(`a start ran only ${used.size} functions of the map`);
    }
    const rows = [...used].sort().map((row) => `    ${row}\n`);
    const says =
      "/* Written by scripts/runtime-order.ts: the functions a program's start runs. */\n";
    const head = `${says}SECTIONS\n{\n  .text.start :\n  {\n`;
    // The two instructions that a program's end runs, which were behind all other code.
    const end = "  .fini :\n  {\n    KEEP(*(SORT_NONE(.fini)))\n  }\n";
    writeFileSync(list, `${head}${rows.join("")}  }\n${end}}\nINSERT BEFORE .text;\n`);
    console.log(`${list}: ${used.size} functions`);
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}

main();
