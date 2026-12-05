// The normal host-trait binding of the socket worker. Std owns each
// request lease; native operations remain abortable until checked delivery.
import { HostContract, OwnedReply, pendingOperation } from "./core.ts";
import type { Grant } from "./core.ts";
import { METHODS } from "./gen/abi.ts";
import { signalSource } from "./signals.ts";
import type { ServerCall, ServerControl } from "./server-worker.ts";
import type { RequestId, ServerLimits, WireHead, RequestEnd } from "./server.ts";

type Dynamic = ReturnType<typeof JSON.parse>;
type Provider = Record<string, (...args: Dynamic[]) => Dynamic>;
interface Client {
  call(request: ServerControl): Dynamic;
  cancel(request: ServerControl): Dynamic;
  subscribe(operation: number, ready: () => void): () => void;
}
export function serverProvider({
  client,
  grant,
  http,
  clock,
  console: output,
}: {
  client: Client;
  grant: Pick<Grant, "allows" | "listenAddress">;
  http: Provider;
  clock: Provider;
  console: Provider;
}): { provider: Provider; close(): void } {
  let releaseStop: (() => void) | null = null;
  const close = (): void => {
    releaseStop?.();
    releaseStop = null;
  };
  const invoke = (call: ServerCall): Dynamic => {
    if (!grant.allows("HttpServer")) {
      throw new HostContract("capability not granted: HttpServer");
    }
    if (call.method === "start" && releaseStop === null) {
      releaseStop = signalSource()?.wait("Terminate", () => client.cancel({ op: "stop" })) ?? null;
    }
    const { ok: operation } = client.call({ op: "wait_start", call });
    let value: Dynamic;
    const poll = (): boolean => {
      const reply = client.call({ op: "wait_poll", operation });
      if (reply.pending) {
        return false;
      }
      value = reply;
      return true;
    };
    const done = (): Dynamic => {
      if (call.method === "cancelled") {
        return { tag: value };
      }
      if (!value.ok) {
        if (call.method === "start") {
          close();
        }
        return { ok: false, error: { tag: value.error.tag, ...value.error.fields } };
      }
      if (call.method === "accept" && value.value !== null) {
        const incoming = value.value;
        const method = incoming.request.method;
        const result = {
          ok: true,
          value: {
            ...incoming,
            request: { ...incoming.request, method: { tag: method.tag, ...method.fields } },
          },
        };
        return new OwnedReply(result, () =>
          client.cancel({ op: "finish", id: incoming.id, end: "Abandoned" }),
        );
      }
      return value;
    };
    const finish = (): void => {
      client.cancel({ op: "wait_finish", operation });
    };
    const abort = (): void => {
      client.cancel({ op: "wait_abort", operation });
      if (call.method === "start") {
        close();
      }
    };
    if (poll()) {
      const result = done();
      finish();
      return result;
    }
    return pendingOperation(poll, done, abort, finish, (ready) =>
      client.subscribe(operation, ready),
    );
  };
  const provider: Provider = {
    start: (limits: ServerLimits) => {
      if (!grant.allows("HttpServer")) {
        throw new HostContract("capability not granted: HttpServer");
      }
      // cli.cap.scope.server.*: the grant and HD_SERVER_PORT pick the address.
      const address = grant.listenAddress(process.env.HD_SERVER_PORT);
      if (!address.ok) {
        return { ok: false, error: address.error };
      }
      return invoke({
        method: "start",
        limits,
        address: { host: address.host, port: address.port },
      });
    },
    accept: () => invoke({ method: "accept" }),
    read: (id: RequestId, max: number) => invoke({ method: "read", id, max: max >>> 0 }),
    respond: (id: RequestId, head: WireHead, more: boolean) =>
      invoke({ method: "respond", id, head, more }),
    write: (id: RequestId, chunk: Uint8Array) => invoke({ method: "write", id, chunk }),
    cancelled: (id: RequestId) => invoke({ method: "cancelled", id }),
    finish: (id: RequestId, end: { tag: RequestEnd }) => {
      client.cancel({ op: "finish", id, end: end.tag });
    },
    // Node is unscoped. These stable default handles allocate no request
    // resources and share the ordinary providers' grants and behavior.
    client: () => 1,
    clock: () => 1,
    console: () => 1,
  };
  for (const [name, defaults] of [
    ["Http", http],
    ["Clock", clock],
    ["Console", output],
  ] as const) {
    for (const entry of Object.keys(METHODS["hd:HttpServer"])) {
      if (!entry.startsWith(name + ".")) {
        continue;
      }
      const implementation = defaults[entry.slice(name.length + 1)];
      if (typeof implementation !== "function") {
        throw new HostContract("missing default provider method: " + entry);
      }
      provider[entry] = (handle: number, ...args: Dynamic[]) => {
        if (handle !== 1) {
          throw new HostContract("invalid default " + name + " handle");
        }
        return implementation(...args);
      };
    }
  }
  return { provider, close };
}
