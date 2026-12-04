// The contract between the runner and a metric script.
//
// A metric script exports one `MetricImplementation`; pillars.json supplies
// its pillar and summary in the dispatcher. It measures, never writes to the
// repository, and returns one result per target in its row of the Goal
// Metrics tables (docs/compiler/goals.md). A target the
// `hd` under test cannot be measured on, such as `hd fmt` on an `hd` with
// no formatter, is `n/a` with a reason: it never fails the run and never
// gets a made-up value.

import type { HdCommand } from "./hd.ts";

/** The Arena pillar of a metric; `gate` is the correctness prerequisite. */
export type Pillar = 1 | 2 | 3 | "gate";

export type Status = "pass" | "fail" | "n/a";

export interface TargetResult {
  /** The metric script, as `edit-latency`. */
  readonly metric: string;
  /** What this line measures, as `p95 after an edit`. */
  readonly name: string;
  /** The measured value, formatted with its unit; `-` for n/a. */
  readonly value: string;
  /** The target, as `≤ 200 ms`. */
  readonly target: string;
  readonly status: Status;
  /** Why a target is n/a or failed, or extra detail. */
  readonly note?: string;
}

export interface MetricContext {
  readonly hd: HdCommand;
  /** The repository root, for reading corpus files. Never written. */
  readonly repoRoot: string;
  /** Prints a progress line to stderr. */
  readonly log: (line: string) => void;
  /** `--suite`: run the metrics that take minutes, such as the `conformance` pass rate. */
  readonly suite?: boolean;
  /** `--max`: also run the largest scales, such as 64 concurrent processes. */
  readonly max?: boolean;
  /** `--long`: run the long soak tests at full length, as 10 minutes of `long-run-memory`. */
  readonly long?: boolean;
}

export interface Metric {
  readonly name: string;
  readonly pillar: Pillar;
  /** One line: what the script measures. */
  readonly summary: string;
  readonly run: (context: MetricContext) => Promise<TargetResult[]>;
}

export type Unit =
  | "ms"
  | "s"
  | "%"
  | "bytes"
  | "MB"
  | "tokens"
  | "count"
  | "x"
  | "exponent"
  | "ns"
  | "us"
  | "MB/s"
  | "per-s"
  | "B/iter";

/** Two significant digits below 10, else whole numbers. */
const fine = (value: number): string =>
  Math.abs(value) < 10 ? value.toFixed(Math.abs(value) < 1 ? 2 : 1) : String(Math.round(value));

const FORMATTERS: Partial<Record<Unit, (value: number) => string>> = {
  ns: (value) => `${fine(value)} ns`,
  us: (value) => `${fine(value)} µs`,
  "MB/s": (value) => `${fine(value)} MB/s`,
  "B/iter": (value) => `${fine(value)} B/iter`,
  s: (value) => `${value.toFixed(1)} s`,
  "%": (value) => `${(value * 100).toFixed(1)}%`,
  bytes: (value) => `${Math.round(value)} B`,
  MB: (value) => `${(value / (1024 * 1024)).toFixed(1)} MB`,
  tokens: (value) => `${Math.round(value)} tokens`,
  count: (value) => String(Math.round(value)),
  x: (value) => `${value.toFixed(2)}x`,
  exponent: (value) => value.toFixed(2),
};

export function formatValue(value: number, unit: Unit): string {
  if (!Number.isFinite(value)) {
    return String(value);
  }
  const format = FORMATTERS[unit];
  if (format) {
    return format(value);
  }
  switch (unit) {
    case "per-s":
      if (value >= 1e6) {
        return `${(value / 1e6).toFixed(1)}M/s`;
      }
      return value >= 10_000 ? `${(value / 1000).toFixed(0)}k/s` : `${fine(value)}/s`;
    case "ms":
      return `${value < 10 ? value.toFixed(1) : Math.round(value)} ms`;
    default:
      throw new Error(`missing formatter for ${unit}`);
  }
}

/**
 * Judges a measured value against a limit. `at-most` passes when the value
 * is at or below the limit; `at-least` when it is at or above it. For `MB`
 * and `%`, both the value and the limit use the base unit: bytes, and a
 * share in 0..1.
 */
export function judge(
  metric: string,
  name: string,
  value: number,
  ...[limit, unit, direction = "at-most", note]: [number, Unit, ("at-most" | "at-least")?, string?]
): TargetResult {
  const ok = Number.isFinite(value) && (direction === "at-most" ? value <= limit : value >= limit);
  return {
    metric,
    name,
    value: formatValue(value, unit),
    target: `${direction === "at-most" ? "≤" : "≥"} ${formatValue(limit, unit)}`,
    status: ok ? "pass" : "fail",
    ...(note === undefined ? {} : { note }),
  };
}

/** A target that holds or not, with no number, as "byte-identical". */
export function judgeBool(
  metric: string,
  name: string,
  ok: boolean,
  ...[target, value, note]: [string, string, string?]
): TargetResult {
  return {
    metric,
    name,
    value,
    target,
    status: ok ? "pass" : "fail",
    ...(note === undefined ? {} : { note }),
  };
}

/** A target this `hd` cannot be measured on. */
export const notApplicable = (
  metric: string,
  name: string,
  target: string,
  reason: string,
): TargetResult => ({
  metric,
  name,
  value: "-",
  target,
  status: "n/a",
  note: `not supported by this hd: ${reason}`,
});

/** A target that failed to produce a value, as when every run timed out. */
export const failed = (
  metric: string,
  name: string,
  target: string,
  reason: string,
): TargetResult => ({ metric, name, value: "-", target, status: "fail", note: reason });

/** The message of a thrown value, for a failed line's note. */
export const errorText = (error: unknown): string =>
  error instanceof Error ? error.message : String(error);

/** Measurement implementations share their pillar metadata through pillars.json. */
export type MetricImplementation = Omit<Metric, "pillar" | "summary">;
