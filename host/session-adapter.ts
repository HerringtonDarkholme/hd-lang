// Transport for the hd REPL parity driver. No fixtures or expectations live here.
import type { Session, Sink } from "./core.ts";
import { recorded } from "./journal.ts";
import { createNodeSession } from "./node-session.ts";

type SessionApi = Pick<Session, "run" | "journal" | "hostCalls" | "close">;
interface Action {
  op: "open" | "run" | "journal" | "host_calls" | "recorded" | "close";
  session: number;
  wasm: string;
  source_count: number;
  live: number | null;
  replay: string | null;
  full: boolean;
}
export interface Request {
  sources: [number, string][];
  actions: Action[];
}

// Tags preserve 128-bit journal hashes and distinguish bytes from strings.
function wire(value: unknown): unknown {
  return JSON.parse(
    JSON.stringify(value, function (this: Record<string, unknown>, key, item: unknown) {
      const raw = this[key];
      if (typeof item === "bigint") {
        return { $bigint: item.toString() };
      }
      if (raw instanceof Uint8Array) {
        return { $bytes: Buffer.from(raw).toString("base64") };
      }
      return item;
    }),
  );
}

async function run(
  session: SessionApi,
  action: Action,
  sources: Iterable<[number, string]>,
): Promise<unknown> {
  const ran = await session.run(
    Buffer.from(action.wasm, "base64"),
    sources,
    action.live,
    action.replay === null ? null : Buffer.from(action.replay, "base64"),
  );
  return action.full ? ran : { dropped: ran.dropped, status: ran.live?.status ?? null };
}

function journal(session: SessionApi): unknown {
  const bytes = session.journal();
  return bytes === null
    ? null
    : { bytes: Buffer.from(bytes).toString("base64"), record: recorded(bytes) };
}

export async function dispatch(
  request: Request,
  create: (sink: Sink) => SessionApi = (sink) => createNodeSession(sink, {}),
): Promise<unknown[]> {
  const sessions = new Map<number, SessionApi>();
  const frames: unknown[] = [];
  let out: string[] = [];
  let err: string[] = [];
  const sink: Sink = { out: (text) => out.push(text), err: (text) => err.push(text) };
  function* sources(count: number): Generator<[number, string]> {
    for (let i = 0; i < count; i++) {
      yield request.sources[i]!;
    }
  }
  try {
    for (const action of request.actions) {
      let data: unknown = null;
      if (action.op === "open") {
        if (sessions.has(action.session)) {
          throw new Error("session already open");
        }
        sessions.set(action.session, create(sink));
      } else if (action.op === "recorded") {
        data = recorded(Buffer.from(action.wasm, "base64"));
      } else {
        const session = sessions.get(action.session);
        if (!session) {
          throw new Error("session is not open");
        }
        switch (action.op) {
          case "run": {
            data = await run(session, action, sources(action.source_count));
            break;
          }
          case "journal":
            data = journal(session);
            break;
          case "host_calls":
            data = session.hostCalls();
            break;
          case "close":
            session.close();
            sessions.delete(action.session);
            break;
        }
      }
      // Snapshot before the next operation can mutate host-owned results.
      frames.push(wire({ data, out: out.join(""), err: err.join("") }));
      out = [];
      err = [];
    }
    return frames;
  } finally {
    for (const session of sessions.values()) {
      session.close();
    }
  }
}

if (import.meta.main) {
  let text = "";
  for await (const chunk of process.stdin) {
    text += chunk;
  }
  process.stdout.write(JSON.stringify(await dispatch(JSON.parse(text) as Request)) + "\n");
}
