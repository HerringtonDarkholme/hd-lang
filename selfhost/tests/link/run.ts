// Links whole programs with the linker written in hd and runs them on Node:
// each program in dev and release builds, for 32-bit and 64-bit memory.
//
//     HD=PATH_TO_HD node tests/link/run.ts [--jobs N] FILE...
//
// It asks of each link that a second one of the same input gives the same
// bytes, that the engine accepts the module, and that the four builds of a
// program print the same and exit alike. The recorded requests of `FILE.req`
// are linked too, twice each, and only validated.
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import {
  copyFileSync,
  cpSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { availableParallelism, tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { parseArgs } from "node:util";

const { values, positionals } = parseArgs({
  options: { jobs: { type: "string" } },
  allowPositionals: true,
});
const HD = process.env.HD ?? "hd";
const PACKAGE = resolve(import.meta.dirname, "../..");
const JOBS = Number(values.jobs ?? Math.max(1, availableParallelism() >> 1));

interface Run {
  status: number;
  out: string;
  err: string;
}

/** Runs `hd` to its end, whatever its exit status. */
function hd(args: string[], cwd: string): Promise<Run> {
  const env: NodeJS.ProcessEnv = {
    ...process.env,
    HD_ENGINE: "node",
    HD_SELFHOST: "code",
    HD_JOBS: "1",
  };
  env["HD_SELFHOST_PATH"] ??= PACKAGE;
  return new Promise((done) => {
    execFile(HD, args, { cwd, env, maxBuffer: 1 << 28 }, (error, out, err) => {
      const failed = typeof error?.code === "number" ? error.code : -1;
      done({ status: error === null ? 0 : failed, out, err });
    });
  });
}

/** What a run says, without the times it measured. */
function said({ status, out, err }: Run): string {
  return `${status}\n${out}\n${err}`.replace(/\b\d+(\.\d+)? ?(ns|us|ms|s)\b/g, "TIME");
}

/**
 * A new package whose only program is `file`. A `main.hd` brings the modules
 * in the folders beside it.
 */
function pack(file: string, at: string): void {
  mkdirSync(join(at, "src"), { recursive: true });
  copyFileSync(file, join(at, "src/main.hd"));
  if (basename(file) === "main.hd") {
    for (const entry of readdirSync(dirname(file), { withFileTypes: true })) {
      if (entry.isDirectory()) {
        cpSync(join(dirname(file), entry.name), join(at, "src", entry.name), { recursive: true });
      }
    }
  }
  const manifest = `[package]
name = "linked"

[capabilities]
Args = true
Clock = true
Console = true
Env = true
FsRead = true
FsWrite = true
Random = true

[[executable]]
name = "linked"
module = "main"
`;
  writeFileSync(join(at, "hd.toml"), manifest);
}

async function program(file: string, root: string): Promise<string> {
  let first: string | undefined;
  let sizes = "";
  for (const target of ["wasm32", "wasm64"]) {
    for (const level of ["debug", "release"]) {
      const flags = [...(level === "release" ? ["--release"] : []), "--target", target];
      const links: Buffer[] = [];
      for (const copy of ["a", "b"]) {
        const at = join(root, `${target}-${level}-${copy}`);
        pack(file, at);
        const built = await hd(["build", ...flags], at);
        assert.equal(built.status, 0, `${target} ${level}: ${built.err}`);
        links.push(readFileSync(join(at, "build", level, "linked.wasm")));
      }
      const [wasm, again] = links as [Buffer, Buffer];
      assert(wasm.equals(again), `${target} ${level}: two links of one input differ`);
      assert(WebAssembly.validate(new Uint8Array(wasm)), `${target} ${level}: not valid`);
      const ran = said(await hd(["run", ...flags], join(root, `${target}-${level}-a`)));
      first ??= ran;
      assert.equal(ran, first, `${target} ${level} runs unlike wasm32 debug`);
      sizes += ` ${wasm.length}`;
    }
  }
  return sizes;
}

async function request(file: string, root: string): Promise<string> {
  const links: Buffer[] = [];
  for (const copy of ["a", "b"]) {
    const out = join(root, `${copy}.wasm`);
    const linked = await hd(["run", "link", "--", resolve(file), out], PACKAGE);
    assert.equal(linked.status, 0, linked.err);
    links.push(readFileSync(out));
  }
  const [wasm, again] = links as [Buffer, Buffer];
  assert(wasm.equals(again), "two links of one input differ");
  assert(WebAssembly.validate(new Uint8Array(wasm)), "not valid");
  return ` ${wasm.length}`;
}

let failed = 0;
let next = 0;
async function worker(): Promise<void> {
  while (next < positionals.length) {
    const file = positionals[next++] as string;
    const root = mkdtempSync(join(tmpdir(), "hd-link-"));
    try {
      const sizes = await (file.endsWith(".req") ? request : program)(resolve(file), root);
      console.log(`ok ${file}:${sizes}`);
    } catch (error) {
      failed += 1;
      console.log(`FAIL ${file}: ${error instanceof Error ? error.message : error}`);
    } finally {
      rmSync(root, { recursive: true });
    }
  }
}
await Promise.all(Array.from({ length: JOBS }, worker));
console.log(`${positionals.length - failed} of ${positionals.length} pass`);
process.exitCode = failed === 0 ? 0 : 1;
