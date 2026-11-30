/** The known diagnostic names owned by parsing, used by the website's syntax checks. */
export function syntaxDiagnosticCodes(readme: string, cases: string): ReadonlySet<string> {
  const known = new Set<string>();
  for (const line of readme.split("\n")) {
    const row = /^\| (Error[^|]*|Warning|Lint finding[^|]*|Boundary failure) \| (.*) \|$/.exec(
      line,
    );
    if (row) {
      for (const match of row[2]!.matchAll(/`([a-z0-9-]+)`/g)) {
        known.add(match[1]!);
      }
    }
  }
  const lines = cases.trimEnd().split("\n");
  const header = lines.shift()?.split("\t") ?? [];
  const phaseAt = header.indexOf("phase");
  const expectationAt = header.indexOf("expectation");
  if (phaseAt < 0 || expectationAt < 0) {
    throw new Error("cases.tsv lacks phase or expectation");
  }
  const parse = new Set<string>();
  // Parse wins over boundary/type ownership in the original classifier.
  for (const line of lines) {
    const fields = line.split("\t");
    const match = /^reject:(.*)$/.exec(fields[expectationAt] ?? "");
    if (fields[phaseAt] === "parse" && match && known.has(match[1]!)) {
      parse.add(match[1]!);
    }
  }
  return parse;
}
