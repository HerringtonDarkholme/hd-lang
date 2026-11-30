import assert from "node:assert/strict";
import test from "node:test";
import { syntaxDiagnosticCodes } from "../src/syntax-diagnostics.ts";

test("syntax diagnostic selection preserves known names and parse precedence", () => {
  const readme =
    "| Error | `syntax` `type` |\n| Boundary failure | `boundary` |\n| Warning | `warning` |\n";
  const cases =
    "path\tphase\texpectation\tspecification\nparse.hd\tparse\treject:syntax\tx\ntype.hd\ttype\treject:type\tx\nboundary.hd\tparse\treject:boundary\tx\nunknown.hd\tparse\treject:unknown\tx\nwarning.hd\tparse\treject:warning\tx\n";
  assert.deepEqual([...syntaxDiagnosticCodes(readme, cases)].sort(), [
    "boundary",
    "syntax",
    "warning",
  ]);
  assert.deepEqual([...syntaxDiagnosticCodes(readme, cases.replaceAll("\n", "\r\n"))].sort(), [
    "boundary",
    "syntax",
    "warning",
  ]);
});

test("syntax diagnostic selection supports reordered columns and rejects missing ones", () => {
  assert.deepEqual(
    [
      ...syntaxDiagnosticCodes(
        "| Error | `syntax` |\n",
        "expectation\tphase\nreject:syntax\tparse\n",
      ),
    ],
    ["syntax"],
  );
  assert.throws(
    () => syntaxDiagnosticCodes("", "path\texpectation\n"),
    /cases.tsv lacks phase or expectation/,
  );
});
