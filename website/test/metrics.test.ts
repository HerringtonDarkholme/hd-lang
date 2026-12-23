import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { metricsPage } from "../src/metrics.ts";

test("one vote per metric, typed goal directions and retired probes", (context) => {
  const dir = mkdtempSync(join(tmpdir(), "hd-metrics-test-"));
  context.after(() => rmSync(dir, { recursive: true, force: true }));
  mkdirSync(join(dir, "daily"));
  writeFileSync(
    join(dir, "history.tsv"),
    [
      'finished\tcommit\tvalue ["cold-check","retired"]\tstatus ["cold-check","retired"]',
      "2026-12-20T12:00:00Z\tpast\t1 ms\tpass",
    ].join("\n"),
  );
  const results = [
    {
      metric: "edit-latency",
      name: "median",
      value: "1 ms",
      target: "≤ 50 ms",
      status: "pass",
      comparison: { amount: 1, unit: "ms", limit: 50, direction: "max" },
    },
    { metric: "edit-latency", name: "tail", value: "2 ms", target: "≤ 100 ms", status: "pass" },
    {
      metric: "answer-size",
      name: "small",
      value: "1 B",
      target: "≤ 2 B",
      status: "pass",
      comparison: { amount: 1, unit: "B", limit: 2, direction: "max" },
    },
    {
      metric: "answer-size",
      name: "broken",
      value: "-",
      target: "≤ 20 B",
      status: "fail",
      note: "missing <item>",
    },
    {
      metric: "cold-check",
      name: "status",
      value: "2 ms, 7 MB",
      target: "completes ≤ 40 ms",
      status: "pass",
    },
    {
      metric: "parallel-speedup",
      name: "speedup",
      value: "1x",
      target: "at least 4x",
      status: "fail",
      comparison: { amount: 1, unit: "x", limit: 4, direction: "min" },
    },
    {
      metric: "conformance",
      name: "known",
      value: "0",
      target: "≤ 0",
      status: "pass",
      comparison: { amount: 0, unit: "count", limit: 0, direction: "max" },
    },
    { metric: "conformance", name: "cli", value: "unknown", target: "≥ 100%", status: "n/a" },
  ];
  writeFileSync(
    join(dir, "daily", "2026-12-21T12.json"),
    JSON.stringify({ finished: "2026-12-21T12:00:00Z", commit: "new", results }),
  );
  const { body } = metricsPage(dir);
  assert.match(body, /2 of 3 metrics met/);
  assert.match(body, /0 of 1 metrics met/);
  assert.match(body, /worst broken: measurement failed/);
  assert.match(body, /missing &lt;item&gt;/);
  assert.match(body, /4\.0× goal/);
  assert.match(body, /Historical targets absent from this run \(1\)/);
  assert.doesNotMatch(body, /NaN|Infinity|2 ms, 7 MB vs|<td>retired<\/td>/);
});

test("rotating today's sample preserves recorded votes and leaves legacy runs unscored", (context) => {
  const dir = mkdtempSync(join(tmpdir(), "hd-votes-"));
  context.after(() => rmSync(dir, { recursive: true, force: true }));
  mkdirSync(join(dir, "daily"));
  writeFileSync(
    join(dir, "history.tsv"),
    [
      'finished\tfamily runtime\tfamily serde-throughput\tfamily allocations\tfamily retired\tstatus ["runtime","nbody"]',
      "2026-12-19T12:00:00Z\t\t\t\t\tpass",
      "2026-12-20T12:00:00Z\tfail\tpass\tunknown\tpass\tpass",
      "2026-12-21T12:00:00Z\tpass\tpass\t\tpass",
    ].join("\n"),
  );
  for (const name of ["nbody", "regex-scan"]) {
    writeFileSync(
      join(dir, "daily", "2026-12-21T12.json"),
      JSON.stringify({
        finished: "2026-12-21T12:00:00Z",
        results: [{ metric: "runtime", name, value: "1x", target: "≤ 1.5x", status: "pass" }],
      }),
    );
    const { body } = metricsPage(dir);
    assert.match(body, /Recorded family votes begin 2026-12-20 12:00 UTC/);
    assert.match(body, /Artifact quality, 12-20 12:00: 50% of metrics met/);
    assert.match(body, /Artifact quality, 12-21 12:00: 100% of metrics met/);
    assert.doesNotMatch(body, /12-19 12:00/);
    assert.match(body, /1 of 1 metrics met/);
  }
});

test("legacy allocation and runtime proxies cannot satisfy the new targets", (context) => {
  const dir = mkdtempSync(join(tmpdir(), "hd-legacy-"));
  context.after(() => rmSync(dir, { recursive: true, force: true }));
  mkdirSync(join(dir, "daily"));
  writeFileSync(join(dir, "history.tsv"), "finished\tcommit\n");
  const file = join(dir, "daily", "2026-12-22T19.json");
  const old = [
    { metric: "allocations", name: "map loop, bytes per iteration", value: "0.60 B/iter" },
    { metric: "allocations", name: "list loop, bytes per iteration", value: "0.45 B/iter" },
    { metric: "runtime", name: "geomean hd / Node", value: "0.19x" },
    { metric: "runtime", name: "fib: hd / Node", value: "0.38x" },
    { metric: "serde-throughput", name: "JSON encode, hd / Node MB/s", value: "0.96x" },
  ].map((item) => ({ ...item, status: "pass", target: "goal" }));
  const snapshot = { finished: "2026-12-22T19:00:00Z", results: old };
  writeFileSync(file, JSON.stringify(snapshot));
  const { body } = metricsPage(dir);
  assert.match(body, /1 of 3 metrics met/);
  assert.doesNotMatch(body, /B\/iter|0\.19x|0\.38x|runtime against Node/);
  assert.match(body, /0\.96x/);
  assert.equal(body.match(/<td>unknown<\/td>/g)?.length, 2);
  old.push({
    metric: "runtime",
    name: "nbody: Wasmtime / rust",
    value: "1.02x",
    target: "≤ 1.5x",
    status: "pass",
  });
  writeFileSync(file, JSON.stringify(snapshot));
  const updated = metricsPage(dir).body;
  assert.match(updated, /2 of 3 metrics met/);
  assert.equal(updated.match(/<td>unknown<\/td>/g)?.length, 1);
});
