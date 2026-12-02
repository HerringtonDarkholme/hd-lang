// Shared verdict support for the remaining conservative-sites runner.
import { existsSync, readFileSync, writeFileSync } from "node:fs";

export interface Comparison {
  table: string;
  increases: string[];
  decreases: string[];
}

const signed = (delta: bigint | number) => `${delta > 0 ? "+" : ""}${delta}`;

/** Sorts one metric's move from `before` to `after` into the comparison's lists. */
export function judge(into: Comparison, what: string, before: bigint, after: bigint): string {
  const line = `${what} ${before} -> ${after} (${signed(after - before)})`;
  if (after > before) {
    into.increases.push(line);
  } else if (after < before) {
    into.decreases.push(line);
  }
  return signed(after - before);
}

/**
 * The verdict both gates share. Without a base it only reports. An increase
 * fails unless a commit in the change carries `Cost-OK: <reason>` (`costOk`).
 */
export function verdict(
  comparison: Comparison,
  hasBase: boolean,
  costOk?: string,
): { text: string; failed: boolean } {
  const list = (lines: string[]) => lines.map((line) => `- ${line}\n`).join("");
  if (!hasBase) {
    return { text: "No stored main measurement to compare with: report only.\n", failed: false };
  }
  let text = comparison.decreases.length
    ? `Decreases from the base:\n\n${list(comparison.decreases)}\n`
    : "";
  const failed = comparison.increases.length > 0 && !costOk?.trim();
  if (!comparison.increases.length) {
    text += "No increase over the base.\n";
  } else if (failed) {
    text += `Increases over the base. Explain them in a \`Cost-OK: <reason>\` line of a commit message in the change:\n\n${list(comparison.increases)}`;
  } else {
    text += `Increases over the base, accepted by \`Cost-OK: ${costOk}\`:\n\n${list(comparison.increases)}`;
  }
  return { text, failed };
}

/**
 * The end of both gates: read the base measurement at `--base` if there is
 * one, compare, write `summary.md` and fail the process on an increase that
 * `--cost-ok` does not explain. A base this code can't read (another format)
 * is reported only.
 */
export function gate<Base>(
  output: string,
  options: Map<string, string>,
  read: (text: string) => Base,
  compare: (base?: Base) => Comparison,
): void {
  const basePath = options.get("--base");
  const costOk = options.get("--cost-ok");
  let base: Base | undefined;
  if (basePath && existsSync(basePath)) {
    try {
      base = read(readFileSync(basePath, "utf8"));
    } catch (error) {
      process.stderr.write(`::warning::unreadable base ${basePath} (${error}): report only\n`);
    }
  }
  const comparison = compare(base);
  const { text, failed } = verdict(comparison, base !== undefined, costOk);
  writeFileSync(`${output}/summary.md`, `${text}\n${comparison.table}`);
  process.stdout.write(`${text}\n${comparison.table}`);
  if (failed) {
    process.stderr.write(`${comparison.increases.join("\n")}\nno Cost-OK line in the change\n`);
    process.exitCode = 1;
  }
}
