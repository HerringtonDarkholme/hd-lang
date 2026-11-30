import assert from "node:assert/strict";
import { test } from "node:test";
import { attributeLinkMap } from "./build-web-compiler.ts";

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

test("link map sizes reconcile with stripped, relocation-compressed Wasm", () => {
  assert.ok(WebAssembly.validate(module));
  const report = attributeLinkMap(map, module);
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
  const same = attributeLinkMap(
    map.replace("       -       4a", alias + "       -       4a"),
    module,
  );
  assert.equal(same.functionBytes, 17);
  assert.deepEqual(same.functions[0].names, ["hd_web::inner", "hd_web::alias"]);
  assert.equal(same.crates[0].bytes, 9);
  const mixed = attributeLinkMap(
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
  assert.equal(attributeLinkMap(impl, module).crates[1].crate, "hd_types");
  const noSymbols = map
    .split("\n")
    .filter((line) => !/ {17}\S/.test(line))
    .join("\n");
  assert.deepEqual(attributeLinkMap(noSymbols, module).functions[0].names, ["hd_web::inner"]);
});

test("stale maps and malformed module ranges fail rather than misattribute bytes", () => {
  assert.throws(
    () =>
      attributeLinkMap(
        map.replace("41        9         probe", "41        a         probe"),
        module,
      ),
    /size differs/,
  );
  assert.throws(
    () => attributeLinkMap(map.replaceAll(/.*entry.*\n/g, ""), module),
    /every function/,
  );
  assert.throws(
    () => attributeLinkMap(map.replace("8        8 TYPE", "8        9 TYPE"), module),
    /account for the module/,
  );
  assert.throws(() => attributeLinkMap(map, module.subarray(0, 83)), /exceeds/);
  assert.throws(
    () => attributeLinkMap(map, Buffer.from("0061736d01000000018080808010", "hex")),
    /LEB/,
  );
});
