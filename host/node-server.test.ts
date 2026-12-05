import assert from "node:assert/strict";
import { test } from "node:test";
import { serverProvider } from "./node-server.ts";
import { clockProvider, consoleProvider, httpProvider, OwnedReply, HostContract } from "./core.ts";
import { METHODS, ServerError, WireIncoming } from "./gen/abi.ts";
import { Enc } from "./wire.ts";

function defaults() {
  return {
    clock: clockProvider(),
    console: consoleProvider({
      st: { out: [] },
      sink: { out: () => {}, err: () => {} },
      flush: () => {},
      grant: { allows: () => true },
    }),
    http: httpProvider(() => ({ ok: true, value: null })),
  };
}

test("server binding exposes exactly the registered ABI and ordinary default handles", () => {
  const clock = clockProvider();
  const grant = { allows: () => true };
  const output = consoleProvider({
    st: { out: [] },
    sink: { out: () => {}, err: () => {} },
    flush: () => {},
    grant,
  });
  const binding = serverProvider({
    client: {
      call: () => {
        throw new Error("no native I/O expected");
      },
      cancel: () => {},
      subscribe: () => () => {},
    },
    grant,
    clock,
    console: output,
    http: httpProvider(() => ({ ok: true, value: null })),
  });
  assert.deepEqual(
    Object.keys(binding.provider).sort(),
    Object.keys(METHODS["hd:HttpServer"]).sort(),
  );
  assert.equal(binding.provider.clock(), 1);
  assert.equal(typeof binding.provider["Clock.now"](1), "bigint");
  assert.equal(typeof binding.provider["Clock.monotonic"](1), "bigint");
  assert.equal(binding.provider.client(), 1);
  assert.equal(binding.provider.console(), 1);
  assert.equal(binding.provider["Console.stdout"](1), 1);
  assert.equal(binding.provider["Console.stderr"](1), 2);
  assert.throws(() => binding.provider["Clock.now"](2), HostContract);
  binding.close();
});

test("server binding refuses native I/O without its grant", () => {
  const binding = serverProvider({
    client: {
      call: () => {
        throw new Error("native worker was started");
      },
      cancel: () => {},
      subscribe: () => () => {},
    },
    grant: { allows: () => false },
    ...defaults(),
  });
  assert.throws(() => binding.provider.accept(), HostContract);
});

test("server binding encodes Expired and preserves checked-delivery ownership", () => {
  const controls: string[] = [];
  let result: unknown = { ok: false, error: { tag: "Expired", fields: {} } };
  const binding = serverProvider({
    client: {
      call: (request) => {
        controls.push(request.op);
        return request.op === "wait_start" ? { ok: 1 } : result;
      },
      cancel: (request) => {
        controls.push(request.op);
      },
      subscribe: () => () => {},
    },
    grant: { allows: () => true },
    ...defaults(),
  });
  const reply = binding.provider.read({ generation: 1n, sequence: 1n }, 10);
  assert.deepEqual(reply, { ok: false, error: { tag: "Expired" } });
  ServerError.enc(new Enc(), reply.error);
  const id = { generation: 1n, sequence: 1n };
  result = {
    ok: true,
    value: {
      id,
      request: {
        method: { tag: "Other", fields: { name: "CUSTOM" } },
        url: "http://localhost/",
        headers: [],
        body: new Uint8Array(),
        redirects: 0,
        dns_servers: null,
        tls_roots: [],
        tls_identity: null,
        connect_timeout: null,
        tls_handshake_timeout: null,
        response_header_timeout: null,
        body_read_timeout: null,
      },
      more: false,
      client_address: "127.0.0.1",
      budget: { millis: 20n },
      scoped: false,
    },
  };
  const incoming = binding.provider.accept();
  assert(incoming instanceof OwnedReply);
  assert.deepEqual(incoming.value.value.request.method, { tag: "Other", name: "CUSTOM" });
  WireIncoming.enc(new Enc(), incoming.value.value);
  incoming.abort();
  assert.equal(controls.at(-1), "finish");
});
