import assert from "node:assert/strict";
import { test } from "node:test";
import { serverProvider } from "./node-server.ts";
import {
  clockProvider,
  consoleProvider,
  createGrant,
  httpProvider,
  OwnedReply,
  HostContract,
} from "./core.ts";
import { METHODS, ServerError, WireIncoming } from "./gen/abi.ts";
import { Enc } from "./wire.ts";

const LIMITS = {
  concurrency: 1,
  deadline: { nanos: 1000000000n },
  cleanup: { nanos: 100000000n },
  after: { nanos: 1000000000n },
  drain: { nanos: 1000000000n },
  body: 1024,
  headers: 1024,
};

function defaults() {
  return {
    clock: clockProvider(),
    console: consoleProvider({
      st: { out: [] },
      sink: { out: () => {}, err: () => {} },
      flush: () => {},
      grant: createGrant(),
    }),
    http: httpProvider(() => ({ ok: true, value: null })),
  };
}

test("server binding exposes exactly the registered ABI and ordinary default handles", () => {
  const clock = clockProvider();
  const grant = createGrant();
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
  assert.equal(typeof binding.provider["Clock.now"](1), "object");
  assert.equal(typeof binding.provider["Clock.monotonic"](1), "object");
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
    grant: createGrant({ HttpServer: false }),
    ...defaults(),
  });
  assert.throws(() => binding.provider.accept(), HostContract);
  assert.throws(() => binding.provider.start(LIMITS), HostContract);
});

// cli.cap.scope.server.*: the grant picks the address the worker listens
// on, and an address outside it is refused before any native I/O.
test("server binding listens where the HttpServer grant says and refuses the rest", () => {
  const saved = process.env.HD_SERVER_PORT;
  const starts: unknown[] = [];
  const bind = (scope: boolean | string[]) =>
    serverProvider({
      client: {
        call: (request) => {
          if (request.op === "wait_start" && request.call.method === "start") {
            starts.push(request.call.address);
            return { ok: 1 };
          }
          return { ok: true, value: LIMITS };
        },
        cancel: () => {},
        subscribe: () => () => {},
      },
      grant: createGrant({ HttpServer: scope }),
      ...defaults(),
    }).provider;
  try {
    delete process.env.HD_SERVER_PORT;
    assert.equal(bind(true).start(LIMITS).ok, true);
    assert.equal(bind(["0.0.0.0:9000"]).start(LIMITS).ok, true);
    assert.deepEqual(starts, [
      { host: "127.0.0.1", port: 8080 },
      { host: "0.0.0.0", port: 9000 },
    ]);
    process.env.HD_SERVER_PORT = "9001";
    const refused = bind(["0.0.0.0:9000"]).start(LIMITS);
    assert.deepEqual(refused, { ok: false, error: { tag: "NotGranted", address: "0.0.0.0:9001" } });
    ServerError.enc(new Enc(), refused.error);
    const named = bind(["localhost"]).start(LIMITS);
    assert.equal(named.error.tag, "Listen");
    ServerError.enc(new Enc(), named.error);
    assert.equal(starts.length, 2, "a refused start reaches no worker");
  } finally {
    if (saved === undefined) {
      delete process.env.HD_SERVER_PORT;
    } else {
      process.env.HD_SERVER_PORT = saved;
    }
  }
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
    grant: createGrant(),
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
      budget: { nanos: 20000000n },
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
