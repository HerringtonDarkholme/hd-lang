// Builds the playground compiler and its optional WAT printer:
// `cargo rustc -p hd_web/hd_wat --lib --crate-type cdylib --target wasm32-unknown-unknown --profile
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
// Pinned Binaryen runs -O1 plus duplicate-function-elimination on hd_web.
// The owner selected all-z plus these passes under fat LTO (#1558,
// 2026-11-30), accepting slower cold compiles for the smaller download.
// -Oz saved less gzip than -O1 on the measured mixed-profile module.
//
// A Node script rather than a shell one: it measures gzip with node:zlib on
// every platform, and the smoke test (website/test/web-compiler-smoke.ts) imports its
// paths.

import { execFileSync } from "node:child_process";
import {
  closeSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readFileSync,
  rmSync,
  renameSync,
  writeFileSync,
} from "node:fs";
import { dirname, join, resolve } from "node:path";
import { createRequire } from "node:module";
import { createHash } from "node:crypto";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";
import { instantiateCompilerModule } from "../website/playground/src/compiler-host.ts";
import type { CompilerExports } from "../website/playground/src/compiler-wire.ts";
import { STD_METADATA } from "../website/src/std-assets.ts";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const TARGET_DIR = process.env.CARGO_TARGET_DIR
  ? resolve(root, process.env.CARGO_TARGET_DIR)
  : join(root, "target");
/** The compiler wasm the playground serves. */
export const COMPILER_WASM = join(root, "website", "playground", "assets", "hd_web.wasm");
export const WAT_WASM = join(root, "website", "playground", "assets", "hd_wat.wasm");

/** The compiler's linear-memory stack, in bytes (see the header). */
const COMPILER_STACK = 2 * 1024 * 1024;

const require = createRequire(import.meta.url);
const WASM_OPT = require.resolve("binaryen/bin/wasm-opt");
const BINARYEN_VERSION: string = require("binaryen/package.json").version;
const WASM_OPT_PASSES = ["-O1", "--duplicate-function-elimination"] as const;
// Match the pinned Rust wasm32 target's enabled features; do not grant the
// optimizer newer proposals the browser compiler did not already require.
const WASM_OPT_FEATURES = [
  "--enable-bulk-memory",
  "--enable-multivalue",
  "--enable-mutable-globals",
  "--enable-nontrapping-float-to-int",
  "--enable-reference-types",
  "--enable-sign-ext",
] as const;

function optimizeCompiler(bytes: Buffer, output: string): void {
  // Like ccache, key the immutable input plus tool version and options. A hit
  // cost: O(B) hashing/copying for B input bytes, with no cache-directory scan,
  // independent of the number of cached builds. Target cleanup reclaims outputs.
  const key = createHash("sha256")
    .update(bytes)
    .update(JSON.stringify([BINARYEN_VERSION, WASM_OPT_FEATURES, WASM_OPT_PASSES]))
    .digest("hex");
  const directory = join(TARGET_DIR, "web-compiler-opt");
  const cached = join(directory, `${key}.wasm`);
  if (existsSync(cached)) {
    copyFileSync(cached, output);
    console.log("hd_web Binaryen: cache hit");
    return;
  }
  mkdirSync(directory, { recursive: true });
  const input = join(directory, `${key}-${process.pid}.input.wasm`);
  const optimized = join(directory, `${key}-${process.pid}.output.wasm`);
  try {
    // Snapshot the hashed bytes so another link cannot change our input.
    writeFileSync(input, bytes);
    // cost: one fixed Binaryen process on a changed linked module, capped at
    // 180 seconds. Its O1 duplicate pass has one iteration per invocation.
    execFileSync(
      process.execPath,
      [WASM_OPT, input, ...WASM_OPT_FEATURES, ...WASM_OPT_PASSES, "-o", optimized],
      {
        cwd: root,
        env: { ...process.env, BINARYEN_CORES: "2" },
        stdio: "inherit",
        timeout: 180_000,
      },
    );
    // Publish only complete results; concurrent identical keys may replace
    // each other with the same deterministic output.
    renameSync(optimized, cached);
    copyFileSync(cached, output);
  } finally {
    rmSync(input, { force: true });
    rmSync(optimized, { force: true });
  }
}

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
 * Crate ownership comes from the original Rust symbol's defining path.
 * cost: O(map bytes + module sections + F log F) time and O(map bytes + F)
 * space for F functions; no disassembly, per-symbol process or second build.
 */
export function readLinkMap(map: string) {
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

  return { sections, linked };
}

export function attributeLinkMap(map: string, module: Uint8Array, rawMap: string) {
  const { sections, linked } = readLinkMap(map);
  const raw = readLinkMap(rawMap).linked;
  if (raw.length !== linked.length) {
    throw new Error("raw and demangled maps have different functions");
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
    const original = raw[i];
    if (
      original.linkerOffset !== fn.linkerOffset ||
      original.bytes !== fn.bytes ||
      original.names.length !== fn.names.length
    ) {
      throw new Error("raw and demangled function records differ");
    }
    const symbols = original.names.length
      ? original.names
      : [original.input.replace(/^.*:\((.*)\)$/, "$1")];
    const owners = new Set(
      symbols.map(
        (symbol, index) =>
          symbolCrate(symbol, names[index]) ??
          (symbol.startsWith("_R") || symbol.startsWith("_ZN")
            ? "[unattributed Rust]"
            : "[unqualified]"),
      ),
    );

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
    ownership: "defining crate from Rust v0 paths; includes inlined code",
    rawBytes: module.length,
    sections,
    codeBytes,
    functionBytes,
    codeFramingBytes: codeBytes - functionBytes,
    crates: [...crates.values()].sort((left, right) => right.bytes - left.bytes),
    functions,
  };
}

/** Read the defining path, which demanglers hide for inherent/trait impls.
 * Rust v0 grammar: https://doc.rust-lang.org/rustc/symbol-mangling/v0.html
 * cost: a forward prefix scan; no type recursion or generic-argument walk.
 * Unknown extensions remain explicitly unattributed rather than guessed.
 */
export function symbolCrate(symbol: string, display: string): string | undefined {
  if (!symbol.startsWith("_R")) {
    return undefined;
  }
  let at = 2;
  while (/[0-9]/.test(symbol[at] ?? "")) {
    at++;
  }
  while (at < symbol.length) {
    const tag = symbol[at++];
    switch (tag) {
      case "I":
        break; // The path precedes its generic arguments.
      case "N":
        at++;
        break; // Namespace byte, then the parent path.
      case "M":
      case "X":
        at = skipDisambiguator(symbol, at);
        break;
      case "C":
        return crateIdentifier(symbol, skipDisambiguator(symbol, at));
      case "Y":
        return traitDefinitionCrate(display);
      default:
        return undefined;
    }
  }
  return undefined;
}

function skipDisambiguator(symbol: string, at: number): number {
  if (symbol[at] !== "s") {
    return at;
  }
  const end = symbol.indexOf("_", at + 1);
  return end < 0 ? symbol.length : end + 1;
}

function crateIdentifier(symbol: string, at: number): string | undefined {
  const identifier = /^(u?)([0-9]+)_?/.exec(symbol.slice(at));
  if (!identifier) {
    return undefined;
  }
  const length = Number(identifier[2]);
  const start = at + identifier[0].length;
  const name = symbol.slice(start, start + length);
  if (!name.length || name.length !== length) {
    return undefined;
  }
  return identifier[1] ? `[encoded crate: ${name}]` : name;
}

function traitDefinitionCrate(display: string): string | undefined {
  // Y denotes a trait definition, not an impl: use the outer trait path,
  // never a path inside Self or a generic argument. LLVM prints <Self as Trait>.
  // cost: one forward scan of this symbol's rendered path.
  let depth = 0;
  for (let at = 0; at < display.length; at++) {
    if (display[at] === "<") {
      depth++;
    } else if (display[at] === ">" && display[at - 1] !== "-") {
      depth--;
    } else if (depth === 1 && display.startsWith(" as ", at)) {
      return /^([A-Za-z_]\w*)::/.exec(display.slice(at + 4))?.[1];
    }
  }
  return undefined;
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

function recordAttribution(
  mapPath: string,
  bytes: Buffer,
  reportDir: string,
  download: { raw: number; gzip: number },
) {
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
  const attribution = attributeLinkMap(
    readFileSync(demangled, "utf8"),
    bytes,
    readFileSync(mapPath, "utf8"),
  );
  writeFileSync(
    join(reportDir, "hd_web.json"),
    JSON.stringify(
      {
        stage: "linked-before-binaryen",
        ...attribution,
        gzipBytes: gzipSync(bytes, { level: 9 }).length,
        download: {
          rawBytes: download.raw,
          gzipBytes: download.gzip,
          binaryen: BINARYEN_VERSION,
          passes: WASM_OPT_PASSES,
        },
      },
      null,
      2,
    ) + "\n",
  );
  console.log("Link attribution (before Binaryen):");
  console.table(attribution.crates);
}

// The property engine's module (std.testing.engine), which the playground
// runs property tests with: built once by the web compiler from the std
// bundle it ships beside, named by its hash and listed in that bundle's
// metadata, so it always matches the std that wrote its draw buffers.
// cost: one engine build per web build.
function writeEngine(compiler: string, std: string): string {
  const instance = instantiateCompilerModule(
    new WebAssembly.Module(readFileSync(compiler)),
    readFileSync(std),
  );
  const exports = instance.exports as unknown as CompilerExports;
  const output = (kind: number) =>
    new Uint8Array(
      exports.memory.buffer,
      exports.hd_output(kind) >>> 0,
      exports.hd_output_len(kind) >>> 0,
    );
  if (exports.hd_engine() !== 0) {
    throw new Error(`the property engine did not build: ${new TextDecoder().decode(output(0))}`);
  }
  const bytes = output(1).slice();
  const file = `hd-engine-${createHash("sha256").update(bytes).digest("hex")}.wasm`;
  const assets = dirname(std);
  writeFileSync(join(assets, file), bytes);
  const metadata = join(assets, STD_METADATA);
  writeFileSync(
    metadata,
    JSON.stringify({ ...JSON.parse(readFileSync(metadata, "utf8")), engine: file }) + "\n",
  );
  return join(assets, file);
}

function build() {
  mkdirSync(TARGET_DIR, { recursive: true });
  for (const crate of ["hd_web", "hd_wat"]) {
    const log = join(TARGET_DIR, `${crate}-web-build.jsonl`);
    const reportDir = crate === "hd_web" ? process.env.HD_WEB_SIZE_REPORT : undefined;
    if (reportDir) {
      mkdirSync(resolve(root, reportDir), { recursive: true });
    }
    // A fresh map path makes Cargo run this one link even if its previous
    // binary is cached but the requested sidecar is gone. Dependencies stay cached.
    const mapDir = reportDir ? mkdtempSync(join(resolve(root, reportDir), ".link-")) : undefined;
    const mapPath = mapDir ? join(mapDir, "hd_web.map") : undefined;
    try {
      const outputLog = openSync(log, "w");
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
            // The manifest also requests rlib for native tests. A combined
            // rlib/cdylib build silently disables the web profile's requested LTO.
            "--crate-type",
            "cdylib",
            "--target",
            "wasm32-unknown-unknown",
            "--profile",
            "web",
            "--message-format=json-render-diagnostics",
            "--",
            "-C",
            "link-arg=--compress-relocations",
            ...(crate === "hd_web" ? ["-C", `link-arg=-zstack-size=${COMPILER_STACK}`] : []),
            ...(mapPath ? ["-C", `link-arg=-Map=${mapPath}`] : []),
          ],
          { cwd: root, stdio: ["ignore", outputLog, "inherit"], timeout: 15 * 60_000 },
        );
      } finally {
        closeSync(outputLog);
      }
      mkdirSync(dirname(COMPILER_WASM), { recursive: true });
      const output = crate === "hd_web" ? COMPILER_WASM : WAT_WASM;
      const linked = join(TARGET_DIR, "wasm32-unknown-unknown", "web", `${crate}.wasm`);
      const linkedBytes = readFileSync(linked);
      if (crate === "hd_web") {
        optimizeCompiler(linkedBytes, output);
      } else {
        copyFileSync(linked, output);
      }
      const size = sizes(output);
      report(`${crate}.wasm`, size);
      if (crate === "hd_web") {
        // cost: one bounded HD task for the matching browser std sidecar.
        const asset = execFileSync(
          "bash",
          [join(root, "scripts/hd-tools.sh"), "std-assets", "browser", log],
          { cwd: root, encoding: "utf8", timeout: 60_000 },
        ).trim();
        report("browser std bundle", sizes(asset));
        report("property engine", sizes(writeEngine(output, asset)));
      }
      if (mapPath && reportDir) {
        // LLD's map describes the linked module. Binaryen changes its function
        // numbering and bodies; keep that attribution separate from download size.
        recordAttribution(mapPath, linkedBytes, resolve(root, reportDir), size);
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
