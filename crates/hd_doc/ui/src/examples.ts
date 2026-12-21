// HD_DOC.md I5. The doc-test row and browser imports must both be known.

export interface Example {
  source: string;
  /** Set only by the site build after a browser-target link check. */
  linked?: true;
  /** First error code from the site's browser-target check, when known. */
  diagnostic?: string;
  repl?: { input?: string; prefix?: string; capabilities: string[] };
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

// Most examples reuse the source verbatim. The compiler supplies missing
// imports or, when declarations moved, the complete reordered input.
export function exampleInput(example: Example): string {
  const run = example.repl;
  if (!run || typeof example.source !== "string") {
    return "";
  }
  if (run.input !== undefined) {
    return typeof run.input === "string" ? run.input : "";
  }
  return (run.prefix ?? "") + example.source;
}

export function runnable(example: Example): boolean {
  const run = example.repl;
  return granted(run?.capabilities) && exampleInput(example).trim() !== "";
}
