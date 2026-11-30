import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import {
  copyFileSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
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
      // Dev fixture only: no compiler crates or release build. Both manifests
      // deliberately contain the mixed crate types that silently suppressed LTO.
      writeFileSync(
        join(root, "Cargo.toml"),
        '[workspace]\nmembers = ["hd_web", "hd_wat"]\nresolver = "3"\n[profile.web]\ninherits = "dev"\nlto = true\ncodegen-units = 1\ndebug = 0\nstrip = "symbols"\npanic = "abort"\n',
      );
      writeFileSync(join(root, "package.json"), '{"type":"module"}\n');
      for (const name of ["hd_web", "hd_wat"]) {
        mkdirSync(join(root, name, "src"), { recursive: true });
        writeFileSync(
          join(root, name, "Cargo.toml"),
          `[package]\nname = "${name}"\nversion = "0.0.0"\nedition = "2024"\n[lib]\ncrate-type = ["cdylib", "rlib"]\n`,
        );
        writeFileSync(
          join(root, name, "src/lib.rs"),
          '#[unsafe(no_mangle)]\npub extern "C" fn entry(value: u32) -> u32 { inner(value) }\n#[inline(never)]\nfn inner(value: u32) -> u32 { value.wrapping_add(7) }\n',
        );
      }
      // cost: one fixed tool-path lookup for this dependency-free fixture.
      const filter = execFileSync("clang", ["--print-prog-name=llvm-cxxfilt"], {
        encoding: "utf8",
        timeout: 10_000,
      }).trim();
      const env = {
        ...process.env,
        CARGO_TARGET_DIR: join(root, "target"),
        CARGO_TERM_VERBOSE: "true",
        CARGO_PROFILE_WEB_LTO: "true",
        LLVM_CXXFILT: filter,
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
      assert.equal(
        report.crates.reduce((sum: number, row: { bytes: number }) => sum + row.bytes, 0),
        report.functionBytes,
      );
      // cost: one second fixture invocation, reusing its Cargo dependencies.
      const ordinary = spawnSync(process.execPath, [builder], {
        env: { ...env, HD_WEB_SIZE_REPORT: "" },
        encoding: "utf8",
        timeout: 25_000,
      });
      assert.ifError(ordinary.error);
      assert.equal(ordinary.status, 0, ordinary.stderr);
      for (const [index, name] of ["hd_web", "hd_wat"].entries()) {
        assert.deepEqual(
          readFileSync(join(root, "website/playground/assets", `${name}.wasm`)),
          bytes[index],
        );
      }
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  },
);
