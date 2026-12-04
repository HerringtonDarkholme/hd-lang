import assert from "node:assert/strict";
import { test } from "node:test";
import { sysProvider } from "./node-sys.ts";
import { Err, Ok } from "./wire.ts";

const provider = (allowed: boolean) =>
  sysProvider({
    grant: { coversName: (_cap: string, name: string) => allowed && name === "absolute" },
    env: {},
    cpuCount: () => 1,
  });

test("Sys.absolute refuses before validating a path or loading the native binding", () => {
  for (const path of ["", "a\0b", "C:notes"]) {
    assert.deepEqual(
      provider(false).absolute(path),
      Err({ tag: "NotGranted", subject: "absolute" }),
    );
  }
});

test(
  "POSIX Sys.absolute retains parents, roots, literal backslashes and trailing slashes",
  { skip: process.platform === "win32" },
  () => {
    const sys = provider(true);
    for (const [path, result] of [
      ["a/../b", `${process.cwd()}/a/../b`],
      ["./a//b/", `${process.cwd()}/a/b/`],
      ["/a//./b/../", "/a/b/../"],
      ["//server//share/", "//server/share/"],
      ["///a", "/a"],
      ["/", "/"],
      ["//", "//"],
      ["a\\b", `${process.cwd()}/a\\b`],
      ["a\0b", `${process.cwd()}/a\0b`],
    ]) {
      assert.deepEqual(sys.absolute(path), Ok(result));
    }
    assert.equal(sys.absolute("").ok, false);
  },
);

test("Sys.current_exe uses the native embedding fact without changing process helpers", () => {
  for (const allowed of [false, true]) {
    for (const [env, expected] of [
      [
        { nativeExecutable: "/native/embed", processLauncher: "/native/helper" },
        Ok("/native/embed"),
      ],
      [{ processLauncher: "/native/hd" }, Ok("/native/hd")],
      [{}, Err({ tag: "Unsupported", name: "current_exe" })],
    ] as const) {
      const sys = sysProvider({
        grant: { coversName: () => allowed },
        env,
        cpuCount: () => 1,
      });
      assert.deepEqual(
        sys.current_exe(),
        allowed ? expected : Err({ tag: "NotGranted", subject: "current_exe" }),
      );
    }
  }
});
