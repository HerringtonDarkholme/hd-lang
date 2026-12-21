/** The known diagnostic names owned by parsing, used by the website's syntax checks. */
export function syntaxDiagnosticCodes(
  readme: string,
  cases: string,
  readFixture: (path: string) => string,
): ReadonlySet<string> {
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
  const lines = cases.trimEnd().split(/\r?\n/);
  const header = lines.shift()?.split("\t") ?? [];
  const pathAt = header.indexOf("path");
  const phaseAt = header.indexOf("phase");
  const expectationAt = header.indexOf("expectation");
  if (pathAt < 0 || phaseAt < 0 || expectationAt < 0) {
    throw new Error("cases.tsv lacks path, phase or expectation");
  }
  const parse = new Set<string>();
  // Parse wins over boundary/type ownership in the original classifier.
  for (const line of lines) {
    const fields = line.split("\t");
    if (fields[phaseAt] !== "parse" || fields[expectationAt] !== "reject") {
      continue;
    }
    const path = fields[pathAt]!;
    const marker = /# diagnostic: ([a-z0-9-]+)[ \t]*$/m.exec(readFixture(path));
    if (!marker) {
      throw new Error("Missing diagnostic marker in " + path);
    }
    if (known.has(marker[1]!)) {
      parse.add(marker[1]!);
    }
  }
  return parse;
}
