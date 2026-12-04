// Metadata is read without importing every measurement implementation.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { Metric, MetricImplementation, Pillar } from "../lib/metric.ts";
import { runProcess } from "../lib/hd.ts";
import { makeTempDir } from "../lib/tmp.ts";

interface Definition {
  readonly pillar: Pillar;
  readonly summary: string;
  readonly task?: string;
}
export const definitions = JSON.parse(
  readFileSync(new URL("../pillars.json", import.meta.url), "utf8"),
) as Record<string, Definition>;
export const METRICS: readonly Metric[] = Object.entries(definitions).map(([name, definition]) => ({
  name,
  pillar: definition.pillar,
  summary: definition.summary,
  async run(context) {
    if (definition.task) {
      return hdMetric(name, definition.task).run(context);
    }
    // ESM retains the module and its shared outcome caches across metrics.
    const module = (await import(`./${name}.ts`)) as Record<string, MetricImplementation>;
    const exported = name.replace(/-([a-z])/g, (_, letter: string) => letter.toUpperCase());
    return module[exported]!.run(context);
  },
}));

// Transitional dispatcher only: the metric implementation lives in the HD task.
function hdMetric(name: string, task: string): MetricImplementation {
  return {
    name,
    async run(context) {
      const directory = makeTempDir(name);
      const result = await runProcess(
        [
          "bash",
          join(context.repoRoot, "scripts", "hd-tools.sh"),
          task,
          "--directory",
          directory,
          "--cache-env",
          JSON.stringify(process.env.HD_CACHE ?? null),
          "--",
          ...context.hd.argv,
        ],
        {
          cwd: context.repoRoot,
          timeoutMs: 180_000,
          env: {
            HD_CACHE: process.env.HD_TOOLS_CACHE ?? join(context.repoRoot, "target", "tools-cache"),
          },
        },
      );
      if (result.timedOut || result.status !== 0) {
        throw new Error(result.stderr.trim() || `${task} failed`);
      }
      return JSON.parse(result.stdout);
    },
  };
}
