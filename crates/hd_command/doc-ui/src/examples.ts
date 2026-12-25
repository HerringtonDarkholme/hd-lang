// DESIGN.md I5. The doc-test row and browser imports must both be known.

export interface Example {
  source: string;
  /** Set only by the site build after a browser-target link check. */
  linked?: true;
  /** First error code from the site's browser-target check, when known. */
  diagnostic?: string;
  repl?: { input?: Segment[]; capabilities: string[] };
}

// See docs/compiler/live-execution.md. Http is origin-scoped and the
// imports alone cannot prove the requested origin. Unknowns stay hidden.
const grants = new Set(["Args", "Clock", "Console", "Random"]);

export function granted(keys: unknown): boolean {
  return Array.isArray(keys) && keys.every((key) => typeof key === "string" && grants.has(key));
}

/** Only name requirements present in the compiler's example metadata. */
export function missingGrants(example: Example): string[] {
  const keys = example.repl?.capabilities;
  if (!Array.isArray(keys)) {
    return [];
  }
  return keys.filter((key) => typeof key === "string" && key !== "" && !grants.has(key));
}

/** Literal lines, or shown lines `from..to`, each nonempty one padded. */
type Segment = string | [from: number, to: number, pad: number];

// The compiler sends the REPL input as segments over the shown source
// (`example_input` in data.rs): the source once, with the imports and the
// wrapping that keeps the example one function around it.
export function exampleInput(example: Example): string {
  const run = example.repl;
  if (!run || typeof example.source !== "string" || !Array.isArray(run.input)) {
    return "";
  }
  const shown = example.source.split("\n");
  return run.input
    .flatMap((part) =>
      typeof part === "string"
        ? [part]
        : shown
            .slice(part[0], part[1])
            .map((line) => (line === "" ? line : " ".repeat(part[2]) + line)),
    )
    .join("\n");
}

export function runnable(example: Example): boolean {
  const run = example.repl;
  return granted(run?.capabilities) && exampleInput(example).trim() !== "";
}
