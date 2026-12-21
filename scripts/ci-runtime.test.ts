import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

test(
  "macOS runtime names a hang, stops its children and continues",
  { skip: process.platform === "win32" },
  (context) => {
    const dir = mkdtempSync(join(tmpdir(), "hd-runtime-"));
    context.after(() => rmSync(dir, { recursive: true, force: true }));
    const binary = join(dir, "suite");
    // A surviving sleep would hold the output pipe open past the outer timeout.
    writeFileSync(
      binary,
      `#!/bin/sh
case "$1 $2" in
  "--list --format") printf 'nested::hang: test\\nnext: test\\n' ;;
  "--exact nested::hang") sleep 30 & wait ;;
  "--exact next") echo finished ;;
  *) exit 2 ;;
esac
`,
      { mode: 0o755 },
    );
    const runner = fileURLToPath(new URL("./ci-runtime.ts", import.meta.url));
    const result = spawnSync(process.execPath, [runner, "suite", binary], {
      env: { ...process.env, CI_TEST_LIMIT: "1", RUST_TEST_THREADS: "1" },
      encoding: "utf8",
      timeout: 8000,
    });
    assert.ifError(result.error);
    assert.equal(result.status, 1);
    assert.match(result.stderr, /::error::suite nested::hang exceeded 1s/);
    assert.match(result.stdout, /finished/);
  },
);
