// Node primitives needed by the native HD web-build task. Decisions, cache
// keys, map parsing, attribution and report assembly live in tools/src/.
// Gzip stays at zlib level 9: std.compress emits different byte counts,
// which would change the tracked download-size metric.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { constants, gzipSync, zstdCompressSync } from "node:zlib";
import { createInterface } from "node:readline";
import { instantiateCompilerModule } from "../website/playground/src/compiler-host.ts";
import type { CompilerExports } from "../website/playground/src/compiler-wire.ts";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const require = createRequire(import.meta.url);
export const COMPILER_WASM = join(root, "website/playground/assets/hd_web.wasm");
export const WAT_WASM = join(root, "website/playground/assets/hd_wat.wasm");
export function sizes(path: string): { raw: number; gzip: number } {
  const bytes = readFileSync(path);
  return { raw: bytes.length, gzip: gzipSync(bytes, { level: 9 }).length };
}
/**
 * The compiler as the page is served it: one Zstandard frame whose window is
 * the whole module. gzip, which servers would send it with, looks back only
 * 32 KB: 4.0 MB where this is 3.6 MB. `worker.ts` unpacks it.
 *
 * cost: one compression at zstd's highest level, about 3 s for 6.6 MB.
 */
export function servedCompiler(): Uint8Array {
  const module = readFileSync(COMPILER_WASM);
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
interface Request {
  op: string;
  paths: string[];
  compiler: string;
  std: string;
  output: string;
}
function request(value: Request): unknown {
  switch (value.op) {
    case "meta":
      return {
        node: process.execPath,
        optimizer: require.resolve("binaryen/bin/wasm-opt"),
        binaryen: require("binaryen/package.json").version,
      };
    case "sizes":
      return value.paths.map(sizes);
    case "engine": {
      const instance = instantiateCompilerModule(
        new WebAssembly.Module(readFileSync(value.compiler)),
        readFileSync(value.std),
      );
      const exports = instance.exports as unknown as CompilerExports;
      const output = (kind: number) =>
        new Uint8Array(
          exports.memory.buffer,
          exports.hd_output(kind) >>> 0,
          exports.hd_output_len(kind) >>> 0,
        );
      if (exports.hd_engine() !== 0) {
        throw new Error(
          `the property engine did not build: ${new TextDecoder().decode(output(0))}`,
        );
      }
      writeFileSync(value.output, output(1));
      return sizes(value.output);
    }
    default:
      throw new Error(`unknown web primitive: ${value.op}`);
  }
}
async function serve(): Promise<void> {
  // One persistent worker, one bounded line per request/response. File and
  // wasm buffers remain local; JSON carries only metadata.
  for await (const line of createInterface({ input: process.stdin, crlfDelay: Infinity })) {
    try {
      process.stdout.write(JSON.stringify({ ok: true, value: request(JSON.parse(line)) }) + "\n");
    } catch (error) {
      process.stdout.write(
        JSON.stringify({
          ok: false,
          error: error instanceof Error ? error.message : String(error),
        }) + "\n",
      );
    }
  }
}
if (process.argv[1] === fileURLToPath(import.meta.url)) {
  await serve();
}
