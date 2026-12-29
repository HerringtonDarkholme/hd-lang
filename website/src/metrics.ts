/**
 * The Daily Metrics page, from the metrics-data branch
 * (bench/metrics/README.md): the pillars and their philosophy, one trend
 * chart of metrics met per pillar, one goal-distance chart per pillar (a
 * bar per metric), and a table of every target.
 */
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
// Read the same ordered catalogue as the hd runner; load no measurement engine.
const METRICS = Object.entries(
  JSON.parse(
    readFileSync(new URL("../../bench/metrics/pillars.json", import.meta.url), "utf8"),
  ) as Record<string, { pillar: number | "gate" }>,
).map(([name, definition]) => ({ name, pillar: definition.pillar }));
import { escapeHtml, type Heading } from "./markdown.ts";
import { REPOSITORY_URL } from "./pages.ts";

const BRANCH = `${REPOSITORY_URL}/tree/metrics-data`;

type Status = "pass" | "fail" | "n/a";

interface Comparison {
  readonly amount: number;
  readonly unit: string;
  readonly direction: "max" | "min";
  readonly limit: number;
}

interface Series {
  readonly metric: string;
  readonly name: string;
  readonly target: string;
  readonly comparison?: Comparison;
  readonly note?: string;
  readonly status: Status;
  readonly value: string;
}

function parseHistory(text: string): { header: string[]; rows: string[][] } {
  const [header = [], ...rows] = text
    .trimEnd()
    .split("\n")
    .map((line) => line.split("\t"));
  return { header, rows };
}

/** Historical rows supply only status. Goals and measurements always come
 * from a single snapshot. Legacy display strings have no numeric meaning. */
function loadSeries(dir: string) {
  const { header, rows } = parseHistory(readFileSync(join(dir, "history.tsv"), "utf8"));
  const columns = new Map(header.map((name, index) => [name, index]));
  const finished = columns.get("finished")!;

  rows.sort((left, right) => left[finished].localeCompare(right[finished]));
  const daily = join(dir, "daily");
  // cost: list D snapshots once and sort their fixed-width names in O(D log D).
  const newest = existsSync(daily)
    ? readdirSync(daily)
        .filter((name) => name.endsWith(".json"))
        .sort()
        .at(-1)
    : undefined;
  const snapshot: {
    finished: string;
    results: Series[];
  } = newest
    ? JSON.parse(readFileSync(join(daily, newest), "utf8"))
    : { finished: "", results: [] };
  // A site build can precede the first new daily run. Identify the retired
  // probes by catalogue key, never by parsing measurements or goal text.
  const series = snapshot.results.filter(
    ({ metric, name }) =>
      !(metric === "allocations" && name.endsWith(", bytes per iteration")) &&
      !(metric === "runtime" && name.endsWith("hd / Node")),
  );
  if (series.length !== snapshot.results.length) {
    const current = new Set(series.map((item) => item.metric));
    // cost: one linear scan for legacy-only families, one placeholder each.
    for (const { metric } of snapshot.results) {
      if (!current.has(metric)) {
        current.add(metric);
        series.push({
          metric,
          name: metric === "allocations" ? "Guest allocator events" : "hd vs Rust and Go",
          value: "unknown",
          status: "n/a",
          target: "—",
          note: "This run predates the current measurement.",
        });
      }
    }
  }
  const active = new Set(series.map((item) => JSON.stringify([item.metric, item.name])));
  // A rotated target can disappear from the snapshot without retiring its family.
  // cost: one header scan and one lookup per stored family per run.
  const votes = header.flatMap((key, index) =>
    key.startsWith("family ") ? [{ metric: key.slice(7), index }] : [],
  );
  const history = rows.filter(
    (row) => row[finished] <= snapshot.finished && votes.some(({ index }) => Boolean(row[index])),
  );
  const retired = header
    .filter((key) => key.startsWith("value ") && !active.has(key.slice(6)))
    .map((key) => (JSON.parse(key.slice(6)) as string[]).join(" / "));
  return { series, latest: snapshot.finished, retired, history, votes, finished };
}

const STATUS_LABEL: Record<Status, string> = { pass: "✓ met", fail: "✗ missed", "n/a": "– n/a" };

export interface Pillar {
  readonly key: string;
  readonly title: string;
  readonly question: string;
  readonly explain: string;
}

// The Agentic Programming Language Arena (docs/compiler/goals.md). The home
// page shows the three pillars, without the gate.
export const PILLARS: readonly Pillar[] = [
  {
    key: "1",
    title: "Single-agent development cost",
    question: "How cheaply does one agent get a correct program?",
    explain:
      "Compile and test latency is agent wait time; clear, short, well-placed diagnostics and fix-its that resolve mistakes are fewer retries and fewer tokens.",
  },
  {
    key: "2",
    title: "Agent scalability",
    question: "How much useful work do N agents do on one machine?",
    explain:
      "CPU, memory and disk per check, startup, behaviour under concurrency, and caches that are shared, bounded and safe to write at once.",
  },
  {
    key: "3",
    title: "Artifact quality",
    question: "How good is the program the agents produced?",
    explain:
      "Compare the run time on hd's own engine with native Rust and Go, and track guest allocations, binary size, host calls, serialization and memory growth.",
  },
  {
    key: "gate",
    title: "Correctness gate",
    question: "Is the compiler right?",
    explain:
      "Conformance and incremental soundness. A faster wrong result is not better, so this is a prerequisite rather than a pillar.",
  },
];

// Slots 1-4 of the dataviz reference palette, light and dark; pillars keep
// their colour on every chart.
const PILLAR_COLOUR = ["metric-c1", "metric-c2", "metric-c3", "metric-c4"];

/** How far a value is from its goal: 1 is the goal, below 1 meets it. */
function goalRatio(series: Series): number | null {
  const comparison = series.comparison;
  if (
    !comparison ||
    !comparison.unit ||
    !(comparison.limit > 0) ||
    !(comparison.amount >= 0) ||
    !Number.isFinite(comparison.limit) ||
    !Number.isFinite(comparison.amount)
  ) {
    return null;
  }
  if (comparison.direction === "max") {
    return comparison.amount / comparison.limit;
  }
  if (comparison.direction === "min" && comparison.amount > 0) {
    return comparison.limit / comparison.amount;
  }
  return null;
}

interface Group {
  readonly metric: string;
  readonly targets: readonly Series[];
  readonly status: Status;
  /** The worst target's ratio to its goal, when any target has one. */
  readonly ratio: number | null;
  readonly worst: Series;
}

// Every required member must pass before a family can count as met.
function combine(left: Status, right: Status): Status {
  if (left === "fail" || right === "fail") {
    return "fail";
  }
  return left === "pass" && right === "pass" ? "pass" : "n/a";
}

function groups(series: readonly Series[]): Group[] {
  const by = Map.groupBy(series, (item) => item.metric);
  return [...by].map(([metric, targets]) => {
    const status = targets.reduce<Status>((prior, item) => combine(prior, item.status), "pass");
    const candidates = targets.filter((item) => item.status === status);
    // An absent reading must not look like a passing bar from its neighbour.
    const error = candidates.find((item) => item.value === "-");
    let worst = error ?? candidates[0];
    let ratio = goalRatio(worst);
    if (!error && status !== "n/a") {
      for (const target of candidates) {
        const next = goalRatio(target);
        if (next !== null && (ratio === null || next > ratio)) {
          ratio = next;
          worst = target;
        }
      }
    } else {
      ratio = null;
    }
    return { metric, targets, status, ratio, worst };
  });
}

/** A family has one vote regardless of how many shapes it generates. */
function metShare(history: string[][], indices: number[]): (number | null)[] {
  // cost: visit each family column once per run across all pillars.
  return history.map((row) => {
    let measured = 0;
    let passed = 0;
    for (const index of indices) {
      const status = row[index];
      if (status === "pass" || status === "fail") {
        measured++;
      }
      if (status === "pass") {
        passed++;
      }
    }
    return measured ? (100 * passed) / measured : null;
  });
}

function shortDate(iso: string): string {
  return iso.slice(5, 16).replace("T", " ");
}

/** One line per pillar: the share of its targets met, run by run. */
function trendChart(
  lines: { pillar: Pillar; colour: string; values: (number | null)[] }[],
  runs: readonly string[],
): string {
  const width = 720;
  const height = 220;
  const pad = { left: 40, right: 150, top: 12, bottom: 28 };
  const runCount = runs.length;
  const xPosition = (i: number): number =>
    runCount === 1
      ? pad.left + (width - pad.left - pad.right) / 2
      : pad.left + (i * (width - pad.left - pad.right)) / (runCount - 1);
  const yPosition = (percent: number): number =>
    pad.top + ((100 - percent) * (height - pad.top - pad.bottom)) / 100;
  const grid = [0, 50, 100]
    .map(
      (percent) =>
        `<line class="metric-grid-line" x1="${pad.left}" x2="${width - pad.right}" y1="${yPosition(percent)}" y2="${yPosition(percent)}"/><text class="metric-tick" x="${pad.left - 6}" y="${yPosition(percent) + 4}" text-anchor="end">${percent}%</text>`,
    )
    .join("");
  const axis = runCount
    ? `<text class="metric-tick" x="${xPosition(0)}" y="${height - 8}" text-anchor="${runCount === 1 ? "middle" : "start"}">${escapeHtml(shortDate(runs[0]!))}</text>${runCount > 1 ? `<text class="metric-tick" x="${xPosition(runCount - 1)}" y="${height - 8}" text-anchor="end">${escapeHtml(shortDate(runs[runCount - 1]!))}</text>` : ""}`
    : "";
  const labels: { x: number; y: number; text: string }[] = [];
  const marks = lines
    .map(({ pillar, colour, values }) => {
      const pts = values
        .map((percent, i) =>
          percent === null ? null : `${xPosition(i).toFixed(1)},${yPosition(percent).toFixed(1)}`,
        )
        .filter((item): item is string => item !== null);
      const last = values.findLastIndex((value) => value !== null);
      const line =
        pts.length > 1
          ? `<polyline class="metric-series ${colour}" points="${pts.join(" ")}"/>`
          : "";
      const dots = values
        .map((percent, i) =>
          percent === null
            ? ""
            : `<g class="metric-point ${colour}"><circle class="metric-hit" cx="${xPosition(i).toFixed(1)}" cy="${yPosition(percent).toFixed(1)}" r="9"/><circle cx="${xPosition(i).toFixed(1)}" cy="${yPosition(percent).toFixed(1)}" r="4"/><title>${escapeHtml(`${pillar.title}, ${shortDate(runs[i]!)}: ${Math.round(percent)}% of metrics met`)}</title></g>`,
        )
        .join("");
      if (last >= 0) {
        labels.push({
          x: xPosition(last) + 10,
          y: yPosition(values[last]!) + 4,
          text: `${pillar.title} ${Math.round(values[last]!)}%`,
        });
      }
      return line + dots;
    })
    .join("");
  // Direct labels at the line ends, pushed apart so they never overlap.
  labels.sort((left, right) => left.y - right.y);
  for (let i = 1; i < labels.length; i++) {
    labels[i]!.y = Math.max(labels[i]!.y, labels[i - 1]!.y + 15);
  }
  const text = labels
    .map(
      (item) =>
        `<text class="metric-label" x="${item.x.toFixed(1)}" y="${item.y.toFixed(1)}">${escapeHtml(item.text)}</text>`,
    )
    .join("");
  return `<svg class="metric-trend" viewBox="0 0 ${width} ${height}" role="img" aria-label="Share of metrics met per pillar, per run">${grid}${axis}${marks}${text}</svg>`;
}

/** One bar per metric script: its worst target's distance from the goal. */
function goalChart(rows: readonly Group[]): string {
  const cap = 3;
  const rowHeight = 26;
  const width = 720;
  const labelWidth = 170;
  const valueWidth = 230;
  const plot = width - labelWidth - valueWidth;
  const height = rows.length * rowHeight + 24;
  const xPosition = (ratio: number): number => labelWidth + (Math.min(ratio, cap) / cap) * plot;
  const goalX = xPosition(1);
  const bars = rows
    .map((row, i) => {
      const top = 8 + i * rowHeight;
      const value = row.worst.value;
      let note: string;
      if (row.ratio !== null) {
        note = `${value} vs ${row.worst.target}${row.ratio > cap ? ` (${row.ratio.toFixed(1)}× goal)` : ""}`;
      } else if (row.status === "pass") {
        note = "met";
      } else if (row.status === "fail") {
        note = value === "-" ? "measurement failed" : "missed";
      } else {
        note = "n/a";
      }
      const bar =
        row.ratio === null
          ? ""
          : `<rect class="metric-bar is-${row.status === "n/a" ? "na" : row.status}" x="${labelWidth}" y="${top + 4}" width="${Math.max(2, xPosition(row.ratio) - labelWidth).toFixed(1)}" height="${rowHeight - 10}" rx="4"/>`;
      let icon = "–";
      if (row.status === "pass") {
        icon = "✓";
      } else if (row.status === "fail") {
        icon = "✗";
      }
      return `<g class="metric-row"><title>${escapeHtml(`${row.metric}: ${row.targets.length} target(s); worst ${row.worst.name}: ${note}`)}</title><text class="metric-row-label" x="${labelWidth - 10}" y="${top + rowHeight / 2 + 3}" text-anchor="end">${escapeHtml(row.metric)}</text>${bar}<text class="metric-row-note is-${row.status === "n/a" ? "na" : row.status}" x="${labelWidth + plot + 10}" y="${top + rowHeight / 2 + 3}">${icon} ${escapeHtml(note)}</text></g>`;
    })
    .join("");
  const goal = `<line class="metric-goal" x1="${goalX}" x2="${goalX}" y1="2" y2="${height - 18}"/><text class="metric-tick" x="${goalX}" y="${height - 4}" text-anchor="middle">goal</text><text class="metric-tick" x="${xPosition(cap)}" y="${height - 4}" text-anchor="end">${cap}× or worse</text>`;
  return `<svg class="metric-goals" viewBox="0 0 ${width} ${height}" role="img" aria-label="Each metric's worst target as a multiple of its goal">${goal}${bars}</svg>`;
}

/** The page body and its headings. */
export function metricsPage(dir: string | undefined): { body: string; headings: Heading[] } {
  const headings: Heading[] = [];
  const heading = (level: number, id: string, text: string): string => {
    headings.push({ level, id, text });
    return `<h${level} id="${id}">${escapeHtml(text)}</h${level}>`;
  };
  const intro = `${heading(1, "daily-goal-metrics", "Daily goal metrics")}
<p>hd is built for programs written by coding agents, so we judge it with the <a href="https://x.com/hd_nvim/status/2107634125083451468"><em>Agentic Programming Language Arena</em></a>: three pillars that ask what agent-driven development actually costs and produces. Each pillar is kept on its own and compared on a Pareto frontier rather than folded into one score, because a faster compiler that makes agents retry more is not a win. Compiler correctness is a gate in front of all three. Automated measurements run at 00:00 and 12:00 UTC. The Sunday 00:00 UTC run includes the longer weekly probes.</p>`;
  if (!dir || !existsSync(join(dir, "history.tsv"))) {
    return {
      headings,
      body: `${intro}<p>This build has no metrics data. The runs are on the <a href="${BRANCH}#readme">metrics-data branch</a>.</p>`,
    };
  }
  const { series, latest, retired, history, votes, finished } = loadSeries(dir);
  const pillarOf = new Map(METRICS.map((metric) => [metric.name, String(metric.pillar)]));
  const inPillar = (key: string): Series[] =>
    series.filter((item) => (pillarOf.get(item.metric) ?? "") === key);
  const runs = history.map((row) => row[finished]!);
  const parts = [intro];

  const card = (pillar: Pillar, i: number): string => {
    const targets = groups(inPillar(pillar.key));
    const met = targets.filter((item) => item.status === "pass").length;
    return `<div class="metric-pillar"><dt><span class="metric-swatch ${PILLAR_COLOUR[i]}"></span>${escapeHtml(pillar.title)}<span class="metric-count">${met} of ${targets.length} metrics met</span></dt><dd><strong>${escapeHtml(pillar.question)}</strong> ${escapeHtml(pillar.explain)}</dd></div>`;
  };
  const gate = PILLARS.findIndex((item) => item.key === "gate");
  parts.push(
    heading(2, "correctness-first", "First: correctness"),
    `<dl class="metric-pillars">${card(PILLARS[gate]!, gate)}</dl>`,
    heading(2, "the-pillars", "The three pillars"),
    `<dl class="metric-pillars">${PILLARS.map((item, i) => (item.key === "gate" ? "" : card(item, i))).join("")}</dl>`,
  );

  parts.push(
    heading(2, "trend", "Trend"),
    `<p class="metric-explain">Each metric has one vote per run. The trend shows the share met among measured metrics in the current catalogue. Missing results are excluded from the trend and remain visible in the table. Hover a point for its run.</p>`,
    runs.length
      ? `<p class="metric-explain">Recorded family votes begin ${escapeHtml(runs[0]!.slice(0, 16).replace("T", " "))} UTC. Earlier runs have no stored votes.</p>`
      : "<p>Waiting for the first run with recorded family votes.</p>",
    runs.length
      ? trendChart(
          PILLARS.map((pillar, i) => ({
            pillar,
            colour: PILLAR_COLOUR[i]!,
            values: metShare(
              history,
              votes
                .filter(({ metric }) => pillarOf.get(metric) === pillar.key)
                .map(({ index }) => index),
            ),
          })),
          runs,
        )
      : "",
  );

  PILLARS.forEach((pillar) => {
    const rows = groups(inPillar(pillar.key)).sort(
      (left, right) => (right.ratio ?? -1) - (left.ratio ?? -1),
    );
    if (rows.length === 0) {
      return;
    }
    parts.push(
      heading(2, `pillar-${pillar.key}`, pillar.title),
      `<p class="metric-explain">${escapeHtml(pillar.question)} Each bar is one metric, drawn at its worst target's distance from the goal: left of the dashed line meets it, right of it misses by that multiple. Metrics without a comparable numeric goal show their status. Unavailable readings appear as n/a. The full list of targets is in the table below.</p>`,
      goalChart(rows),
    );
  });

  headings.push({ level: 2, id: "all-targets", text: "All targets" });
  const rows = series
    .map((target) => {
      const pillar =
        PILLARS.find((item) => item.key === (pillarOf.get(target.metric) ?? ""))?.title ?? "Other";
      return `<tr><td>${escapeHtml(pillar)}</td><td>${escapeHtml(target.metric)}</td><td>${escapeHtml(target.name)}</td><td>${escapeHtml(target.value)}</td><td>${escapeHtml(target.target)}</td><td>${STATUS_LABEL[target.status]}</td><td>${escapeHtml(target.note ?? "")}</td></tr>`;
    })
    .join("");
  parts.push(
    `<h2 id="all-targets">All targets</h2><p class="metric-explain">Latest run: ${escapeHtml(latest.replace("T", " ").slice(0, 16))} UTC. History and raw data: the <a href="${BRANCH}#readme">metrics-data branch</a>.</p><details><summary>Every target, latest run</summary><table><thead><tr><th>Pillar</th><th>Metric</th><th>Target</th><th>Value</th><th>Goal</th><th>Status</th><th>Note</th></tr></thead><tbody>${rows}</tbody></table></details>`,
  );
  if (retired.length) {
    parts.push(
      `<details><summary>Historical targets absent from this run (${retired.length})</summary><ul>${retired.map((item) => `<li>${escapeHtml(item)}</li>`).join("")}</ul></details>`,
    );
  }
  return { body: parts.join("\n"), headings };
}
