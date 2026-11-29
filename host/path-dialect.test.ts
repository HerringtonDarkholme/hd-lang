import assert from "node:assert/strict";
import { test } from "node:test";
import { createCoreHost } from "./core.ts";

for (const [separator, expected] of [
  ["/", 0],
  ["\\", 1],
] as const) {
  test(`runtime path fact follows the immutable ${separator} host dialect without grants`, () => {
    const messages: string[] = [];
    const host = createCoreHost(
      { out: (value) => messages.push(value), err: (value) => messages.push(value) },
      { grants: { Env: false, Sys: false } },
      { sep: separator, providers: () => ({ traits: {} }) },
    );
    try {
      const fact = host.imports["hd:rt"]!["path_is_windows"] as () => number;
      assert.equal(fact(), expected);
      assert.equal(fact(), expected);
      assert.deepEqual(messages, []);
    } finally {
      host.close();
    }
  });
}
