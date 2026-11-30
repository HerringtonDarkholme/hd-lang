// Builds the playground compiler and its optional WAT printer:
// `cargo rustc -p hd_web/hd_wat --lib --target wasm32-unknown-unknown --profile
// web`, copied to website/playground/assets/hd_{web,wat}.wasm, which the
// playground build copies next to its worker. The output is not committed.
// Prints the raw and gzip sizes. CARGO_TARGET_DIR is honored.
// HD_WEB_SIZE_REPORT=DIR additionally records LLD's map and a JSON ranking
// from the same link, using LLVM_CXXFILT (default llvm-cxxfilt) for names.
// The ranking counts encoded function bytes; gzip belongs to the whole module.
//
// `cargo rustc` hands the final link `--compress-relocations`: wasm-ld
// otherwise leaves every call and data address as a padded 5-byte LEB,
// and compacting them cut the gzip download by 28 KB (#49). The flag goes
// to each final module alone, so the dependencies' builds stay shared with
// `cargo build`; it cannot go in a profile or a target's rustflags, since
// the debug builds of wasm32 carry debug info, which the flag rejects.
//
// The compiler links a 2 MiB linear-memory stack (`-zstack-size`), up from
// the default 1 MiB: at 1 MiB, `f()()...` under nested blocks ran out of
// it near 620 links, below the browser build's 500-link chain limit
// (`MAX_CHAIN_LINKS`, grammar.limit.chain) with too little margin. At 2 MiB
// the engine's own stack fails first on every shape. Cost: one more MiB of
// initial memory per compiler instance; none at run time.
//
// No wasm-opt pass: -Oz made the gzip download larger (it optimizes raw
// size), and the cheap passes that do help (-O1 and duplicate function
// elimination, 56 KB) need a binaryen the repository does not declare.
//
// A Node script rather than a shell one: it measures gzip with node:zlib on
// every platform, and the smoke test (test-web-compiler.ts) imports its
// paths.

import { execFileSync } from "node:child_process";
import {
  closeSync,
  copyFileSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const TARGET_DIR = process.env.CARGO_TARGET_DIR
  ? resolve(root, process.env.CARGO_TARGET_DIR)
  : join(root, "target");
/** The compiler wasm the playground serves. */
export const COMPILER_WASM = join(root, "website", "playground", "assets", "hd_web.wasm");
export const WAT_WASM = join(root, "website", "playground", "assets", "hd_wat.wasm");

/** The compiler's linear-memory stack, in bytes (see the header). */
const COMPILER_STACK = 2 * 1024 * 1024;

/** Raw and gzip (level 9) byte counts of a file. */
export function sizes(path: string): { raw: number; gzip: number } {
  const bytes = readFileSync(path);
  return { raw: bytes.length, gzip: gzipSync(bytes, { level: 9 }).length };
}

/** `1234567` as `1234567 B (1.23 MB)`. */
export function formatBytes(bytes: number): string {
  return `${bytes} B (${(bytes / 1e6).toFixed(2)} MB)`;
}

interface LinkedFunction {
  linkerOffset: number;
  bytes: number;
  input: string;
  names: string[];
}

/** Attribute compressed function bodies, once per chunk rather than per alias.
 * LLD format: llvm-project/lld/wasm/MapFile.cpp. Names must be demangled.
 * Ownership is the surviving symbol's crate after LTO, including inlined code.
 * cost: O(map bytes + module sections + F log F) time and O(map bytes + F)
 * space for F functions; no disassembly, per-symbol process or second build.
 */
export function attributeLinkMap(map: string, module: Uint8Array) {
  const sections: { name: string; bytes: number }[] = [];
  const linked: LinkedFunction[] = [];
  let inCode = false;
  for (const line of map.split("\n")) {
    const row = /^\s*(-|[\da-f]+)\s+([\da-f]+)\s+([\da-f]+) ( *)(.*)$/i.exec(line);
    if (!row) {
      continue;
    }
    const [, address, offset, size, indent, name] = row;
    if (address === "-" && indent.length === 0) {
      sections.push({ name, bytes: Number.parseInt(size, 16) });
      inCode = name === "CODE";
    } else if (inCode && indent.length === 8) {
      linked.push({
        linkerOffset: Number.parseInt(offset, 16),
        bytes: Number.parseInt(size, 16),
        input: name,
        names: [],
      });
    } else if (inCode && indent.length === 16) {
      const fn = linked.at(-1);
      if (!fn || fn.linkerOffset !== Number.parseInt(offset, 16)) {
        throw new Error("link map symbol has no matching function chunk");
      }
      fn.names.push(name);
    }
  }

  const bodies = wasmBodies(module);
  if (sections.reduce((sum, section) => sum + section.bytes, 8) !== module.length) {
    throw new Error("link map sections do not account for the module");
  }
  if (bodies.length !== linked.length) {
    throw new Error("link map does not account for every function");
  }
  const crates = new Map<string, { crate: string; bytes: number; functions: number }>();
  const functions = linked.map((fn, i) => {
    if (fn.bytes !== bodies[i].bytes) {
      throw new Error(`link map size differs for function ${i}`);
    }
    const names = fn.names.length ? fn.names : [fn.input.replace(/^.*:\((.*)\)$/, "$1")];
    const owners = new Set(names.map((name) => /\b([A-Za-z_]\w*)::/.exec(name)?.[1]));
    const owner = owners.size === 1 ? ([...owners][0] ?? "[unqualified]") : "[shared aliases]";
    const row = crates.get(owner) ?? { crate: owner, bytes: 0, functions: 0 };
    row.bytes += fn.bytes;
    row.functions++;
    crates.set(owner, row);
    return { ...fn, offset: bodies[i].offset, names, crate: owner };
  });
  functions.sort((left, right) => right.bytes - left.bytes || left.offset - right.offset);
  const codeBytes = sections.find((section) => section.name === "CODE")?.bytes ?? 0;
  const functionBytes = functions.reduce((sum, fn) => sum + fn.bytes, 0);
  return {
    ownership: "surviving symbol after LTO; includes cross-crate inlining",
    rawBytes: module.length,
    sections,
    codeBytes,
    functionBytes,
    codeFramingBytes: codeBytes - functionBytes,
    crates: [...crates.values()].sort((left, right) => right.bytes - left.bytes),
    functions,
  };
}

function wasmBodies(module: Uint8Array) {
  // cost: one section/function-header scan; skip body/data payloads. A Wasm
  // u32 LEB is at most five bytes, with four value bits in its fifth byte.
  // Reconcile the map with the actual stripped module. LLD's function offsets
  // omit the CODE section header; the report uses real file offsets instead.
  let at = 8;
  function u32(end: number): number {
    let value = 0;
    for (let shift = 0; shift < 35 && at < end; shift += 7) {
      const byte = module[at++];
      if (shift === 28 && byte > 15) {
        break;
      }
      value |= (byte & 127) << shift;
      if (byte < 128) {
        return value >>> 0;
      }
    }
    throw new Error("invalid Wasm u32 LEB");
  }
  if (Buffer.from(module.subarray(0, 8)).toString("hex") !== "0061736d01000000") {
    throw new Error("expected a WebAssembly version 1 module");
  }
  const bodies: { offset: number; bytes: number }[] = [];
  while (at < module.length) {
    const id = module[at++];
    const size = u32(module.length);
    const end = at + size;
    if (end > module.length) {
      throw new Error("Wasm section exceeds module");
    }
    if (id === 10) {
      const count = u32(end);
      for (let i = 0; i < count; i++) {
        const start = at;
        const size = u32(end);
        at += size;
        if (at > end) {
          throw new Error("Wasm function exceeds CODE section");
        }
        bodies.push({ offset: start, bytes: at - start });
      }
      if (at !== end) {
        throw new Error("trailing bytes in CODE section");
      }
    }
    at = end;
  }
  return bodies;
}

function report(label: string, { raw, gzip }: { raw: number; gzip: number }): void {
  console.log(`${label}: raw ${formatBytes(raw)}, gzip ${formatBytes(gzip)}`);
}

function recordAttribution(mapPath: string, bytes: Buffer, reportDir: string, gzipBytes: number) {
  copyFileSync(mapPath, join(reportDir, "hd_web.map"));
  const demangled = join(reportDir, "hd_web.demangled.map");
  const input = openSync(mapPath, "r");
  try {
    const output = openSync(demangled, "w");
    try {
      // cost: one process per requested report, streaming the map once;
      // output space is proportional to the demangled names, not a fixed buffer.
      execFileSync(process.env.LLVM_CXXFILT ?? "llvm-cxxfilt", [], {
        stdio: [input, output, "inherit"],
        timeout: 30_000,
      });
    } finally {
      closeSync(output);
    }
  } finally {
    closeSync(input);
  }
  const attribution = attributeLinkMap(readFileSync(demangled, "utf8"), bytes);
  writeFileSync(
    join(reportDir, "hd_web.json"),
    JSON.stringify({ ...attribution, gzipBytes }, null, 2) + "\n",
  );
  console.table(attribution.crates);
}

function build() {
  for (const crate of ["hd_web", "hd_wat"]) {
    const reportDir = crate === "hd_web" ? process.env.HD_WEB_SIZE_REPORT : undefined;
    if (reportDir) {
      mkdirSync(resolve(root, reportDir), { recursive: true });
    }
    // A fresh map path makes Cargo run this one link even if its previous
    // binary is cached but the requested sidecar is gone. Dependencies stay cached.
    const mapDir = reportDir ? mkdtempSync(join(resolve(root, reportDir), ".link-")) : undefined;
    const mapPath = mapDir ? join(mapDir, "hd_web.map") : undefined;
    try {
      // cost: two fixed crates, one cargo process each, once per build.
      execFileSync(
        "cargo",
        [
          "rustc",
          "-j",
          "2",
          "-p",
          crate,
          "--lib",
          "--target",
          "wasm32-unknown-unknown",
          "--profile",
          "web",
          "--",
          "-C",
          "link-arg=--compress-relocations",
          ...(crate === "hd_web" ? ["-C", `link-arg=-zstack-size=${COMPILER_STACK}`] : []),
          ...(mapPath ? ["-C", `link-arg=-Map=${mapPath}`] : []),
        ],
        { cwd: root, stdio: "inherit", timeout: 15 * 60_000 },
      );
      mkdirSync(dirname(COMPILER_WASM), { recursive: true });
      const output = crate === "hd_web" ? COMPILER_WASM : WAT_WASM;
      copyFileSync(join(TARGET_DIR, "wasm32-unknown-unknown", "web", `${crate}.wasm`), output);
      const bytes = readFileSync(output);
      const size = { raw: bytes.length, gzip: gzipSync(bytes, { level: 9 }).length };
      report(`${crate}.wasm`, size);
      if (mapPath && reportDir) {
        recordAttribution(mapPath, bytes, resolve(root, reportDir), size.gzip);
      }
    } finally {
      if (mapDir) {
        rmSync(mapDir, { recursive: true });
      }
    }
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  build();
}
