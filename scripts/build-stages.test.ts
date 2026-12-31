// `scripts/build-stages.sh` with a stage0 made here, which writes down what it
// is asked to build: which stages a run builds, and which the manifest lists.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";

const ARCHIVES = [
  "hd-aarch64-apple-darwin.tar.gz",
  "hd-aarch64-unknown-linux-gnu.tar.gz",
  "hd-x86_64-unknown-linux-gnu.tar.gz",
];

// `hd build` gives the text of its entry as the module, and fails on `broken`.
// `hd MODULE -- ARGS` is the manifest's writer, or a program that writes files.
const HD = `#!/bin/sh
case "$1" in
--version) echo "hd 9.9.9" ;;
build)
  for entry; do :; done
  echo "$entry" >> "$BUILT"
  grep -rq broken src && exit 1
  mkdir -p build/release/files
  cat src/*.hd > "build/release/files/$(basename "$entry" .hd).wasm" ;;
*)
  module=$3 out=$5
  case "$module" in
  *stages_manifest.wasm)
    dir=$6
    shift 6
    echo "hd-stages 1" > "$out"
    for name; do echo "$name $(cksum < "$dir/$name")" >> "$out"; done ;;
  *) cat "$module" > "$out" ;;
  esac ;;
esac
`;

const skip = process.platform === "win32" && "the made release is a shell script";

/** A checkout of the stages \`one\`, \`two\` and the files \`made\`, which share \`both.hd\`. */
function checkout() {
  const root = mkdtempSync(path.join(tmpdir(), "hd-build-stages-"));
  const write = (file: string, text: string, mode = 0o644) => {
    mkdirSync(path.dirname(path.join(root, file)), { recursive: true });
    writeFileSync(path.join(root, file), text, { mode });
  };
  mkdirSync(path.join(root, "scripts"));
  for (const script of ["build-stages.sh", "stage0.sh"]) {
    copyFileSync(path.join(import.meta.dirname, script), path.join(root, "scripts", script));
  }
  write("release/hd", HD, 0o755);
  const archive = path.join(root, "release.tar.gz");
  execFileSync("tar", ["-czf", archive, "-C", path.join(root, "release"), "hd"]);
  const sum = createHash("sha256").update(readFileSync(archive)).digest("hex");
  const pins = ARCHIVES.map((name) => `sha256 = "${sum}  ${name}"\n`).join("");
  write("selfhost/STAGE0", `version = "9.9.9"\ntag = "v9.9.9"\n${pins}`);
  write(
    "selfhost/STAGES",
    [
      "# The stages.",
      "one: hd.toml src/bin/one_stage.hd src/one.hd src/both.hd",
      "two: hd.toml src/bin/two_stage.hd src/two.hd src/both.hd",
      "made: hd.toml src/bin/made_files.hd src/both.hd of lib",
      "",
    ].join("\n"),
  );
  for (const file of ["hd.toml", "provider.ts", "src/host.hd", "src/one.hd", "src/two.hd"]) {
    write(`selfhost/${file}`, `${file}\n`);
  }
  for (const name of ["one_stage", "two_stage", "made_files", "stages_manifest"]) {
    write(`selfhost/src/bin/${name}.hd`, `${name}\n`);
  }
  for (const name of ["le", "mod", "xxh3"]) {
    write(`selfhost/src/hash/${name}.hd`, `${name}\n`);
  }
  write("selfhost/src/both.hd", "both\n");
  write("lib/a.hd", "a\n");
  const log = path.join(root, "built");
  const env: NodeJS.ProcessEnv = { ...process.env, HD_STAGE0_ARCHIVE: archive, BUILT: log };
  delete env["HD_STAGE0"];
  const stages = path.join(root, "target/stages");
  const manifest = path.join(stages, "hd-stages.manifest");
  return {
    edit: (file: string, text: string) => write(file, text),
    /** The script's exit status and words, and what it asked stage0 to build. */
    run: (...args: string[]) => {
      writeFileSync(log, "");
      const script = path.join(root, "scripts/build-stages.sh");
      const { status, stderr } = spawnSync("bash", [script, ...args], { env, encoding: "utf8" });
      const built = readFileSync(log, "utf8").trim().split("\n").filter(Boolean);
      return { status, stderr, built: built.map((file) => path.basename(file, ".hd")).sort() };
    },
    /** The stages that the manifest lists, or null where there is none. */
    listed: () =>
      existsSync(manifest)
        ? readFileSync(manifest, "utf8")
            .split("\n")
            .slice(1, -1)
            .map((line) => line.split(" ")[0])
        : null,
    module: (name: string) => readFileSync(path.join(stages, name), "utf8"),
    remove: () => rmSync(root, { recursive: true }),
  };
}

test("a run builds what changed, and one with nothing changed builds nothing", { skip }, () => {
  const made = checkout();
  const first = made.run();
  assert.equal(first.status, 0, first.stderr);
  assert.deepEqual(first.built, ["made_files", "one_stage", "stages_manifest", "two_stage"]);
  assert.deepEqual(made.listed(), ["one.wasm", "two.wasm"]);
  assert.deepEqual(made.run().built, []);
  made.edit("selfhost/src/one.hd", "edited\n");
  assert.deepEqual(made.run().built, ["one_stage"]);
  made.edit("lib/a.hd", "edited\n");
  assert.deepEqual(made.run().built, ["made_files"]);
  assert.equal(made.run("--check").status, 0);
  made.remove();
});

test("a run for one stage lists no other that is old", { skip }, () => {
  const made = checkout();
  assert.equal(made.run().status, 0);
  made.edit("selfhost/src/both.hd", "edited\n");
  // Cargo's build scripts read `made`, which no manifest tells to be old.
  const one = made.run("one");
  assert.equal(one.status, 0, one.stderr);
  assert.deepEqual(one.built, ["made_files", "one_stage"]);
  assert.deepEqual(made.listed(), ["one.wasm"]);
  assert.match(made.module("one.wasm"), /edited/);
  const check = made.run("--check");
  assert.equal(check.status, 1);
  assert.match(check.stderr, /two\.wasm is missing or older/);

  // Nothing is asked of stage0 for a stage that the undone edit makes new again.
  made.edit("selfhost/src/both.hd", "both\n");
  assert.deepEqual(made.run("two").built, ["made_files"]);
  assert.deepEqual(made.listed(), ["two.wasm"]);

  assert.deepEqual(made.run().built, ["one_stage"]);
  assert.deepEqual(made.listed(), ["one.wasm", "two.wasm"]);
  assert.equal(made.run("--check").status, 0);
  made.remove();
});

test("a build that fails leaves no manifest of the stages before the edit", { skip }, () => {
  const made = checkout();
  assert.equal(made.run().status, 0);
  made.edit("selfhost/src/one.hd", "broken\n");
  assert.notEqual(made.run("one").status, 0);
  assert.equal(made.listed(), null);
  assert.equal(made.run("--check").status, 1);
  made.edit("selfhost/src/one.hd", "mended\n");
  assert.deepEqual(made.run("one").built, ["one_stage"]);
  assert.deepEqual(made.listed(), ["one.wasm", "two.wasm"]);
  made.remove();
});

test("a stage that STAGES does not list is refused", { skip }, () => {
  const made = checkout();
  const { status, stderr } = made.run("three");
  assert.notEqual(status, 0);
  assert.match(stderr, /has no stage `three`/);
  assert.equal(made.run("--hd", "one").status, 1);
  made.remove();
});
