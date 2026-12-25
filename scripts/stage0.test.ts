// `scripts/stage0.sh` on a release made here, so no test needs the network.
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

/** A checkout whose pinned release holds `hd`, a shell script. */
function checkout(hd: string) {
  const root = mkdtempSync(path.join(tmpdir(), "hd-stage0-"));
  for (const dir of ["scripts", "selfhost", "release"]) {
    mkdirSync(path.join(root, dir));
  }
  copyFileSync(path.join(import.meta.dirname, "stage0.sh"), path.join(root, "scripts/stage0.sh"));
  writeFileSync(path.join(root, "release/hd"), `#!/bin/sh\n${hd}\n`, { mode: 0o755 });
  const archive = path.join(root, "release.tar.gz");
  execFileSync("tar", ["-czf", archive, "-C", path.join(root, "release"), "hd"]);
  const sum = createHash("sha256").update(readFileSync(archive)).digest("hex");
  const pins = ARCHIVES.map((name) => `sha256 = "${sum}  ${name}"\n`).join("");
  writeFileSync(path.join(root, "selfhost/STAGE0"), `version = "9.9.9"\ntag = "v9.9.9"\n${pins}`);
  const env: NodeJS.ProcessEnv = { ...process.env, HD_STAGE0_ARCHIVE: archive };
  delete env["HD_STAGE0"];
  return {
    kept: path.join(root, "target/stage0", sum),
    run: () => spawnSync("bash", [path.join(root, "scripts/stage0.sh")], { env, encoding: "utf8" }),
    remove: () => rmSync(root, { recursive: true }),
  };
}

const skip = process.platform === "win32" && "the made release is a shell script";

test("a kept folder without hd is replaced, as CI's Rust cache restores one", { skip }, () => {
  const made = checkout('echo "hd 9.9.9"');
  mkdirSync(path.join(made.kept, "lib"), { recursive: true });
  for (let run = 0; run < 2; run++) {
    const { status, stdout, stderr } = made.run();
    assert.equal(status, 0, stderr);
    assert.equal(stdout.trim(), path.join(made.kept, "hd"));
  }
  assert.ok(existsSync(path.join(made.kept, "hd")));
  made.remove();
});

test("an hd that does not run says why", { skip }, () => {
  const made = checkout('echo "no libexample.so" >&2; exit 127');
  const { status, stderr } = made.run();
  assert.equal(status, 1);
  assert.match(stderr, /does not run as hd 9\.9\.9 \(exit 127: no libexample\.so\)/);
  made.remove();
});
