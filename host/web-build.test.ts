import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  copyFileSync,
  cpSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { gzipSync } from "node:zlib";
test(
  "builder actually requests LTO for mixed-type manifests and map output preserves Wasm",
  { timeout: 120_000 },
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
      const builder = join(root, "scripts/hd-tools.sh");
      mkdirSync(join(root, "host"));
      copyFileSync(new URL("./web-build.ts", import.meta.url), join(root, "host/web-build.ts"));
      copyFileSync(
        new URL("../scripts/hd-tools.sh", import.meta.url),
        join(root, "scripts/hd-tools.sh"),
      );
      mkdirSync(join(root, "tools/tasks"), { recursive: true });
      cpSync(new URL("../tools/src", import.meta.url), join(root, "tools/src"), {
        recursive: true,
      });
      copyFileSync(new URL("../tools/hd.toml", import.meta.url), join(root, "tools/hd.toml"));
      // The tools' package requires the compiler's.
      mkdirSync(join(root, "selfhost"));
      copyFileSync(new URL("../selfhost/hd.toml", import.meta.url), join(root, "selfhost/hd.toml"));
      cpSync(new URL("../selfhost/src", import.meta.url), join(root, "selfhost/src"), {
        recursive: true,
      });
      copyFileSync(
        new URL("../tools/tasks/std-assets.hd", import.meta.url),
        join(root, "tools/tasks/std-assets.hd"),
      );
      copyFileSync(
        new URL("../tools/tasks/build-web-compiler.hd", import.meta.url),
        join(root, "tools/tasks/build-web-compiler.hd"),
      );
      // The builder's engine step loads the compiler through the playground's
      // host, which runs the compiler's stages through host/stage.ts.
      for (const path of [
        "host/stage.ts",
        "website/playground/src/compiler-host.ts",
        "website/playground/src/compiler-wire.ts",
        "website/src/std-assets.ts",
      ]) {
        mkdirSync(dirname(join(root, path)), { recursive: true });
        copyFileSync(new URL(`../${path}`, import.meta.url), join(root, path));
      }
      // That host unpacks the stages with a package of this checkout.
      mkdirSync(join(root, "node_modules"));
      symlinkSync(
        realpathSync(new URL("../node_modules/fzstd", import.meta.url)),
        join(root, "node_modules/fzstd"),
        "junction",
      );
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
      // Use the builder's demangler contract: LLVM_CXXFILT when supplied,
      // otherwise llvm-cxxfilt on PATH. No compiler-discovery process is needed.
      const env = {
        ...process.env,
        HD: process.env.HD ?? "hd",
        HD_CACHE: join(root, "target/tools-cache"),
        CARGO_TARGET_DIR: join(root, "target"),
        CARGO_TERM_VERBOSE: "true",
        CARGO_PROFILE_WEB_LTO: "true",
        NODE_PATH: realpathSync(new URL("../node_modules", import.meta.url)),
      };
      // cost: two small, dependency-free Cargo packages per invocation; this
      // exercises the real builder, Cargo's LTO planner, LLD and the demangler.
      const mapped = spawnSync("bash", [builder, "build-web-compiler"], {
        cwd: root,
        env: { ...env, HD_WEB_SIZE_REPORT: "target/size-report" },
        encoding: "utf8",
        // It compiles the tools and three crates with nothing cached.
        timeout: 75_000,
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
      // Exact cache I/O counts moved to the actual HD optimize! test:
      // one stat + one copy at both widths, zero reads/listings/children.
      let previous = 0;
      // cost: 1,000 fixed cache rows total and two warm fixture invocations;
      // count operations at 100/1,000 rows instead of asserting elapsed time.
      for (const width of [100, 1000]) {
        for (let i = previous; i < width; i++) {
          writeFileSync(join(cacheDirectory, `unused-${i}.wasm`), "unused");
        }
        previous = width;
        const ordinary = spawnSync("bash", [builder, "build-web-compiler"], {
          cwd: root,
          env: {
            ...env,
            HD_WEB_SIZE_REPORT: "",
            NODE_PATH: fakeModules,
          },
          encoding: "utf8",
          timeout: 25_000,
        });
        assert.ifError(ordinary.error);
        assert.equal(ordinary.status, 0, ordinary.stderr);
        assert.match(ordinary.stdout, /hd_web Binaryen: cache hit/);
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

test("web primitives: one worker frames gzip replies and survives request errors", () => {
  const root = mkdtempSync(join(tmpdir(), "hd-web-primitives-"));
  try {
    const file = join(root, "fixture.wasm");
    const bytes = Buffer.from("0061736d01000000", "hex");
    writeFileSync(file, bytes);
    const requests = [
      { op: "meta" },
      { op: "sizes", paths: [file] },
      { op: "unknown" },
      { op: "sizes", paths: [file] },
    ];
    const child = spawnSync(
      process.execPath,
      [fileURLToPath(new URL("./web-build.ts", import.meta.url))],
      {
        input: requests.map((request) => JSON.stringify(request) + "\n").join(""),
        encoding: "utf8",
        timeout: 15_000,
      },
    );
    assert.ifError(child.error);
    assert.equal(child.status, 0, child.stderr);
    assert.equal(child.stderr, "");
    const replies = child.stdout
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line));
    assert.equal(replies.length, requests.length);
    assert.equal(replies[0].ok, true);
    assert.equal(replies[0].value.node, process.execPath);
    const expected = [{ raw: bytes.length, gzip: gzipSync(bytes, { level: 9 }).length }];
    assert.deepEqual(replies[1], { ok: true, value: expected });
    assert.deepEqual(replies[2], { ok: false, error: "unknown web primitive: unknown" });
    assert.deepEqual(replies[3], { ok: true, value: expected });
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
