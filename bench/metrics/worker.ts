// Temporary transport for remaining TS measurements; removed with the last port.
import { join } from "node:path";
import { setCapabilityMemo } from "./lib/capability.ts";
import { createInterface } from "node:readline";
import { METRICS, definitions } from "./scripts/index.ts";
import { killLiveRuns } from "./lib/hd.ts";
import { keepTempDirs, removeAllTempDirs } from "./lib/tmp.ts";
import type { MetricContext } from "./lib/metric.ts";

let context: MetricContext | undefined;
function cleanup(): void {
  killLiveRuns();
  removeAllTempDirs();
}
for (const signal of ["SIGINT", "SIGTERM"] as const) {
  process.on(signal, () => {
    cleanup();
    process.exit(130);
  });
}
const reply = (value: unknown): void => {
  process.stdout.write(JSON.stringify(value) + "\n");
};
async function handle(request: {
  kind: string;
  name?: string;
  keep: boolean;
  cache: string;
  capability: string;
  hd: MetricContext["hd"];
  root: string;
  suite: boolean;
  max: boolean;
  long: boolean;
}): Promise<boolean> {
  if (request.kind === "init") {
    keepTempDirs(request.keep);
    process.env.HD_CACHE = request.cache;
    setCapabilityMemo(join(request.capability, "metrics-capability"));
    context = {
      hd: request.hd,
      repoRoot: request.root,
      suite: request.suite,
      max: request.max,
      long: request.long,
      log: (message) => console.error(`  ${message}`),
    };
    reply({ result: null });
  } else if (request.kind === "run") {
    if (!context) {
      throw new Error("metric worker is not initialized");
    }
    const metric = METRICS.find((item) => item.name === request.name);
    if (!metric) {
      throw new Error(`unknown metric: ${request.name}`);
    }
    if (definitions[metric.name]?.task) {
      throw new Error("native metrics belong in the hd controller");
    }
    reply({ result: await metric.run(context) });
  } else if (request.kind === "stop") {
    cleanup();
    reply({ result: null });
    return false;
  } else {
    throw new Error(`unknown worker request: ${request.kind}`);
  }
  return true;
}
try {
  for await (const line of createInterface({ input: process.stdin, crlfDelay: Infinity })) {
    try {
      if (!(await handle(JSON.parse(line)))) {
        break;
      }
    } catch (error) {
      reply({ error: error instanceof Error ? error.message : String(error) });
    }
  }
} finally {
  cleanup();
}
