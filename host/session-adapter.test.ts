import assert from "node:assert/strict";
import { test } from "node:test";
import type { Ran, Sink } from "./core.ts";
import { dispatch, type Request } from "./session-adapter.ts";

const action = (op: Request["actions"][number]["op"], extra = {}): Request["actions"][number] => ({
  op,
  session: 0,
  wasm: "AA==",
  source_count: 0,
  live: null,
  replay: null,
  full: false,
  ...extra,
});

test("adapter forwards source prefixes and snapshots raw results and output", async () => {
  const kept = [1];
  const ran: Ran = { kept, skipped: [], dropped: [], reason: null, live: null };
  const seen: unknown[] = [];
  let closes = 0;
  const frames = await dispatch(
    {
      sources: [
        [1, "first"],
        [2, "second"],
      ],
      actions: [
        action("open"),
        action("run", { source_count: 1, live: 1, replay: "AQ==", full: true }),
        action("run", { source_count: 2 }),
        action("host_calls"),
        action("close"),
      ],
    },
    (sink: Sink) => ({
      async run(wasm, sources, live, journal) {
        seen.push([
          Array.from(wasm),
          [...sources],
          live,
          journal === null ? null : Array.from(journal!),
        ]);
        sink.out("out");
        sink.err("err");
        if (seen.length === 2) {
          kept.push(2);
        }
        return ran;
      },
      journal: () => null,
      hostCalls: () => 7,
      close: () => {
        closes++;
      },
    }),
  );
  assert.deepEqual(seen, [
    [[0], [[1, "first"]], 1, [1]],
    [
      [0],
      [
        [1, "first"],
        [2, "second"],
      ],
      null,
      null,
    ],
  ]);
  assert.deepEqual(frames, [
    { data: null, out: "", err: "" },
    {
      data: { kept: [1], skipped: [], dropped: [], reason: null, live: null },
      out: "out",
      err: "err",
    },
    { data: { dropped: [], status: null }, out: "out", err: "err" },
    { data: 7, out: "", err: "" },
    { data: null, out: "", err: "" },
  ]);
  assert.equal(closes, 1);
});

test("adapter closes sessions when the API throws", async () => {
  let closes = 0;
  await assert.rejects(
    dispatch({ sources: [], actions: [action("open"), action("run")] }, () => ({
      run: async () => {
        throw new Error("host failure");
      },
      journal: () => null,
      hostCalls: () => 0,
      close: () => {
        closes++;
      },
    })),
    /host failure/,
  );
  assert.equal(closes, 1);
});

test("journal transport preserves bigint and byte identity for Buffer and Uint8Array", async () => {
  const { Recorder, recorded } = await import("./journal.ts");
  const recorder = new Recorder(10000, new Uint8Array(16));
  recorder.input(1, "source", new Uint8Array([0]));
  recorder.call({
    module: "host",
    name: "read",
    request: new Uint8Array([1, 2]),
    value: { tag: 1, v: 9223372036854775807n },
    result: new Uint8Array([3]),
  });
  recorder.end({ kind: "exit", status: 0 });
  const bytes = recorder.journal()!;
  const expected = recorded(bytes);
  const frames = (await dispatch(
    {
      sources: [],
      actions: [
        action("open"),
        action("journal"),
        action("recorded", { wasm: Buffer.from(bytes).toString("base64") }),
        action("close"),
      ],
    },
    () => ({
      run: async () => {
        throw new Error("unused");
      },
      journal: () => bytes,
      hostCalls: () => 0,
      close: () => {},
    }),
  )) as { data: unknown }[];
  const decoded = (frames[1]!.data as { record: unknown }).record;
  assert.deepEqual(decoded, frames[2]!.data);
  const record = decoded as { inputs: { source: unknown; events: unknown[] }[] };
  assert.deepEqual(record.inputs[0]!.source, { $bigint: expected.inputs[0]!.source.toString() });
  assert.deepEqual(record.inputs[0]!.events[0], {
    kind: "call",
    module: "host",
    name: "read",
    request: { args: { $bytes: "AQI=" } },
    value: { tag: 1, v: { $bigint: "9223372036854775807" } },
    result: { $bytes: "Aw==" },
  });
});
