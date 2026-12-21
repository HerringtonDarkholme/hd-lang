// HD_DOC.md I5. The doc-test row and browser imports must both be known.

export interface Example {
  source: string;
  /** Set only by the site build after a browser-target link check. */
  linked?: true;
  repl?: { input: string | number; capabilities: string[] };
}

// See docs/compiler/live-execution.md. Http is origin-scoped and the
// imports alone cannot prove the requested origin. Unknowns stay hidden.
const grants = new Set(["Args", "Clock", "Console", "Random"]);

export function granted(keys: unknown): boolean {
  return Array.isArray(keys) && keys.every((key) => typeof key === "string" && grants.has(key));
}

// A line split encodes the common case without duplicating every example.
// The compiler emits a literal input when declarations moved or it added code.
export function exampleInput(example: Example): string {
  const input = example.repl?.input;
  if (typeof input === "string") {
    return input;
  }
  if (
    typeof input !== "number" ||
    !Number.isSafeInteger(input) ||
    input < 0 ||
    typeof example.source !== "string"
  ) {
    return "";
  }
  const lines = example.source.split("\n");
  if (input >= lines.length) {
    return "";
  }
  const body = lines.slice(input).map((line) => (line.trim() ? "    " + line : line));
  return [
    "use std.testing.{assert, assert_equal}",
    ...lines.slice(0, input),
    "if true:",
    ...body,
    "",
  ].join("\n");
}

export function runnable(example: Example): boolean {
  const run = example.repl;
  return granted(run?.capabilities) && exampleInput(example).trim() !== "";
}
