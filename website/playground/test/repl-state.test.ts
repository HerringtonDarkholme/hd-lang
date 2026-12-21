import assert from "node:assert/strict";
import test from "node:test";

import {
  MAX_SHARE_HASH,
  type SessionState,
  sessionFromHash,
  shareLink,
} from "../src/repl-state.ts";

const state = (overrides: Partial<SessionState> = {}): SessionState => ({
  files: { "src/main.hd": "pub fn main() -> void:\n    pass\n" },
  inputs: [
    [1, "x := 21"],
    [2, "x * 2"],
  ],
  next: 3,
  journal: Uint8Array.from([1, 2, 3, 250, 251, 252]),
  transcript: [
    { c: "repl-echo", t: "hd> x := 21", n: 1 },
    { c: "repl-out", t: "42 : usize" },
    { c: "repl-note", t: "restored: 2 inputs replayed" },
  ],
  ...overrides,
});

const KEPT = [
  { c: "repl-echo", t: "hd> x := 21", n: 1 },
  { c: "repl-out", t: "42 : usize" },
];

test("a share link round-trips inputs, journal and transcript", async () => {
  const link = await shareLink(state());
  assert.equal(link.outputs, true);
  assert.match(link.hash, /^#repl=[zj]\.[A-Za-z0-9_-]+$/);
  const back = await sessionFromHash(link.hash);
  assert.deepEqual(back, { ...state(), transcript: KEPT.map((item) => ({ ...item })) });
  assert.deepEqual(await sessionFromHash(link.hash.slice(1)), back);
});

test("a session too long for a link shares its inputs only", async () => {
  // Random bytes do not compress, so the journal alone passes the limit.
  const noise = crypto.getRandomValues(new Uint8Array(MAX_SHARE_HASH));
  const link = await shareLink(state({ journal: noise }));
  assert.equal(link.outputs, false);
  assert.equal(link.long, false);
  const back = await sessionFromHash(link.hash);
  assert.equal(back?.journal, null);
  assert.deepEqual(back?.transcript, []);
  assert.deepEqual(back?.inputs, state().inputs);
  assert.deepEqual(back?.files, state().files);
});

test("malformed links open nothing", async () => {
  for (const hash of [
    "#repl=",
    "#repl=z.",
    "#repl=z.!!!",
    "#repl=q.AAAA",
    "#repl=z.AAAA",
    "#repl=j.e30",
    "#repl=j.bm90IGpzb24",
    "#code=abc",
  ]) {
    assert.equal(await sessionFromHash(hash), undefined, hash);
  }
});
