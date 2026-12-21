import assert from "node:assert/strict";
import test from "node:test";
import { syntaxDiagnosticCodes } from "../src/syntax-diagnostics.ts";

test("syntax diagnostic selection preserves known names and parse precedence", () => {
  const readme =
    "| Error | `syntax` `type` |\n| Boundary failure | `boundary` |\n| Warning | `warning` |\n";
  const fixture = (path: string) => {
    assert.notEqual(path, "type.hd");
    return "bad # diagnostic: " + path.slice(0, -3) + "\r\n";
  };
  const cases =
    "path\tphase\texpectation\tspecification\nsyntax.hd\tparse\treject\tx\ntype.hd\ttype\treject\tx\nboundary.hd\tparse\treject\tx\nunknown.hd\tparse\treject\tx\nwarning.hd\tparse\treject\tx\n";
  assert.deepEqual([...syntaxDiagnosticCodes(readme, cases, fixture)].sort(), [
    "boundary",
    "syntax",
    "warning",
  ]);
  assert.deepEqual(
    [...syntaxDiagnosticCodes(readme, cases.replaceAll("\n", "\r\n"), fixture)].sort(),
    ["boundary", "syntax", "warning"],
  );
});

test("syntax diagnostic selection supports reordered columns and rejects missing ones", () => {
  assert.deepEqual(
    [
      ...syntaxDiagnosticCodes(
        "| Error | `syntax` |\n",
        "expectation\tphase\tpath\nreject\tparse\tx.hd\n",
        () => "# diagnostic: syntax",
      ),
    ],
    ["syntax"],
  );
  assert.throws(
    () => syntaxDiagnosticCodes("", "path\texpectation\n", () => ""),
    /cases.tsv lacks path, phase or expectation/,
  );
});
