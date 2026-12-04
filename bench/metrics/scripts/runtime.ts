// runtime: how fast user programs run, against Node.
//
// The cases are the microbenchmarks of bench/micro: recursive fib(30),
// the sum of 1..10M, building a string of 100k parts, a map with 100k
// inserts and lookups, and sorting 100k items. Each checks its own result.
// hd: each case is built as an executable that times itself in one warm
// process, as the Node side does (`selfTimedSource`, lib/artifact.ts): 3
// warm-up calls, then RUNS batches of calls, each at least BATCH_MS since
// std.time reads milliseconds. A case's time is each batch's ms per call;
// start-up and instantiation are outside every timed batch. The line gives
// the median and the 10th and 90th percentiles.
// Node: the case's .js `main`, timed by the same batch method in one Node
// process; the median of the batches' ms per call counts. Python's
// median, from the case's .py, is in the note when python3 is installed.
// Targets (Pillar 3): geomean of hd/Node ≤ 1.5x; every case ≤ 3x.
// n/a: never; a case that fails to build or run fails its line.

import { readFileSync } from "node:fs";
import { join } from "node:path";

import {
  BATCH_MS,
  buildProgram,
  howNote,
  MICRO_CASES,
  nodeMedian,
  runNodeProgram,
  runProgram,
  selfTimedMs,
  selfTimedPackage,
} from "../lib/artifact.ts";
import { runProcess } from "../lib/hd.ts";
import type { MetricContext, TargetResult } from "../lib/metric.ts";
import { errorText, failed, judge, type MetricImplementation as Metric } from "../lib/metric.ts";
import { geomean, spread } from "../lib/stats.ts";
import { makeTempDir } from "../lib/tmp.ts";

const NAME = "runtime";
const RUNS = 7;
const TIMEOUT_MS = 60_000;
const GEOMEAN_LIMIT = 1.5;
const CASE_LIMIT = 3;

const microDir = (context: MetricContext): string => join(context.repoRoot, "bench", "micro");

/**
 * The self-timing Node body for a micro case: the case's own `main`, with
 * its timing tail replaced by the batch method of the hd side
 * (`selfTimedSource`, lib/artifact.ts): 3 warm-up calls, a batch size that
 * doubles until one batch takes BATCH_MS, then `runs` batches. It prints
 * `{ ms: [...] }`, the ms per call of each batch.
 */
export function nodeBody(source: string, runs: number): string {
  const tail = source.indexOf("const times = [];");
  if (tail < 0 || !source.includes("function main(")) {
    throw new Error("not a micro case program");
  }
  return [
    source.slice(0, tail).trimEnd(),
    "",
    "for (let i = 0; i < 3; i++) main();",
    "let batch = 1;",
    "while (true) {",
    "  const start = performance.now();",
    "  for (let i = 0; i < batch; i++) main();",
    `  if (performance.now() - start >= ${BATCH_MS}) break;`,
    "  batch *= 2;",
    "}",
    "const ms = [];",
    `for (let run = 0; run < ${runs}; run++) {`,
    "  const start = performance.now();",
    "  for (let i = 0; i < batch; i++) main();",
    "  ms.push((performance.now() - start) / batch);",
    "}",
    "console.log(JSON.stringify({ ms }));",
    "",
  ].join("\n");
}

/** The median ms that a micro case's Python program prints, or undefined without python3. */
async function pythonMs(context: MetricContext, name: string): Promise<number | undefined> {
  try {
    const result = await runProcess(["python3", join(microDir(context), `${name}.py`)], {
      cwd: makeTempDir("python"),
      timeoutMs: TIMEOUT_MS,
    });
    const value = Number(result.stdout.trim());
    return result.status === 0 && Number.isFinite(value) ? value : undefined;
  } catch {
    return undefined;
  }
}

const fmt = (ms: number): string => (ms < 10 ? ms.toFixed(1) : String(Math.round(ms)));

export const runtime: Metric = {
  name: NAME,
  summary: "microbenchmarks of user programs: median and spread, against Node",
  async run(context) {
    const results: TargetResult[] = [];
    const ratios: number[] = [];
    context.log(`${NAME}: ${MICRO_CASES.length} cases, ${RUNS} timed batches each after a warm-up`);
    for (const name of MICRO_CASES) {
      const label = `${name}: hd / Node`;
      const target = `≤ ${CASE_LIMIT.toFixed(2)}x`;
      try {
        const program = await buildProgram(
          context.hd,
          selfTimedPackage(context, name, RUNS),
          `runtime-${name}`,
        );
        const ran = await runProgram(program, name, { timeoutMs: TIMEOUT_MS });
        const work = spread(selfTimedMs(ran.stdout));
        const source = readFileSync(join(microDir(context), `${name}.js`), "utf8");
        const node = nodeMedian(await runNodeProgram(nodeBody(source, RUNS), name), "ms");
        const python = await pythonMs(context, name);
        const note =
          `hd ${fmt(work.p50)} ms (p10 ${fmt(work.p10)}, p90 ${fmt(work.p90)}), Node ${fmt(node)} ms` +
          `${python === undefined ? "" : `, Python ${fmt(python)} ms`}; ${howNote(program)}`;
        if (work.p50 <= 0) {
          results.push(failed(NAME, label, target, `the timed batches read 0 ms; ${note}`));
          continue;
        }
        const ratio = work.p50 / Math.max(node, 0.01);
        ratios.push(ratio);
        results.push(judge(NAME, label, ratio, CASE_LIMIT, "x", "at-most", note));
      } catch (error) {
        results.push(failed(NAME, label, target, errorText(error)));
      }
    }
    const allMeasured = ratios.length === MICRO_CASES.length;
    results.unshift(
      allMeasured
        ? judge(
            NAME,
            "geomean hd / Node",
            geomean(ratios),
            GEOMEAN_LIMIT,
            "x",
            "at-most",
            `${ratios.length} cases`,
          )
        : failed(
            NAME,
            "geomean hd / Node",
            `≤ ${GEOMEAN_LIMIT.toFixed(2)}x`,
            `${MICRO_CASES.length - ratios.length} of ${MICRO_CASES.length} cases not measured`,
          ),
    );
    return results;
  },
};
