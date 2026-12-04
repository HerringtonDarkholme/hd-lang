// Metadata is read without importing every measurement implementation.
import { readFileSync } from "node:fs";
import type { Metric, MetricImplementation, Pillar } from "../lib/metric.ts";

interface Definition {
  readonly pillar: Pillar;
  readonly summary: string;
  readonly task?: string;
}
export const definitions = JSON.parse(
  readFileSync(new URL("../pillars.json", import.meta.url), "utf8"),
) as Record<string, Definition>;
export const METRICS: readonly Metric[] = Object.entries(definitions)
  .filter(([, definition]) => !definition.task)
  .map(([name, definition]) => ({
    name,
    pillar: definition.pillar,
    summary: definition.summary,
    async run(context) {
      // ESM retains the module and its shared outcome caches across metrics.
      const module = (await import(`./${name}.ts`)) as Record<string, MetricImplementation>;
      const exported = name.replace(/-([a-z])/g, (_, letter: string) => letter.toUpperCase());
      return module[exported]!.run(context);
    },
  }));
