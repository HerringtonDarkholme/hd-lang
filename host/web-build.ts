// Builds the engine of property tests with the playground's compiler, in Node:
//
//     node host/web-build.ts COMPILER STD ENGINE
//
// and says how large each of the three is. tools/src/web_build.hd runs it, and
// writes the rest of website/playground/assets/.
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { constants, gzipSync, zstdCompressSync } from "node:zlib";
import { startCompiler } from "../website/playground/src/compiler-host.ts";
import { STD_ASSETS, STD_METADATA } from "../website/src/std-assets.ts";

/** Builds the compiler if the checkout has none, as a test needs it. */
export function ensureCompiler(): void {
  if (!existsSync(join(STD_ASSETS, STD_METADATA))) {
    const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
    execFileSync("bash", [join(root, "scripts/hd-tools.sh"), "build-web-compiler"], {
      stdio: "inherit",
      timeout: 10 * 60_000,
    });
  }
}

/**
 * The compiler as the page is served it: one Zstandard frame whose window is
 * the whole module. gzip, which servers would send it with, looks back only
 * 32 KB, and a module repeats itself over its whole length, since the code of a
 * generic function is there once for each type: gzip's is 1.8 times as large.
 * `worker.ts` unpacks it.
 *
 * cost: one compression at zstd's highest level, about 6 s for 16 MB.
 */
export function served(module: Uint8Array): Uint8Array {
  return zstdCompressSync(module, {
    params: {
      [constants.ZSTD_c_compressionLevel]: 22,
      [constants.ZSTD_c_windowLog]: Math.max(10, Math.ceil(Math.log2(module.length))),
    },
  });
}

export function formatBytes(bytes: number): string {
  return `${bytes} B (${(bytes / 1e6).toFixed(2)} MB)`;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const [compiler, std, engine] = process.argv.slice(2);
  if (compiler === undefined || std === undefined || engine === undefined) {
    throw new Error("usage: node host/web-build.ts COMPILER STD ENGINE");
  }
  const module = new WebAssembly.Module(readFileSync(compiler));
  writeFileSync(engine, startCompiler(module, readFileSync(std)).engine());
  for (const [what, path] of [
    ["compiler", compiler],
    ["std", std],
    ["property engine", engine],
  ] as const) {
    const bytes = readFileSync(path);
    const sent = gzipSync(bytes, { level: 9 }).length;
    console.log(`${what}: raw ${formatBytes(bytes.length)}, gzip ${formatBytes(sent)}`);
  }
}
