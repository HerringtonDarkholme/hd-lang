// Runs a module that reports its counts on the host of the browser, and holds the
// pairs of `crates/hd_driver/tests/std_rt/count_pair_emission.hd` to their source
// lines with `pairs` (`selfhost/src/checks/counts.hd`).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { countPairRows } from "../../../host/checked-report.ts";
import { createCoreHost } from "../../../host/core.ts";

type Rows = NonNullable<ReturnType<typeof countPairRows>>;

const [path, pairs] = process.argv.slice(2);
const module = await WebAssembly.compile(readFileSync(path));
const errors: string[] = [];
const snapshots: Rows[] = [];
const host = createCoreHost(
  {
    out() {},
    err(text: string) {
      errors.push(text);
    },
  },
  {
    module,
    countAudit(rows) {
      snapshots.push(rows);
    },
  },
);
// What `redundant` counts in one run.
const REDUNDANT = {
  function: "std/rt_tests.stage_case/redundant",
  file: "rt_tests/stage_case.hd",
  line: 12,
  reason: "source call",
  count: "3",
};
const redundant = (rows: Rows) => rows.filter((row) => row.function.includes("/redundant"));
try {
  const instance = await WebAssembly.instantiate(module, host.imports);
  const result = await host.run(instance, "hd.init", "hd.poll");
  assert.equal(result.status, 0, errors.join(""));
  if (pairs) {
    const rows = countPairRows(module, instance);
    assert.ok(rows, "metadata exists");
    assert.deepEqual(redundant(rows), [REDUNDANT]);
    assert.equal(
      rows.some((row) => row.function.includes("/needed_")),
      false,
      JSON.stringify(rows),
    );
    assert.equal(snapshots[0].find((row) => row.function.endsWith("/redundant"))?.count, "3");
    // A second run on the instance initializes nothing again
    // (module.init.cycle.once), so the pair table keeps its counts and the run's own
    // `main` adds three more. The host reports each snapshot's difference: those
    // three, not the cumulative six.
    await host.run(instance, "hd.init", "hd.poll");
    assert.deepEqual(
      redundant(snapshots[snapshots.length - 1]),
      [REDUNDANT],
      "a repeated snapshot does not double count",
    );
  }
} finally {
  host.close();
}
