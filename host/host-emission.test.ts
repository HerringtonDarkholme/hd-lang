import assert from "node:assert/strict";
import { test } from "node:test";
import { emitHostJavaScript } from "../scripts/host-emission.ts";

test("host emission rejects non-erasable TypeScript", () => {
  assert.throws(
    () => emitHostJavaScript("enum Direction { Left, Right }\n", "direction.ts"),
    /host emission: cannot strip direction\.ts/,
  );
});
