import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import {
  copyFileSync,
  cpSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { attributeLinkMap, symbolCrate } from "./build-web-compiler.ts";

// A real rustc dev build with strip=symbols and compressed relocations.
// Adding LLD's -Map produced an identical module (SHA-256 9e638d704f45...).
const module = Buffer.from(
  "0061736d0100000001060160017f017f0303020000040501700101010503010010" +
    "0609017f01418080c0000b071202066d656d6f7279020005656e7472790001" +
    "0a12020800200041076a0f0b0700200010000f0b",
  "hex",
);
const map = `    Addr      Off     Size Out     In      Symbol
       -        8        8 TYPE
       -       10        5 FUNCTION
       -       15        7 TABLE
       -       1c        5 MEMORY
       -       21        b GLOBAL
       0        0        0         __stack_pointer
       -       2c       14 EXPORT
       -       40       14 CODE
       -       41        9         probe.o:(hd_web::inner)
       -       41        9                 hd_web::inner
       -       4a        8         probe.o:(entry)
       -       4a        8                 entry
`;

function analyze(text: string, bytes: Uint8Array) {
  const raw = text
    .replaceAll("hd_web::inner", "_RNvCs7YG8Vh4EwDy_6hd_web5inner")
    .replaceAll("hd_web::alias", "_RNvCs7YG8Vh4EwDy_6hd_web5alias")
    .replaceAll("hd_check::alias", "_RNvCs7YG8Vh4EwDy_8hd_check5alias")
    .replaceAll(
      "<hd_types::Ty as core::fmt::Debug>::fmt",
      "_RNvXCs15kBYyAo9fc_8hd_typesNtB2_7ExampleNtB2_5Trait3foo",
    );
  return attributeLinkMap(text, bytes, raw);
}

test("link map sizes reconcile with stripped, relocation-compressed Wasm", () => {
  assert.ok(WebAssembly.validate(module));
  const report = analyze(map, module);
  assert.equal(report.rawBytes, 84);
  assert.equal(report.codeBytes, 20);
  assert.equal(report.functionBytes, 17);
  assert.equal(report.codeFramingBytes, 3);
  assert.deepEqual(report.crates, [
    { crate: "hd_web", bytes: 9, functions: 1 },
    { crate: "[unqualified]", bytes: 8, functions: 1 },
  ]);
  assert.deepEqual(
    report.functions.map(({ offset, bytes }) => [offset, bytes]),
    [
      [67, 9],
      [76, 8],
    ],
  );
});

test("aliases do not double-count a function and mixed owners stay explicit", () => {
  const alias = "       -       41        9                 hd_web::alias\n";
  const same = analyze(map.replace("       -       4a", alias + "       -       4a"), module);
  assert.equal(same.functionBytes, 17);
  assert.deepEqual(same.functions[0].names, ["hd_web::inner", "hd_web::alias"]);
  assert.equal(same.crates[0].bytes, 9);
  const mixed = analyze(
    map.replace("hd_web::inner\n", "hd_web::inner\n" + alias.replace("hd_web", "hd_check")),
    module,
  );
  assert.equal(mixed.crates[0].crate, "[shared aliases]");
  assert.equal(mixed.functionBytes, 17);
});

test("impl symbols use their self type's crate; unnamed chunks retain their input name", () => {
  const impl = map.replace(
    "                 entry",
    "                 <hd_types::Ty as core::fmt::Debug>::fmt",
  );
  assert.equal(analyze(impl, module).crates[1].crate, "hd_types");
  const noSymbols = map
    .split("\n")
    .filter((line) => !/ {17}\S/.test(line))
    .join("\n");
  assert.deepEqual(analyze(noSymbols, module).functions[0].names, ["hd_web::inner"]);
});

test("stale maps and malformed module ranges fail rather than misattribute bytes", () => {
  assert.throws(
    () => analyze(map.replace("41        9         probe", "41        a         probe"), module),
    /size differs/,
  );
  assert.throws(() => analyze(map.replaceAll(/.*entry.*\n/g, ""), module), /every function/);
  assert.throws(
    () => analyze(map.replace("8        8 TYPE", "8        9 TYPE"), module),
    /account for the module/,
  );
  assert.throws(() => analyze(map, module.subarray(0, 83)), /exceeds/);
  assert.throws(() => analyze(map, Buffer.from("0061736d01000000018080808010", "hex")), /LEB/);
});

// These primitive-method symbols came from the full CI link map. Their
// defining crate is absent from LLVM's human-readable <str>::method name.
test("Rust v0 impl paths identify primitive methods and ignore instantiating crates", () => {
  assert.equal(
    symbolCrate(
      "_RINvMNtCsdkdt1aaAg1T_4core3stre5parsemECs9GySAVyJnKy_12hd_structure",
      "<str>::parse::<u32>",
    ),
    "core",
  );
  assert.equal(
    symbolCrate("_RNvMs3_NtCsewWLk9TkM7w_5alloc3stre12to_lowercase", "<str>::to_lowercase"),
    "alloc",
  );
  assert.equal(
    symbolCrate(
      "_RNvYNvCsaOZAPJhKjLy_6hd_web10no_sessionINtNtNtCsdkdt1aaAg1T_4core3ops8function6FnOnceuE9call_onceB4_",
      "<hd_web::no_session as core::ops::function::FnOnce<()>>::call_once",
    ),
    "core",
  );
  assert.equal(
    symbolCrate(
      "_RNvYNtNtCsewWLk9TkM7w_5alloc6string6StringNtNtCsdkdt1aaAg1T_4core3cmp9PartialEq2neCs9fJtWx8x6jI_10hd_project",
      "<alloc::string::String as core::cmp::PartialEq>::ne",
    ),
    "core",
  );
  assert.equal(symbolCrate("_RZfuture", "unknown"), undefined);
});

test(
  "builder actually requests LTO for mixed-type manifests and map output preserves Wasm",
  { timeout: 60_000 },
  () => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "hd-web-build-")));
    try {
      mkdirSync(join(root, "scripts"));
      // A temporary workspace has no ancestor toolchain file. Keep Cargo on
      // the repository's pinned toolchain, whose Wasm target CI installs.
      copyFileSync(
        new URL("../rust-toolchain.toml", import.meta.url),
        join(root, "rust-toolchain.toml"),
      );
      const builder = join(root, "scripts/build-web-compiler.ts");
      copyFileSync(new URL("./build-web-compiler.ts", import.meta.url), builder);
      copyFileSync(new URL("./hd-tools.sh", import.meta.url), join(root, "scripts/hd-tools.sh"));
      mkdirSync(join(root, "tools/tasks"), { recursive: true });
      cpSync(new URL("../tools/src", import.meta.url), join(root, "tools/src"), {
        recursive: true,
      });
      copyFileSync(new URL("../tools/hd.toml", import.meta.url), join(root, "tools/hd.toml"));
      copyFileSync(
        new URL("../tools/tasks/std-assets.hd", import.meta.url),
        join(root, "tools/tasks/std-assets.hd"),
      );
      // The builder's engine step loads the compiler through the playground's host.
      for (const path of [
        "website/playground/src/compiler-host.ts",
        "website/playground/src/compiler-wire.ts",
        "website/src/std-assets.ts",
      ]) {
        mkdirSync(dirname(join(root, path)), { recursive: true });
        copyFileSync(new URL(`../${path}`, import.meta.url), join(root, path));
      }
      // Dev fixture only: no compiler crates or release build. Both manifests
      // deliberately contain the mixed crate types that silently suppressed LTO.
      writeFileSync(
        join(root, "Cargo.toml"),
        '[workspace]\nmembers = ["hd_web", "hd_wat", "hd_driver"]\nresolver = "3"\n[profile.web]\ninherits = "dev"\nlto = true\ncodegen-units = 1\ndebug = 0\nstrip = "symbols"\npanic = "abort"\n',
      );
      writeFileSync(join(root, "package.json"), '{"type":"module"}\n');
      for (const name of ["hd_web", "hd_wat"]) {
        mkdirSync(join(root, name, "src"), { recursive: true });
        writeFileSync(
          join(root, name, "Cargo.toml"),
          `[package]\nname = "${name}"\nversion = "0.0.0"\nedition = "2024"\n[lib]\ncrate-type = ["cdylib", "rlib"]\n`,
        );
        // The web compiler also builds a stand-in property engine from its std.
        const compiler =
          name === "hd_web"
            ? 'static mut INPUT: [u8; 64] = [0; 64];\nstatic ENGINE: [u8; 8] = *b"\\0asm\\x01\\0\\0\\0";\n#[unsafe(no_mangle)]\npub extern "C" fn hd_input(_len: usize) -> *mut u8 { &raw mut INPUT as *mut u8 }\n#[unsafe(no_mangle)]\npub extern "C" fn hd_std() -> u32 { 0 }\n#[unsafe(no_mangle)]\npub extern "C" fn hd_engine() -> u32 { 0 }\n#[unsafe(no_mangle)]\npub extern "C" fn hd_output(_kind: u32) -> *const u8 { ENGINE.as_ptr() }\n#[unsafe(no_mangle)]\npub extern "C" fn hd_output_len(_kind: u32) -> usize { ENGINE.len() }\n'
            : "";
        writeFileSync(
          join(root, name, "src/lib.rs"),
          '#[unsafe(no_mangle)]\npub extern "C" fn entry(value: u32) -> u32 { inner(value) }\n#[inline(never)]\nfn inner(value: u32) -> u32 { value.wrapping_add(7) }\n' +
            compiler,
        );
      }
      mkdirSync(join(root, "hd_driver/src"), { recursive: true });
      writeFileSync(join(root, "hd_driver/src/lib.rs"), "");
      writeFileSync(
        join(root, "hd_driver/Cargo.toml"),
        '[package]\nname = "hd_driver"\nversion = "0.0.0"\nedition = "2024"\n',
      );
      writeFileSync(
        join(root, "hd_driver/build.rs"),
        'fn main() { let out = std::env::var_os("OUT_DIR").expect("OUT_DIR"); std::fs::write(std::path::Path::new(&out).join("hd-std.bundle"), b"fixture std").expect("bundle"); }\n',
      );
      const webManifest = join(root, "hd_web/Cargo.toml");
      writeFileSync(
        webManifest,
        readFileSync(webManifest, "utf8") +
          '\n[dependencies]\nhd_driver = { path = "../hd_driver" }\n',
      );
      // cost: one fixed tool-path lookup for this dependency-free fixture.
      const filter = execFileSync("clang", ["--print-prog-name=llvm-cxxfilt"], {
        encoding: "utf8",
        timeout: 10_000,
      }).trim();
      const env = {
        ...process.env,
        HD: process.env.HD ?? "hd",
        HD_CACHE: join(root, "target/tools-cache"),
        CARGO_TARGET_DIR: join(root, "target"),
        CARGO_TERM_VERBOSE: "true",
        CARGO_PROFILE_WEB_LTO: "true",
        LLVM_CXXFILT: filter,
        NODE_PATH: realpathSync(new URL("../node_modules", import.meta.url)),
      };
      // cost: two small, dependency-free Cargo packages per invocation; this
      // exercises the real builder, Cargo's LTO planner, LLD and the demangler.
      const mapped = spawnSync(process.execPath, [builder], {
        env: { ...env, HD_WEB_SIZE_REPORT: "target/size-report" },
        encoding: "utf8",
        timeout: 25_000,
      });
      assert.ifError(mapped.error);
      assert.equal(mapped.status, 0, mapped.stderr);
      const commands = mapped.stderr
        .split("\n")
        .filter((line) => /--crate-name hd_(web|wat) /.test(line));
      assert.equal(commands.length, 2, mapped.stderr);
      for (const command of commands) {
        assert.match(command, /-C lto(?:=fat)? /);
        assert.doesNotMatch(command, /--crate-type rlib/);
      }
      const bytes = ["hd_web", "hd_wat"].map((name) =>
        readFileSync(join(root, "website/playground/assets", `${name}.wasm`)),
      );
      const report = JSON.parse(readFileSync(join(root, "target/size-report/hd_web.json"), "utf8"));
      assert.ok(report.functionBytes > 0);
      assert.equal(report.stage, "linked-before-binaryen");
      assert.equal(report.download.rawBytes, bytes[0].length);
      const stdMetadata = JSON.parse(
        readFileSync(join(root, "website/playground/assets/hd-std.json"), "utf8"),
      );
      assert.match(stdMetadata.file, /^hd-std-[0-9a-f]{64}\.bundle$/);
      assert.equal(
        readFileSync(join(root, "website/playground/assets", stdMetadata.file), "utf8"),
        "fixture std",
      );
      assert.match(stdMetadata.engine, /^hd-engine-[0-9a-f]{64}\.wasm$/);
      assert.deepEqual(report.download.passes, ["-O1", "--duplicate-function-elimination"]);
      // cost: execute the two fixed fixture modules, not compiler programs.
      for (const optimized of bytes) {
        const instance = new WebAssembly.Instance(new WebAssembly.Module(optimized));
        const entry = instance.exports.entry as (value: number) => number;
        assert.equal(entry(35), 42);
      }
      assert.equal(
        report.crates.reduce((sum: number, row: { bytes: number }) => sum + row.bytes, 0),
        report.functionBytes,
      );
      // A different executable with the same pinned version must never run
      // for cached input. This checks the actual warm process count, not time.
      const fakeModules = join(root, "fake-modules");
      mkdirSync(join(fakeModules, "binaryen/bin"), { recursive: true });
      writeFileSync(
        join(fakeModules, "binaryen/package.json"),
        JSON.stringify({ version: report.download.binaryen }),
      );
      writeFileSync(
        join(fakeModules, "binaryen/bin/wasm-opt"),
        'throw new Error("optimizer ran on a cache hit");\n',
      );
      const cacheDirectory = join(root, "target/web-compiler-opt");
      const probe = join(root, "count-cache.mjs");
      writeFileSync(
        probe,
        `
import fs from "node:fs";
import { syncBuiltinESMExports } from "node:module";
import { sep } from "node:path";
const counts = { existsSync: 0, copyFileSync: 0, readFileSync: 0, readdirSync: 0 };
for (const name of Object.keys(counts)) {
  const original = fs[name];
  fs[name] = (path, ...args) => {
    if (typeof path === "string" && path.startsWith(process.env.OPT_CACHE + sep)) counts[name]++;
    return original(path, ...args);
  };
}
syncBuiltinESMExports();
process.on("exit", () => fs.writeFileSync(process.env.OPT_COUNTS, JSON.stringify(counts)));
`,
      );
      let previous = 0;
      // cost: 1,000 fixed cache rows total and two warm fixture invocations;
      // count operations at 100/1,000 rows instead of asserting elapsed time.
      for (const width of [100, 1000]) {
        for (let i = previous; i < width; i++) {
          writeFileSync(join(cacheDirectory, `unused-${i}.wasm`), "unused");
        }
        previous = width;
        const counts = join(root, `cache-counts-${width}.json`);
        const ordinary = spawnSync(process.execPath, ["--import", probe, builder], {
          env: {
            ...env,
            HD_WEB_SIZE_REPORT: "",
            NODE_PATH: fakeModules,
            OPT_CACHE: cacheDirectory,
            OPT_COUNTS: counts,
          },
          encoding: "utf8",
          timeout: 25_000,
        });
        assert.ifError(ordinary.error);
        assert.equal(ordinary.status, 0, ordinary.stderr);
        assert.match(ordinary.stdout, /hd_web Binaryen: cache hit/);
        assert.deepEqual(JSON.parse(readFileSync(counts, "utf8")), {
          existsSync: 1,
          copyFileSync: 1,
          readFileSync: 0,
          readdirSync: 0,
        });
        for (const [index, name] of ["hd_web", "hd_wat"].entries()) {
          assert.deepEqual(
            readFileSync(join(root, "website/playground/assets", `${name}.wasm`)),
            bytes[index],
          );
        }
      }
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  },
);
