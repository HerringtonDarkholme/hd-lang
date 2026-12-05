// Socket ownership stays off the guest thread, which may be running Wasm.
// Like http.ts/net.ts, control starts return immediately; readiness names
// one completed operation and finish acknowledges checked guest delivery.
import { workerData } from "node:worker_threads";
import type { MessagePort } from "node:worker_threads";
import { NodeWireServer } from "./server.ts";
import type {
  RequestId,
  RequestEnd,
  ServerLimits,
  ServerOptions,
  WireHead,
  WireIncoming,
  ServerResult,
} from "./server.ts";
import { notifyResult, serve } from "./worker-control.ts";
import type { Flag } from "./worker-control.ts";

interface ServerWorkerData {
  port: MessagePort;
  flag: Flag;
  reactor?: Flag;
  options?: Pick<ServerOptions, "host" | "port">;
}
export type ServerCall =
  | { method: "start"; limits: ServerLimits; address?: { host: string; port: number } }
  | { method: "accept" }
  | { method: "read"; id: RequestId; max: number }
  | { method: "respond"; id: RequestId; head: WireHead; more: boolean }
  | { method: "write"; id: RequestId; chunk: Uint8Array }
  | { method: "cancelled"; id: RequestId };
export type ServerControl =
  | { op: "wait_start"; call: ServerCall }
  | { op: "wait_poll" | "wait_finish" | "wait_abort"; operation: number }
  | { op: "finish"; id: RequestId; end: RequestEnd }
  | { op: "stop" | "close" | "state" };
interface Operation {
  call: ServerCall;
  controller: AbortController;
  result: { value: unknown } | null;
}
const data = workerData as ServerWorkerData;
// Workers don't receive POSIX signals. The guest's shared Signals source
// calls stop through this control port; close is instance disposal.
const provider = new NodeWireServer({ ...data.options, subscribeStop: () => () => {} });
const operations = new Map<number, Operation>();
let nextOperation = 0;
function invoke(call: ServerCall, signal: AbortSignal): Promise<unknown> {
  switch (call.method) {
    case "start":
      return provider.start(call.limits, call.address);
    case "accept":
      return provider.accept(signal);
    case "read":
      return provider.read(call.id, call.max, signal);
    case "respond":
      return provider.respond(call.id, call.head, call.more, signal);
    case "write":
      return provider.write(call.id, call.chunk, signal);
    case "cancelled":
      return provider.cancelled(call.id, signal);
  }
}
function begin(call: ServerCall): { ok: number } {
  const operation = ++nextOperation;
  const state = notifyResult<Operation>(
    { call, controller: new AbortController(), result: null },
    data,
    `wait:${operation}`,
  );
  operations.set(operation, state);
  const complete = (value: unknown): void => {
    if (operations.get(operation) === state) {
      state.result = { value };
    } else {
      discard(call, value);
    }
  };
  invoke(call, state.controller.signal).then(complete, (error: unknown) => {
    complete({ ok: false, error: { tag: "Other", fields: { message: String(error) } } });
  });
  return { ok: operation };
}
function discard(call: ServerCall, value: unknown): void {
  if (call.method === "start") {
    void provider.close();
  }
  if (call.method === "accept") {
    // The value comes from this engine, before it crosses any host ABI.
    const result = value as ServerResult<WireIncoming | null>;
    if (result.ok && result.value) {
      provider.discard(result.value.id);
    }
  }
}
function abort(operation: number): void {
  const state = operations.get(operation);
  if (!state) {
    return;
  }
  operations.delete(operation);
  state.controller.abort();
  if (state.result) {
    discard(state.call, state.result.value);
  } else if (state.call.method === "start") {
    void provider.close();
  }
}
async function run(request: ServerControl): Promise<unknown> {
  switch (request.op) {
    case "wait_start":
      return begin(request.call);
    case "wait_poll": {
      const state = operations.get(request.operation);
      if (!state) {
        throw new Error("unknown server operation");
      }
      if (state.result === null) {
        return { pending: true };
      }
      return state.result.value;
    }
    case "wait_finish": {
      const state = operations.get(request.operation);
      if (!state || state.result === null) {
        throw new Error("unfinished server operation");
      }
      // Native resources remain abortable until the guest's checked
      // delivery hook confirms ownership, exactly as Net.wait_finish does.
      operations.delete(request.operation);
      return { ok: null };
    }
    case "wait_abort":
      abort(request.operation);
      return null;
    case "finish":
      provider.finish(request.id, request.end);
      return null;
    case "stop":
      void provider.stop();
      return null;
    case "state":
      return {
        active: provider.active(),
        operations: operations.size,
        address: provider.address(),
      };
    case "close":
      for (const operation of operations.keys()) {
        abort(operation);
      }
      await provider.close();
      return null;
  }
}
serve(data.port, data.flag, run, (request) => request.op === "close");
data.port.on("close", () => {
  void provider.close();
});
