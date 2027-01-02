// Two modules of one loop, the second with an owner more in each of its 1,000
// rounds: the comparator of CI's count gate refuses it
// (`selfhost/src/checks/counts.hd`).
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { type Entry, countEntry } from "../../../host/count-operations.ts";
import { createHost } from "../../../host/node.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../../..");
const COUNTS = ["hd.retained", "hd.released", "hd.uniques"];

const rows: Entry[] = [];
for (const file of process.argv.slice(2)) {
  const module = await WebAssembly.compile(readFileSync(file));
  const errors: string[] = [];
  const sink = {
    out() {},
    err(text: string) {
      errors.push(text);
    },
  };
  const host = createHost(sink, { module });
  try {
    const instance = await WebAssembly.instantiate(module, host.imports);
    const result = await host.run(instance, "hd.init", "hd.poll");
    assert.equal(result.status, 0, errors.join(""));
    const count = (name: string): bigint => (instance.exports[name] as () => bigint)();
    rows.push(countEntry("loop", COUNTS.map(count)));
  } finally {
    host.close();
  }
}
const [plain, extra] = rows;
assert.equal(BigInt(extra.retained) - BigInt(plain.retained), 1000n, JSON.stringify(rows));
assert.equal(BigInt(extra.released) - BigInt(plain.released), 1000n, JSON.stringify(rows));

// The repository's tools run on a released `hd` with its own std, whatever std the
// tests of this checkout name.
const { HD_STD: _, ...env } = process.env;
const compared = spawnSync(
  "bash",
  [
    "scripts/hd-tools.sh",
    "test-count-gate-comparator",
    ...rows.map((row) => JSON.stringify({ programs: [row] })),
  ],
  {
    cwd: root,
    encoding: "utf8",
    timeout: 90_000,
    env: { ...env, HD_TOOLS_TIME_LIMIT: "60s" },
  },
);
assert.ifError(compared.error);
assert.equal(compared.status, 0, `${compared.stderr}; set HD to the pinned tools SDK`);
assert.match(compared.stdout, /^loop: count operations .* \(\+2000\)\n$/);
