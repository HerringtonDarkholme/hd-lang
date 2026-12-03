// Prints rebar's measurements (`rebar measure` CSV) as markdown: one row per
// benchmark hd ran, the median as a ratio to Rust `regex`, ranked by the
// hd/Wasmtime ratio; then the geometric mean per engine, and every error,
// which for hd is a wrong count or a crash.
// usage: node bench/rebar/report.ts MEASUREMENTS.csv
import { readFileSync } from "node:fs";

const ENGINES = ["rust/regex", "hd/wasmtime", "hd/node", "go/regexp", "pcre2", "javascript/v8"];
const UNITS: Record<string, number> = { ns: 1, us: 1e3, ms: 1e6, s: 1e9 };

// One CSV record; rebar quotes a field that holds a comma or a quote.
function fields(line: string): string[] {
    const out: string[] = [];
    let at = 0;
    while (at <= line.length) {
        if (line[at] === '"') {
            let value = "";
            at++;
            while (at < line.length && !(line[at] === '"' && line[at + 1] !== '"')) {
                value += line[at];
                at += line[at] === '"' ? 2 : 1;
            }
            out.push(value);
            at += 2;
        } else {
            const end = line.indexOf(",", at) < 0 ? line.length : line.indexOf(",", at);
            out.push(line.slice(at, end));
            at = end + 1;
        }
    }
    return out;
}

function nanos(text: string): number {
    const match = /^([0-9.]+)(ns|us|ms|s)$/.exec(text);
    if (match === null) throw new Error(`unreadable duration '${text}'`);
    return Number(match[1]) * UNITS[match[2]];
}

function show(ns: number): string {
    for (const [unit, scale] of [["s", 1e9], ["ms", 1e6], ["us", 1e3]] as const) {
        if (ns >= scale) return `${(ns / scale).toPrecision(3)} ${unit}`;
    }
    return `${ns.toPrecision(3)} ns`;
}

const [header, ...rows] = readFileSync(process.argv[2], "utf8").trim().split("\n").map(fields);
const column = (name: string) => header.indexOf(name);
const medians = new Map<string, Map<string, number>>();
const errors: string[] = [];
for (const row of rows) {
    const [bench, engine, err] = [row[column("name")], row[column("engine")], row[column("err")]];
    if (err !== "") {
        errors.push(`- ${bench} on ${engine}: ${err}`);
        continue;
    }
    if (!medians.has(bench)) medians.set(bench, new Map());
    medians.get(bench)!.set(engine, nanos(row[column("median")]));
}

const ranked = [...medians].filter(([, times]) => times.has("rust/regex") && (times.has("hd/wasmtime") || times.has("hd/node")));
const ratio = (times: Map<string, number>, engine: string) => times.get(engine)! / times.get("rust/regex")!;
ranked.sort(([, a], [, b]) => (ratio(b, "hd/wasmtime") || 0) - (ratio(a, "hd/wasmtime") || 0));

console.log(`| benchmark | Rust regex | ${ENGINES.slice(1).join(" | ")} |`);
console.log(`| --- | ---: | ${ENGINES.slice(1).map(() => "---:").join(" | ")} |`);
for (const [bench, times] of ranked) {
    const cells = ENGINES.slice(1).map((engine) => (times.has(engine) ? `${ratio(times, engine).toFixed(2)}×` : "-"));
    console.log(`| ${bench} | ${show(times.get("rust/regex")!)} | ${cells.join(" | ")} |`);
}

console.log(`\nGeometric mean of the ratio to Rust regex, over the benchmarks each engine ran:\n`);
for (const engine of ENGINES.slice(1)) {
    const logs = ranked.filter(([, times]) => times.has(engine)).map(([, times]) => Math.log(ratio(times, engine)));
    if (logs.length === 0) continue;
    const mean = Math.exp(logs.reduce((sum, value) => sum + value, 0) / logs.length);
    console.log(`- ${engine}: ${mean.toFixed(2)}× over ${logs.length}`);
}
if (errors.length > 0) console.log(`\nErrors (an hd error is a wrong count or a crash):\n\n${errors.join("\n")}`);
