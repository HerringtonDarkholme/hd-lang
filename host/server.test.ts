import assert from "node:assert/strict";
import http from "node:http";
import net from "node:net";
import { once } from "node:events";
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { MessageChannel, Worker, receiveMessageOnPort } from "node:worker_threads";
import { receiveReply } from "./worker-control.ts";
import type { ServerCall, ServerControl } from "./server-worker.ts";
import { test } from "node:test";
import type { TestContext } from "node:test";
import { NodeWireServer } from "./server.ts";
import type { ServerLimits, ServerResult, WireIncoming, WireHead } from "./server.ts";

const limits: ServerLimits = {
  concurrency: 2,
  deadline: { nanos: 20000000000n },
  cleanup: { nanos: 100000000n },
  after: { nanos: 30000000000n },
  drain: { nanos: 10000000000n },
  body: 1024,
  headers: 65536,
};
const head = (body = "hello", status = 200): WireHead => ({
  status,
  headers: [],
  body: Buffer.from(body),
  url: "",
});
function value<Value>(result: ServerResult<Value>): Value {
  assert.equal(
    result.ok,
    true,
    JSON.stringify(result, (_, item) => (typeof item === "bigint" ? String(item) : item)),
  );
  if (!result.ok) {
    throw new Error("provider failed");
  }
  return result.value;
}
async function server(
  text: TestContext,
  changes: Partial<ServerLimits> = {},
): Promise<NodeWireServer> {
  const provider = new NodeWireServer({ port: 0 });
  text.after(() => provider.close());
  value(await provider.start({ ...limits, ...changes }));
  return provider;
}
interface Reply {
  status: number;
  headers: http.IncomingHttpHeaders;
  body: string;
}
function request(
  provider: { address: () => { port: number } | null },
  options: http.RequestOptions = {},
): {
  request: http.ClientRequest;
  reply: Promise<Reply>;
} {
  const deferred = Promise.withResolvers<Reply>();
  const call = http.request(
    { host: "127.0.0.1", port: provider.address()!.port, agent: false, ...options },
    (response) => {
      const chunks: Buffer[] = [];
      response.on("data", (chunk: Buffer) => chunks.push(chunk));
      response.on("error", deferred.reject);
      response.on("end", () =>
        deferred.resolve({
          status: response.statusCode!,
          headers: response.headers,
          body: Buffer.concat(chunks).toString(),
        }),
      );
    },
  );
  call.on("error", deferred.reject);
  return { request: call, reply: deferred.promise };
}
async function incoming(
  provider: NodeWireServer,
  call: ReturnType<typeof request>,
): Promise<WireIncoming> {
  const accepted = provider.accept();
  call.request.end();
  const result = value(await accepted);
  assert.ok(result);
  return result;
}
function clock(text: TestContext): (millis: number) => void {
  let now = performance.now();
  text.mock.method(performance, "now", () => now);
  text.mock.timers.enable({ apis: ["setTimeout"] });
  return (millis) => {
    now += millis;
    text.mock.timers.tick(millis);
  };
}

test(
  "Node wire hello, repeated headers, framing and generation-safe finish",
  { timeout: 5000 },
  async (text) => {
    const provider = await server(text);
    const call = request(provider, {
      path: "/hello?q=1",
      headers: [
        "Host",
        `127.0.0.1:${provider.address()!.port}`,
        "x-repeat",
        "one",
        "x-repeat",
        "two",
      ],
    });
    const job = await incoming(provider, call);
    assert.equal(job.request.url, `http://127.0.0.1:${provider.address()!.port}/hello?q=1`);
    assert.deepEqual(
      job.request.headers.filter(([name]) => name === "x-repeat"),
      [
        ["x-repeat", "one"],
        ["x-repeat", "two"],
      ],
    );
    assert.equal(job.request.method.tag, "Get");
    assert.equal(job.client_address, "127.0.0.1");
    assert.equal(job.scoped, false);
    const response = head();
    response.headers = [
      ["Set-Cookie", "a=1"],
      ["Set-Cookie", "b=2"],
      ["Content-Length", "999"],
      ["Transfer-Encoding", "garbage"],
      ["Date", "fake"],
      ["Connection", "X-Private"],
      ["X-Private", "hidden"],
    ];
    value(await provider.respond(job.id, response, false));
    const reply = await call.reply;
    assert.equal(reply.status, 200);
    assert.equal(reply.body, "hello");
    assert.deepEqual(reply.headers["set-cookie"], ["a=1", "b=2"]);
    assert.notEqual(reply.headers.date, "fake");
    assert.equal(reply.headers["x-private"], undefined);
    assert.equal(reply.headers["content-length"], "5");
    assert.equal(reply.headers["transfer-encoding"], undefined);
    assert.equal((await provider.respond(job.id, response, false)).ok, false);
    provider.finish({ ...job.id, generation: job.id.generation + 1n }, "Abandoned");
    assert.equal(provider.active(), 1);
    provider.finish(job.id, "Completed");
    provider.finish(job.id, "Completed");
    assert.equal(provider.active(), 0);
    assert.equal((await provider.read(job.id, 1)).ok, false);
  },
);

// std-http.wire-server.whole-length
test(
  "a whole body keeps an HTTP/1.0 keep-alive connection open",
  { timeout: 5000 },
  async (text) => {
    const provider = await server(text);
    const socket = net.connect({ host: "127.0.0.1", port: provider.address()!.port });
    text.after(() => socket.destroy());
    let received = "";
    socket.on("data", (chunk: Buffer) => {
      received += chunk.toString();
    });
    for (const round of [1, 2]) {
      const accepted = provider.accept();
      socket.write("GET / HTTP/1.0\r\nHost: localhost\r\nConnection: keep-alive\r\n\r\n");
      const job = value(await accepted);
      assert.ok(job);
      value(await provider.respond(job.id, head(), false));
      provider.finish(job.id, "Completed");
      while (!received.endsWith("\r\n\r\nhello")) {
        await new Promise((resolve) => socket.once("data", resolve));
      }
      assert.match(received, /content-length: 5\r\n/i, `round ${round}`);
      assert.match(received, /connection: keep-alive\r\n/i, `round ${round}`);
      received = "";
    }
  },
);

async function admittedCount(provider: NodeWireServer, count: number): Promise<void> {
  while (provider.active() < count) {
    await new Promise((resolve) => setTimeout(resolve, 5));
  }
}

// std-http.limits.admission: a free slot admits a request that arrives before
// any accept, and the next accepts take parked requests oldest first.
test(
  "a free slot admits before any accept and parks requests in order",
  { timeout: 5000 },
  async (text) => {
    const provider = await server(text);
    const first = request(provider, { path: "/first" });
    first.request.end();
    await admittedCount(provider, 1);
    const second = request(provider, { path: "/second" });
    second.request.end();
    await admittedCount(provider, 2);
    const extra = request(provider);
    extra.request.end();
    assert.equal((await extra.reply).status, 503);
    for (const [path, call] of [
      ["/first", first],
      ["/second", second],
    ] as const) {
      const job = value(await provider.accept());
      assert.ok(job);
      assert.ok(job.request.url.endsWith(path), job.request.url);
      value(await provider.respond(job.id, head(path), false));
      provider.finish(job.id, "Completed");
      assert.equal((await call.reply).body, path);
    }
    assert.equal(provider.active(), 0);
  },
);

// std-http.limits.stopping-answer: a parked request no handler took gets 503
// on stop, and its slot is released.
test("stop answers parked requests with 503", { timeout: 5000 }, async (text) => {
  const provider = await server(text);
  const parked = request(provider);
  parked.request.end();
  await admittedCount(provider, 1);
  const stopped = provider.stop();
  assert.equal((await parked.reply).status, 503);
  await stopped;
  assert.equal(provider.active(), 0);
  assert.equal(value(await provider.accept()), null);
});

test(
  "admission keeps slots until finish and rejects overflow with Retry-After",
  { timeout: 5000 },
  async (text) => {
    const provider = await server(text, { concurrency: 1 });
    const first = request(provider);
    const job = await incoming(provider, first);
    value(await provider.respond(job.id, head(), false));
    await first.reply;
    const extra = request(provider);
    extra.request.end();
    assert.equal((await extra.reply).status, 503);
    const pending = provider.accept();
    const overloaded = request(provider);
    overloaded.request.end();
    const rejected = await overloaded.reply;
    assert.equal(rejected.status, 503);
    assert.equal(rejected.headers["retry-after"], "1");
    provider.finish(job.id, "Completed");
    const next = request(provider);
    next.request.end();
    const second = value(await pending);
    assert.ok(second);
    assert.notDeepEqual(second.id, job.id);
    value(await provider.respond(second.id, head("next"), false));
    provider.finish(second.id, "Completed");
    assert.equal((await next.reply).body, "next");
  },
);

test(
  "bounded initial body and pull reads preserve a larger streaming upload",
  { timeout: 5000 },
  async (text) => {
    const provider = await server(text, { body: 3 });
    const accepted = provider.accept();
    const call = request(provider, { method: "POST" });
    call.request.write("abcdef");
    const job = value(await accepted);
    assert.ok(job);
    assert.equal(Buffer.from(job.request.body).toString(), "abc");
    assert.equal(job.more, true);
    assert.equal(Buffer.from(value(await provider.read(job.id, 2))).toString(), "de");
    assert.equal(Buffer.from(value(await provider.read(job.id, 2))).toString(), "f");
    const pending = provider.read(job.id, 10);
    assert.equal((await provider.read(job.id, 10)).ok, false);
    call.request.end("ghi");
    assert.equal(Buffer.from(value(await pending)).toString(), "ghi");
    assert.equal(value(await provider.read(job.id, 10)).length, 0);
    value(await provider.respond(job.id, head(), false));
    provider.finish(job.id, "Completed");
    assert.equal((await call.reply).status, 200);
  },
);

test(
  "streamed responses flush their head and preserve ordered chunks",
  { timeout: 5000 },
  async (text) => {
    const provider = await server(text);
    const call = request(provider);
    const job = await incoming(provider, call);
    value(await provider.respond(job.id, head("first"), true));
    value(await provider.write(job.id, Buffer.from("second")));
    value(await provider.write(job.id, Buffer.from("third")));
    provider.finish(job.id, "Completed");
    assert.equal((await call.reply).body, "firstsecondthird");
  },
);

test(
  "HEAD and bodyless statuses suppress whole and streamed bytes",
  { timeout: 5000 },
  async (text) => {
    const provider = await server(text);
    for (const [method, status] of [
      ["HEAD", 200],
      ["GET", 204],
      ["GET", 205],
      ["GET", 304],
    ] as const) {
      const call = request(provider, { method });
      const job = await incoming(provider, call);
      value(await provider.respond(job.id, head("hidden", status), true));
      value(await provider.write(job.id, Buffer.from("also hidden")));
      provider.finish(job.id, "Completed");
      assert.equal((await call.reply).body, "");
    }
  },
);

test(
  "disconnect reports cancellation, releases the lease and keeps serving",
  { timeout: 5000 },
  async (text) => {
    const provider = await server(text);
    const call = request(provider);
    // Observe rejection before causing the disconnect.
    const rejected = assert.rejects(call.reply);
    const job = await incoming(provider, call);
    const cancelled = provider.cancelled(job.id);
    call.request.destroy(new Error("client left"));
    await rejected;
    assert.equal(await cancelled, "Disconnected");
    provider.finish(job.id, "Completed");
    assert.equal(provider.active(), 0);
    const after = request(provider);
    const next = await incoming(provider, after);
    value(await provider.respond(next.id, head("after"), false));
    provider.finish(next.id, "Completed");
    assert.equal((await after.reply).body, "after");
  },
);

test(
  "deadline sends 504 and cleanup backstop abandons only its own generation",
  { timeout: 5000 },
  async (text) => {
    const provider = await server(text, {
      deadline: { nanos: 50000000n },
      cleanup: { nanos: 5000000n },
    });
    const tick = clock(text);
    const call = request(provider);
    const job = await incoming(provider, call);
    const cancelled = provider.cancelled(job.id);
    tick(50);
    assert.equal(await cancelled, "Deadline");
    const reply = await call.reply;
    assert.equal(reply.status, 504);
    assert.equal(reply.body, "request timed out");
    assert.equal(reply.headers["content-type"], "text/plain; charset=utf-8");
    assert.equal((await provider.respond(job.id, head(), false)).ok, false);
    assert.equal(provider.active(), 1);
    tick(5);
    assert.equal(provider.active(), 0);
  },
);

test(
  "graceful stop ends accept, drains a response then closes",
  { timeout: 5000 },
  async (text) => {
    const provider = await server(text);
    const call = request(provider);
    const job = await incoming(provider, call);
    const pending = provider.accept();
    const stopped = provider.stop();
    assert.equal(value(await pending), null);
    value(await provider.respond(job.id, head("drained"), false));
    provider.finish(job.id, "Completed");
    assert.equal((await call.reply).body, "drained");
    await stopped;
    assert.equal(value(await provider.accept()), null);
    assert.equal(provider.active(), 0);
  },
);

test(
  "drain timeout cancels admitted handlers and permits bounded cleanup",
  { timeout: 5000 },
  async (text) => {
    const provider = await server(text, { drain: { nanos: 20000000n } });
    const tick = clock(text);
    const call = request(provider);
    const job = await incoming(provider, call);
    const cancelled = provider.cancelled(job.id);
    const stopped = provider.stop();
    tick(20);
    assert.equal(await cancelled, "Stopping");
    assert.equal((await call.reply).status, 503);
    provider.finish(job.id, "Abandoned");
    await stopped;
    assert.equal(provider.active(), 0);
  },
);

test(
  "cancelling accept removes its waiter without losing the next arrival",
  { timeout: 5000 },
  async (text) => {
    const provider = await server(text);
    const controller = new AbortController();
    const cancelled = provider.accept(controller.signal);
    controller.abort();
    assert.equal(value(await cancelled), null);
    const call = request(provider);
    const job = await incoming(provider, call);
    value(await provider.respond(job.id, head(), false));
    provider.finish(job.id, "Completed");
    await call.reply;
  },
);

test("oversized headers get 431 before admission", { timeout: 5000 }, async (text) => {
  const provider = await server(text, { headers: 128 });
  const socket = net.connect(provider.address()!.port, "127.0.0.1");
  text.after(() => socket.destroy());
  await once(socket, "connect");
  const chunks: Buffer[] = [];
  socket.on("data", (chunk: Buffer) => chunks.push(chunk));
  const ended = once(socket, "end");
  socket.end(`GET / HTTP/1.1\r\nHost: localhost\r\nX-Large: ${"a".repeat(200)}\r\n\r\n`);
  await ended;
  assert.match(Buffer.concat(chunks).toString(), /^HTTP\/1.1 431 /);
  assert.equal(provider.active(), 0);
});

test("listen errors are ServerError.Listen values", { timeout: 5000 }, async (text) => {
  const first = await server(text);
  const second = new NodeWireServer({ port: first.address()!.port });
  text.after(() => second.close());
  const result = await second.start(limits);
  assert.equal(result.ok, false);
  if (!result.ok) {
    assert.equal(result.error.tag, "Listen");
  }
});

test(
  "stop retains finished responses until their Lease cleanup acknowledges finish",
  { timeout: 5000 },
  async (text) => {
    const provider = await server(text);
    const call = request(provider);
    const job = await incoming(provider, call);
    value(await provider.respond(job.id, head(), false));
    await call.reply;
    let ended = false;
    const stopped = provider.stop().then(() => {
      ended = true;
    });
    await new Promise<void>((resolve) => setImmediate(resolve));
    assert.equal(ended, false);
    assert.equal(provider.active(), 1);
    provider.finish(job.id, "Completed");
    await stopped;
    assert.equal(ended, true);
  },
);

test(
  "a cancelled pending read takes no bytes from the following read",
  { timeout: 5000 },
  async (text) => {
    const provider = await server(text, { body: 0 });
    const accepted = provider.accept();
    const call = request(provider, { method: "POST" });
    call.request.flushHeaders();
    const job = value(await accepted);
    assert.ok(job);
    const controller = new AbortController();
    const pending = provider.read(job.id, 10, controller.signal);
    controller.abort();
    assert.equal((await pending).ok, false);
    call.request.end("kept");
    assert.equal(Buffer.from(value(await provider.read(job.id, 10))).toString(), "kept");
    value(await provider.respond(job.id, head(), false));
    provider.finish(job.id, "Completed");
    await call.reply;
  },
);

test(
  "Failed cuts a streaming HTTP response short instead of claiming EOF",
  { timeout: 5000 },
  async (text) => {
    const provider = await server(text);
    const call = request(provider);
    const failed = assert.rejects(call.reply);
    const job = await incoming(provider, call);
    value(await provider.respond(job.id, head("partial"), true));
    provider.finish(job.id, "Failed");
    await failed;
    assert.equal(provider.active(), 0);
  },
);

test(
  "stream write cancellation settles once and prevents late output",
  { timeout: 5000 },
  async (text) => {
    const provider = await server(text);
    const call = request(provider);
    const failed = assert.rejects(call.reply);
    const job = await incoming(provider, call);
    value(await provider.respond(job.id, head(""), true));
    const write = provider.write(job.id, Buffer.alloc(16 * 1024 * 1024, 97));
    assert.equal((await provider.write(job.id, Buffer.from("overlap"))).ok, false);
    provider.finish(job.id, "Abandoned");
    assert.equal((await write).ok, false);
    assert.equal((await provider.write(job.id, Buffer.from("late"))).ok, false);
    await failed;
    assert.equal(provider.active(), 0);
  },
);

test(
  "after-response budget cancels remaining work while keeping the sent response",
  { timeout: 5000 },
  async (text) => {
    const provider = await server(text, { after: { nanos: 25000000n } });
    const tick = clock(text);
    const call = request(provider);
    const job = await incoming(provider, call);
    const cancelled = provider.cancelled(job.id);
    value(await provider.respond(job.id, head("answered"), false));
    assert.equal((await call.reply).body, "answered");
    tick(25);
    assert.equal(await cancelled, "Stopping");
    provider.finish(job.id, "Abandoned");
    assert.equal(provider.active(), 0);
  },
);

test(
  "bad response headers fail before emitting a partial head and permit a valid answer",
  { timeout: 5000 },
  async (text) => {
    const provider = await server(text);
    const call = request(provider);
    const job = await incoming(provider, call);
    const bad = head();
    bad.headers = [
      ["Valid", "one"],
      ["Invalid", "line\r\nbreak"],
    ];
    assert.equal((await provider.respond(job.id, bad, false)).ok, false);
    value(await provider.respond(job.id, head("valid"), false));
    provider.finish(job.id, "Completed");
    const reply = await call.reply;
    assert.equal(reply.body, "valid");
    assert.equal(reply.headers.valid, undefined);
  },
);

// This deliberately blocks the test's JS thread, like the Wasm reactor.
// The server worker must complete I/O and publish readiness independently.
function workerServer(text: TestContext): {
  control: (request: ServerControl) => unknown;
  take: <Value>(call: ServerCall) => Value;
  wait: (operation: number) => void;
} {
  const { port1, port2 } = new MessageChannel();
  const flag = new Int32Array(new SharedArrayBuffer(4));
  const worker = new Worker(new URL("./server-worker.ts", import.meta.url), {
    workerData: { port: port2, flag, options: { port: 0 } },
    transferList: [port2],
  });
  let serial = 0;
  const ready = new Set<string>();
  const control = (request: ServerControl): unknown => {
    const id = ++serial;
    port1.postMessage({ id, request });
    const due = performance.now() + 5000;
    const reply = receiveReply(port1, flag, id, {
      left: () => due - performance.now(),
      ready: (key) => {
        ready.add(key);
      },
    });
    assert.ok(reply, "server control must acknowledge without awaiting I/O");
    assert.equal(reply.fault, undefined);
    return reply.result;
  };
  const wait = (operation: number): void => {
    const key = "wait:" + operation;
    const due = performance.now() + 5000;
    while (!ready.has(key)) {
      const message = receiveMessageOnPort(port1);
      if (message) {
        ready.add(message.message.ready);
      } else {
        const left = due - performance.now();
        assert.ok(left > 0, "worker operation completion bound");
        Atomics.wait(flag, 0, Atomics.load(flag, 0), Math.min(left, 1));
      }
    }
    ready.delete(key);
  };
  const take = <Value>(call: ServerCall): Value => {
    const started = control({ op: "wait_start", call }) as { ok: number };
    wait(started.ok);
    const result = control({ op: "wait_poll", operation: started.ok }) as Value;
    control({ op: "wait_finish", operation: started.ok });
    return result;
  };
  text.after(async () => {
    try {
      control({ op: "close" });
    } finally {
      port1.close();
      await worker.terminate();
    }
  });
  return { control, take, wait };
}

test(
  "server worker serves sockets and publishes readiness while guest JS is blocked",
  { timeout: 10000 },
  async (text) => {
    const worker = workerServer(text);
    value(worker.take<ServerResult<ServerLimits>>({ method: "start", limits }));
    const state = worker.control({ op: "state" }) as { address: { port: number } };
    const accepted = worker.control({ op: "wait_start", call: { method: "accept" } }) as {
      ok: number;
    };
    const response = Promise.withResolvers<string>();
    const call = http.request(
      { host: "127.0.0.1", port: state.address.port, agent: false },
      (reply) => {
        const chunks: Buffer[] = [];
        reply.on("data", (chunk: Buffer) => chunks.push(chunk));
        reply.on("end", () => response.resolve(Buffer.concat(chunks).toString()));
        reply.on("error", response.reject);
      },
    );
    call.on("error", response.reject);
    const sent = once(call, "finish");
    call.end();
    await sent;
    worker.wait(accepted.ok);
    const incoming = value(
      worker.control({
        op: "wait_poll",
        operation: accepted.ok,
      }) as ServerResult<WireIncoming | null>,
    );
    assert.ok(incoming);
    worker.control({ op: "wait_finish", operation: accepted.ok });
    value(
      worker.take<ServerResult<void>>({
        method: "respond",
        id: incoming.id,
        head: head("worker"),
        more: false,
      }),
    );
    worker.control({ op: "finish", id: incoming.id, end: "Completed" });
    assert.equal(await response.promise, "worker");
    assert.deepEqual(worker.control({ op: "state" }), {
      active: 0,
      operations: 0,
      address: {
        address: "127.0.0.1",
        family: "IPv4",
        port: state.address.port,
      },
    });
  },
);

test(
  "SIGTERM drains the admitted request and exits without retained socket or timer",
  {
    timeout: 10000,
    skip: process.platform === "win32" ? "Windows has no catchable SIGTERM" : false,
  },
  async (text) => {
    const script = `
    import { NodeWireServer } from ${JSON.stringify(new URL("./server.ts", import.meta.url).href)};
    const provider = new NodeWireServer({ port: 0 });
    const started = await provider.start(${JSON.stringify(limits, (_, item) => (typeof item === "bigint" ? Number(item) : item))});
  `;
    // Keep BigInt wire durations in the child rather than JSON's numbers.
    const source =
      script.replace(/"nanos":(\d+)/g, '"nanos":$1n') +
      `
    if (!started.ok) throw new Error("listen failed");
    process.once("SIGTERM", () => console.log(JSON.stringify({ event: "stopping" })));
    const accepted = provider.accept();
    console.log(JSON.stringify({ event: "listening", port: provider.address().port }));
    const job = (await accepted).value;
    if (!job) throw new Error("missing job");
    console.log(JSON.stringify({ event: "admitted" }));
    await new Promise(resolve => process.stdin.once("data", resolve));
    const sent = await provider.respond(job.id, { status: 200, headers: [], body: Buffer.from("drained"), url: "" }, false);
    if (!sent.ok) throw new Error("response failed");
    provider.finish(job.id, "Completed");
    await provider.stop();
    process.stdin.destroy();
    console.log(JSON.stringify({ event: "drained" }));
  `;
    const child = spawn(process.execPath, ["--input-type=module", "-e", source], {
      stdio: ["pipe", "pipe", "pipe"],
    });
    const closed = once(child, "close");
    let errors = "";
    child.stderr.setEncoding("utf8").on("data", (chunk) => {
      errors += chunk;
    });
    const lines = createInterface({ input: child.stdout });
    const events = new Map<string, unknown>();
    const waits = new Map<string, (value: unknown) => void>();
    lines.on("line", (line) => {
      const event = JSON.parse(line) as { event: string };
      events.set(event.event, event);
      waits.get(event.event)?.(event);
    });
    const event = (name: string): Promise<unknown> =>
      events.has(name)
        ? Promise.resolve(events.get(name))
        : new Promise((resolve) => {
            waits.set(name, resolve);
          });
    text.after(async () => {
      if (child.exitCode === null && child.signalCode === null) {
        child.kill("SIGKILL");
      }
      await closed;
      lines.close();
    });
    const listening = (await event("listening")) as { port: number };
    const call = request({ address: () => listening });
    call.request.end();
    await event("admitted");
    child.kill("SIGTERM");
    await event("stopping");
    child.stdin.write("respond");
    assert.equal((await call.reply).body, "drained");
    const [code, signal] = await closed;
    assert.equal(code, 0, errors);
    assert.equal(signal, null, errors);
    assert.ok(events.has("drained"));
  },
);

test(
  "an unfinished upload cannot hold shutdown after deadline cleanup",
  { timeout: 5000 },
  async (text) => {
    const provider = await server(text, {
      body: 0,
      deadline: { nanos: 50000000n },
      cleanup: { nanos: 5000000n },
    });
    const tick = clock(text);
    const accepted = provider.accept();
    const call = request(provider, { method: "POST", headers: { "Content-Length": "1000000" } });
    call.request.flushHeaders();
    const job = value(await accepted);
    assert.ok(job);
    const stopped = provider.stop();
    tick(50);
    assert.equal((await call.reply).status, 504);
    tick(5);
    await stopped;
    assert.equal(provider.active(), 0);
  },
);

test(
  "invalid ports return Listen rather than rejecting a host operation",
  { timeout: 5000 },
  async (text) => {
    for (const port of [-1, 65536, NaN, 0.5]) {
      const provider = new NodeWireServer({ port });
      text.after(() => provider.close());
      const result = await provider.start(limits);
      assert.equal(result.ok, false);
      if (!result.ok) {
        assert.equal(result.error.tag, "Listen");
      }
    }
  },
);

test("zero workers still admits one loop, as the SDK does", { timeout: 5000 }, async (text) => {
  const provider = new NodeWireServer({ port: 0 });
  text.after(() => provider.close());
  const effective = value(await provider.start({ ...limits, concurrency: 0 }));
  assert.equal(effective.concurrency, 1);
  const call = request(provider);
  const job = await incoming(provider, call);
  value(await provider.respond(job.id, head("one worker"), false));
  provider.finish(job.id, "Completed");
  assert.equal((await call.reply).body, "one worker");
});

test("start returns a stable snapshot of the effective limits", { timeout: 5000 }, async (text) => {
  const provider = new NodeWireServer({ port: 0 });
  text.after(() => provider.close());
  const input = structuredClone(limits);
  const started = provider.start(input);
  input.concurrency = 9;
  input.deadline.nanos = 0n;
  const effective = value(await started);
  assert.equal(effective.concurrency, 2);
  assert.equal(effective.deadline.nanos, 20_000_000_000n);
});

test(
  "closing a pending start settles it and retains no listener",
  { timeout: 5000 },
  async (text) => {
    const provider = new NodeWireServer({ port: 0 });
    text.after(() => provider.close());
    const started = provider.start(limits);
    await provider.close();
    assert.equal((await started).ok, false);
    assert.equal(provider.address(), null);
  },
);

test(
  "a failed initial upload releases its lease and preserves the waiting worker",
  { timeout: 5000 },
  async (text) => {
    const provider = await server(text, { deadline: { nanos: 50000000n } });
    const tick = clock(text);
    const accepted = provider.accept();
    const call = request(provider, { method: "POST", headers: { "Content-Length": "1000000" } });
    call.request.flushHeaders();
    // The parser has received the head once the server has a live slot.
    while (!provider.active()) {
      await new Promise<void>((resolve) => setImmediate(resolve));
    }
    tick(50);
    assert.equal((await call.reply).status, 504);
    assert.equal(provider.active(), 0);
    const next = request(provider);
    next.request.end();
    const incoming = value(await accepted);
    assert.ok(incoming);
    value(await provider.respond(incoming.id, head("still serving"), false));
    provider.finish(incoming.id, "Completed");
    assert.equal((await next.reply).body.toString(), "still serving");
  },
);

test(
  "a client that never reads cannot retain a pending response write",
  { timeout: 5000 },
  async (text) => {
    const provider = await server(text, {
      deadline: { nanos: 50000000n },
      cleanup: { nanos: 5000000n },
    });
    const tick = clock(text);
    const socket = net.connect({
      port: provider.address()!.port,
      host: "127.0.0.1",
      onread: { buffer: Buffer.alloc(1), callback: () => false },
    });
    text.after(() => socket.destroy());
    socket.on("error", () => {});
    await once(socket, "connect");
    socket.pause();
    const accepted = provider.accept();
    socket.write("GET / HTTP/1.1\r\nHost: localhost\r\n\r\n");
    const job = value(await accepted);
    assert.ok(job);
    value(await provider.respond(job.id, head(""), true));
    const cancelled = provider.cancelled(job.id);
    const pending = provider.write(job.id, Buffer.alloc(16 * 1024 * 1024));
    assert.equal((await provider.write(job.id, Buffer.from("overlap"))).ok, false);
    tick(50);
    assert.equal((await pending).ok, false);
    assert.equal(await cancelled, "Deadline");
    tick(5);
    assert.equal(provider.active(), 0);
  },
);

test(
  "aborting an undelivered accept releases only that request",
  { timeout: 10000 },
  async (text) => {
    const worker = workerServer(text);
    value(worker.take<ServerResult<ServerLimits>>({ method: "start", limits }));
    const state = worker.control({ op: "state" }) as { address: { port: number } };
    const accepted = worker.control({ op: "wait_start", call: { method: "accept" } }) as {
      ok: number;
    };
    const discarded = request({ address: () => state.address });
    const flushed = once(discarded.request, "finish");
    discarded.request.end();
    await flushed;
    worker.wait(accepted.ok);
    assert.ok(
      value(
        worker.control({
          op: "wait_poll",
          operation: accepted.ok,
        }) as ServerResult<WireIncoming | null>,
      ),
    );
    assert.equal((worker.control({ op: "state" }) as { operations: number }).operations, 1);
    assert.equal((worker.control({ op: "state" }) as { active: number }).active, 1);
    worker.control({ op: "wait_abort", operation: accepted.ok });
    assert.equal((worker.control({ op: "state" }) as { active: number }).active, 0);
    assert.equal((await discarded.reply).status, 503);

    const nextAccept = worker.control({ op: "wait_start", call: { method: "accept" } }) as {
      ok: number;
    };
    const next = request({ address: () => state.address });
    const nextFlushed = once(next.request, "finish");
    next.request.end();
    await nextFlushed;
    worker.wait(nextAccept.ok);
    const result = worker.control({
      op: "wait_poll",
      operation: nextAccept.ok,
    }) as ServerResult<WireIncoming | null>;
    const job = value(result);
    worker.control({ op: "wait_finish", operation: nextAccept.ok });
    assert.ok(job);
    value(
      worker.take<ServerResult<void>>({
        method: "respond",
        id: job.id,
        head: head("next"),
        more: false,
      }),
    );
    worker.control({ op: "finish", id: job.id, end: "Completed" });
    assert.equal((await next.reply).body, "next");
    assert.equal((worker.control({ op: "state" }) as { operations: number }).operations, 0);
  },
);

test(
  "aborting an undelivered start closes its native listener",
  { timeout: 10000 },
  async (text) => {
    const worker = workerServer(text);
    const started = worker.control({ op: "wait_start", call: { method: "start", limits } }) as {
      ok: number;
    };
    worker.wait(started.ok);
    worker.control({ op: "wait_abort", operation: started.ok });
    const state = worker.control({ op: "state" }) as { address: unknown; operations: number };
    assert.equal(state.address, null);
    assert.equal(state.operations, 0);
  },
);

test(
  "an overloaded unfinished upload closes after its 503 without draining the body",
  { timeout: 3000 },
  async (text) => {
    const provider = await server(text, { concurrency: 1 });
    const first = request(provider);
    const job = await incoming(provider, first);
    value(await provider.respond(job.id, head(), false));
    await first.reply;
    const socket = net.connect({ host: "127.0.0.1", port: provider.address()!.port });
    text.after(() => socket.destroy());
    let response = "";
    socket.setEncoding("utf8");
    socket.on("data", (chunk: string) => {
      response += chunk;
    });
    socket.on("error", () => {});
    const ended = once(socket, "end");
    await once(socket, "connect");
    socket.write("POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 1000000\r\n\r\nx");
    await ended;
    assert.match(response, /^HTTP\/1\.1 503/);
    assert.match(response.toLowerCase(), /retry-after: 1/);
    provider.finish(job.id, "Completed");
  },
);
