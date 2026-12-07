// Node transport for std.http.WireServer. Reference: hd-server-sdk
// a5edc9132cdd, providers/node.ts and adapters/dispatcher.ts. Std owns its
// retained worker loops and Lease; this engine owns sockets until finish.
import { millisecondsNanos, timerMilliseconds } from "./time.ts";
import http from "node:http";
import type { IncomingMessage, ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";
import type { Header } from "./http-decode.ts";

export interface ServerDuration {
  nanos: bigint;
}
export interface ServerLimits {
  concurrency: number;
  deadline: ServerDuration;
  cleanup: ServerDuration;
  after: ServerDuration;
  drain: ServerDuration;
  body: number;
  headers: number;
}
export interface RequestId {
  generation: bigint;
  sequence: bigint;
}
export type CancelReason = "Disconnected" | "Deadline" | "Stopping";
export type RequestEnd = "Completed" | "Failed" | "Abandoned";
export interface WireHead {
  status: number;
  headers: Header[];
  body: Uint8Array;
  url: string;
}
export interface WireIncoming {
  id: RequestId;
  request: {
    method: { tag: string; fields: { name?: string } };
    url: string;
    headers: Header[];
    body: Uint8Array;
    redirects: number;
    dns_servers: null;
    tls_roots: string[];
    tls_identity: null;
    connect_timeout: null;
    tls_handshake_timeout: null;
    response_header_timeout: null;
    body_read_timeout: null;
  };
  more: boolean;
  client_address: string;
  budget: ServerDuration;
  scoped: false;
}
export type ServerResult<Value> =
  | { ok: true; value: Value }
  | {
      ok: false;
      error: {
        tag: "Closed" | "Expired" | "Listen" | "Other";
        fields: { address?: string; message?: string };
      };
    };
const ok = <Value>(value: Value): ServerResult<Value> => ({ ok: true, value });
const closed = (): ServerResult<never> => ({ ok: false, error: { tag: "Closed", fields: {} } });
const expired = (): ServerResult<never> => ({ ok: false, error: { tag: "Expired", fields: {} } });
const other = (message: unknown): ServerResult<never> => ({
  ok: false,
  error: { tag: "Other", fields: { message: String(message) } },
});

// Node clamps oversized timers to 1 ms. Re-arm against the monotonic due
// time instead; cost: one live timer, O(duration / Node's maximum delay).
function timer(ms: number, expire: () => void): () => void {
  const due = performance.now() + ms;
  let handle: NodeJS.Timeout;
  const arm = (): void => {
    const left = due - performance.now();
    if (left <= 0) {
      expire();
    } else {
      handle = setTimeout(arm, Math.min(left, 2147483647));
    }
  };
  handle = setTimeout(arm, Math.min(ms, 2147483647));
  return () => clearTimeout(handle);
}
interface Waiter<Value> {
  active(): boolean;
  resolve: (value: Value) => boolean;
}
function waiting<Value>(signal?: AbortSignal): {
  promise: Promise<Value | null>;
  waiter: Waiter<Value>;
} {
  const deferred = Promise.withResolvers<Value | null>();
  let live = true;
  const abort = (): void => {
    settle(null);
  };
  const settle = (value: Value | null): boolean => {
    if (!live) {
      return false;
    }
    live = false;
    signal?.removeEventListener("abort", abort);
    deferred.resolve(value);
    return true;
  };
  signal?.addEventListener("abort", abort, { once: true });
  if (signal?.aborted) {
    abort();
  }
  return { promise: deferred.promise, waiter: { active: () => live, resolve: settle } };
}
interface Job {
  id: RequestId;
  request: IncomingMessage;
  response: ServerResponse;
  admitted: bigint;
  cancelled: CancelReason | null;
  cancellation: Set<Waiter<CancelReason>>;
  lifetime: AbortController;
  clearDeadline: () => void;
  clearCleanup: () => void;
  clearAfter: () => void;
  head: boolean;
  more: boolean;
  reading: boolean;
  writing: boolean;
  noBody: boolean;
}
const METHODS: Record<string, string> = {
  GET: "Get",
  HEAD: "Head",
  POST: "Post",
  PUT: "Put",
  PATCH: "Patch",
  DELETE: "Delete",
  OPTIONS: "Options",
};
function headers(request: IncomingMessage): Header[] {
  const pairs: Header[] = [];
  for (let at = 0; at < request.rawHeaders.length; at += 2) {
    pairs.push([request.rawHeaders[at], request.rawHeaders[at + 1]]);
  }
  return pairs;
}
const FRAMING = new Set([
  "connection",
  "content-length",
  "transfer-encoding",
  "date",
  "keep-alive",
  "proxy-authenticate",
  "proxy-authorization",
  "te",
  "trailer",
  "upgrade",
]);
function responseHeaders(pairs: Header[]): Header[] {
  const omitted = new Set(FRAMING);
  for (const [name, value] of pairs) {
    if (name.toLowerCase() === "connection") {
      for (const token of value.split(",")) {
        omitted.add(token.trim().toLowerCase());
      }
    }
  }
  return pairs.filter(([name]) => !omitted.has(name.toLowerCase()));
}

// Pull only the requested bytes; Node's readable high-water mark bounds
// unread socket data. Every byte crosses this engine once (O(body bytes)).
function pull(job: Job, max: number, signal?: AbortSignal): Promise<ServerResult<Uint8Array>> {
  const request = job.request;
  return new Promise((resolve) => {
    let settled = false;
    const done = (result: ServerResult<Uint8Array>): void => {
      if (settled) {
        return;
      }
      settled = true;
      request.off("readable", ready);
      request.off("end", ready);
      request.off("error", failed);
      signal?.removeEventListener("abort", abort);
      job.lifetime.signal.removeEventListener("abort", abort);
      resolve(result);
    };
    const abort = (): void => done(expired());
    const failed = (error: Error): void => done(other(error.message));
    const ready = (): void => {
      if (job.cancelled || signal?.aborted || job.lifetime.signal.aborted) {
        abort();
        return;
      }
      // read(n) waits for n bytes unless EOF: use the buffered length so a
      // short upload makes progress without waiting for an arbitrary max.
      const size = Math.min(max, request.readableLength);
      const chunk: Buffer | null = size ? request.read(size) : null;
      if (chunk !== null) {
        done(ok(chunk));
      } else if (max === 0 || request.readableEnded || request.complete) {
        done(ok(new Uint8Array()));
      } else if (request.destroyed) {
        abort();
      }
    };
    request.on("readable", ready);
    request.on("end", ready);
    request.on("error", failed);
    signal?.addEventListener("abort", abort, { once: true });
    job.lifetime.signal.addEventListener("abort", abort, { once: true });
    ready();
  });
}

function endResponse(job: Job, end: RequestEnd): void {
  if (end === "Completed" && job.head && !job.cancelled) {
    job.response.end();
  } else if (!job.response.headersSent && !job.response.destroyed) {
    job.response.writeHead(500);
    job.response.end();
  } else if (!job.response.writableFinished && !(job.cancelled && job.response.writableEnded)) {
    // A selected timeout/stop response still gets its final native flush.
    job.response.destroy();
  }
  // An unfinished upload must not retain a stopped server forever. Send
  // the selected response first, then close that connection; never drain
  // an input-controlled number of unread bytes after its lease ends.
  if (!job.request.complete) {
    if (job.response.writableFinished) {
      job.request.destroy();
    } else {
      job.response.once("finish", () => job.request.destroy());
    }
  }
}

let generation = 0n;
export interface ServerOptions {
  host?: string;
  port?: number;
  // The runtime supplies its shared Signals subscription when bound.
  subscribeStop?: (stop: () => void) => () => void;
}
export class NodeWireServer {
  private generation = ++generation;
  private sequence = 0n;
  private server: http.Server | null = null;
  private limits: ServerLimits | null = null;
  private jobs = new Map<bigint, Job>();
  private waiting = new Set<Waiter<ServerResult<WireIncoming | null>>>();
  // Admitted requests no accept has taken yet, oldest first. They count
  // against `concurrency` like running jobs, so at most that many wait here.
  private ready: Extract<ServerResult<WireIncoming>, { ok: true }>[] = [];
  private stopping = false;
  private stopped = Promise.withResolvers<void>();
  private transportClosed = false;
  private clearDrain: () => void = () => {};
  private unsubscribe: () => void = () => {};
  private options: ServerOptions;
  constructor(options: ServerOptions = {}) {
    this.options = options;
  }

  address(): AddressInfo | null {
    const address = this.server?.address();
    return address && typeof address !== "string" ? address : null;
  }
  active(): number {
    return this.jobs.size;
  }
  // `address` is where the grant says to listen (cli.cap.scope.server.*);
  // without it, the options' host and port, else 127.0.0.1:8080. `where`
  // prints it as Rust's `SocketAddr` does, so both hosts name it alike.
  private target(address?: { host: string; port: number }): {
    host: string;
    port: number;
    where: string;
  } {
    const host = address?.host ?? this.options.host ?? "127.0.0.1";
    const port = address?.port ?? this.options.port ?? 8080;
    return { host, port, where: host.includes(":") ? `[${host}]:${port}` : `${host}:${port}` };
  }
  async start(
    limits: ServerLimits,
    address?: { host: string; port: number },
  ): Promise<ServerResult<ServerLimits>> {
    if (this.server || this.stopping) {
      return other("server already started or closed");
    }
    const validCount = (value: number): boolean => Number.isSafeInteger(value) && value >= 0;
    if (
      !validCount(limits.concurrency) ||
      !validCount(limits.body) ||
      !validCount(limits.headers) ||
      [limits.deadline, limits.cleanup, limits.after, limits.drain].some(
        (value) => value.nanos < 0n,
      )
    ) {
      return other("invalid server limits");
    }
    const { host, port, where } = this.target(address);
    if (!Number.isInteger(port) || port < 0 || port > 65535) {
      return {
        ok: false,
        error: {
          tag: "Listen",
          fields: { address: where, message: "port must be an integer from 0 to 65535" },
        },
      };
    }
    const effective = { ...structuredClone(limits), concurrency: Math.max(1, limits.concurrency) };
    this.limits = effective;
    const server = http.createServer(
      { maxHeaderSize: Math.max(1, effective.headers) },
      (request, response) => {
        this.admit(request, response);
      },
    );
    this.server = server;
    // Disable Node's separate whole-request timer: admission/deadline and
    // streaming are governed by ServerLimits, including slow uploads.
    server.requestTimeout = 0;
    server.maxHeadersCount = 0;
    return new Promise((resolve) => {
      const closedBeforeStart = (): void => {
        server.off("error", failed);
        resolve(closed());
      };
      const failed = (error: Error): void => {
        server.off("close", closedBeforeStart);
        this.stopping = true;
        this.stopped.resolve();
        resolve({
          ok: false,
          error: {
            tag: "Listen",
            fields: { address: where, message: error.message },
          },
        });
      };
      server.once("error", failed);
      server.once("close", closedBeforeStart);
      server.listen(port, host, () => {
        server.off("error", failed);
        server.off("close", closedBeforeStart);
        server.on("error", () => {
          void this.close();
        });
        const stop = (): void => {
          void this.stop();
        };
        if (this.options.subscribeStop) {
          this.unsubscribe = this.options.subscribeStop(stop);
        } else {
          process.once("SIGTERM", stop);
          this.unsubscribe = () => {
            process.off("SIGTERM", stop);
          };
        }
        resolve(ok(structuredClone(effective)));
      });
    });
  }
  async accept(signal?: AbortSignal): Promise<ServerResult<WireIncoming | null>> {
    if (this.stopping) {
      return ok(null);
    }
    if (!this.server?.listening) {
      return closed();
    }
    const parked = this.ready.shift();
    if (parked) {
      return parked;
    }
    const pending = waiting<ServerResult<WireIncoming | null>>(signal);
    this.waiting.add(pending.waiter);
    try {
      return (await pending.promise) ?? ok(null);
    } finally {
      this.waiting.delete(pending.waiter);
    }
  }
  private admit(request: IncomingMessage, response: ServerResponse): void {
    const limits = this.limits;
    // std-http.limits.admission: only `concurrency` unfinished requests
    // refuse one. A free slot admits even when no accept is waiting yet.
    if (this.stopping || !limits || this.jobs.size >= limits.concurrency) {
      // A rejected upload has no lease or body reader. Close after its
      // response instead of draining a body the peer may never finish.
      const unread =
        !request.complete &&
        (request.headers["transfer-encoding"] !== undefined ||
          Number(request.headers["content-length"] ?? 0) > 0);
      response.writeHead(503, { "Retry-After": "1", ...(unread ? { Connection: "close" } : {}) });
      response.end();
      if (!unread) {
        request.resume();
      }
      return;
    }
    const job: Job = {
      id: { generation: this.generation, sequence: ++this.sequence },
      request,
      response,
      admitted: millisecondsNanos(performance.now()),
      cancelled: null,
      cancellation: new Set(),
      lifetime: new AbortController(),
      clearDeadline: () => {},
      clearCleanup: () => {},
      clearAfter: () => {},
      head: false,
      more: false,
      reading: false,
      writing: false,
      noBody: false,
    };
    this.jobs.set(job.id.sequence, job);
    job.clearDeadline = timer(timerMilliseconds(limits.deadline.nanos), () =>
      this.cancel(job, "Deadline"),
    );
    response.on("close", () => {
      if (!response.writableFinished) {
        this.cancel(job, "Disconnected");
      }
    });
    request.on("error", () => this.cancel(job, "Disconnected"));
    // cost: one bounded initial-body pass per admitted request; at most
    // concurrency jobs, each holding body bytes plus Node's high-water mark.
    void this.incoming(job).then((incoming) => {
      if (!incoming.ok) {
        // No guest received an id, so no Lease can acknowledge this job.
        this.finish(job.id, "Failed");
        return;
      }
      this.deliver(incoming);
    });
  }
  // Hands an admitted request to the longest-waiting live accept, or parks
  // it for the next accept.
  // cost: tries each waiting accept at most once; the queue holds at most
  // concurrency requests.
  private deliver(incoming: Extract<ServerResult<WireIncoming>, { ok: true }>): void {
    for (const waiter of this.waiting) {
      this.waiting.delete(waiter);
      if (waiter.resolve(incoming)) {
        return;
      }
    }
    if (this.stopping) {
      this.discard(incoming.value.id);
      return;
    }
    this.ready.push(incoming);
  }
  private async incoming(job: Job): Promise<ServerResult<WireIncoming>> {
    const chunks: Uint8Array[] = [];
    let size = 0;
    const limit = this.limits!.body;
    while (size < limit) {
      const chunk = await pull(job, limit - size);
      if (!chunk.ok) {
        return chunk;
      }
      if (!chunk.value.length) {
        break;
      }
      size += chunk.value.length;
      chunks.push(chunk.value);
    }
    const request = job.request;
    const name = request.method ?? "GET";
    let url: string;
    try {
      url = new URL(request.url ?? "/", `http://${request.headers.host ?? "localhost"}`).href;
    } catch (error) {
      this.cancel(job, "Stopping");
      return other(error);
    }
    return ok({
      id: job.id,
      request: {
        method: METHODS[name]
          ? { tag: METHODS[name], fields: {} }
          : { tag: "Other", fields: { name } },
        url,
        headers: headers(request),
        body: Buffer.concat(chunks, size),
        redirects: 0,
        dns_servers: null,
        tls_roots: [],
        tls_identity: null,
        connect_timeout: null,
        tls_handshake_timeout: null,
        response_header_timeout: null,
        body_read_timeout: null,
      },
      more: !request.complete || request.readableLength > 0,
      client_address: request.socket.remoteAddress ?? "",
      budget: {
        nanos: (() => {
          const remaining =
            this.limits!.deadline.nanos - (millisecondsNanos(performance.now()) - job.admitted);
          return remaining > 0n ? remaining : 0n;
        })(),
      },
      scoped: false,
    });
  }
  private lookup(id: RequestId): Job | undefined {
    return id.generation === this.generation ? this.jobs.get(id.sequence) : undefined;
  }
  async read(id: RequestId, max: number, signal?: AbortSignal): Promise<ServerResult<Uint8Array>> {
    const job = this.lookup(id);
    if (!job || job.cancelled) {
      return expired();
    }
    if (!Number.isSafeInteger(max) || max < 0) {
      return other("invalid read size");
    }
    if (job.reading) {
      return other("concurrent request body read");
    }
    job.reading = true;
    try {
      return await pull(job, max, signal);
    } finally {
      job.reading = false;
    }
  }
  async respond(
    id: RequestId,
    head: WireHead,
    more: boolean,
    signal?: AbortSignal,
  ): Promise<ServerResult<void>> {
    const job = this.lookup(id);
    if (!job || job.cancelled) {
      return expired();
    }
    if (job.head) {
      return other("duplicate response");
    }
    if (!Number.isInteger(head.status) || head.status < 200 || head.status > 599) {
      return other("invalid response status");
    }
    try {
      for (const [name, value] of responseHeaders(head.headers)) {
        http.validateHeaderName(name);
        http.validateHeaderValue(name, value);
      }
      for (const [name, value] of responseHeaders(head.headers)) {
        job.response.appendHeader(name, value);
      }
      job.noBody = job.request.method === "HEAD" || [204, 205, 304].includes(head.status);
      job.head = true;
      job.more = more;
      job.clearDeadline();
      // A whole body is framed by its length, so an HTTP/1.0 keep-alive
      // client (`ab -k`) keeps its connection and HTTP/1.1 sends no chunks.
      if (!more && !job.noBody) {
        job.response.setHeader("Content-Length", head.body.byteLength);
      }
      job.response.writeHead(head.status);
      if (more) {
        job.response.flushHeaders();
      }
      return await this.send(job, head.body, !more, signal);
    } catch (error) {
      return other(error);
    }
  }
  async write(id: RequestId, chunk: Uint8Array, signal?: AbortSignal): Promise<ServerResult<void>> {
    const job = this.lookup(id);
    if (!job || job.cancelled) {
      return expired();
    }
    if (!job.head || !job.more) {
      return other("response is not streaming");
    }
    return this.send(job, chunk, false, signal);
  }
  private send(
    job: Job,
    chunk: Uint8Array,
    end: boolean,
    signal?: AbortSignal,
  ): Promise<ServerResult<void>> {
    if (job.writing) {
      return Promise.resolve(other("concurrent response body write"));
    }
    job.writing = true;
    return new Promise((resolve) => {
      const response = job.response;
      let settled = false;
      let clearTimer: () => void = () => {};
      const done = (result: ServerResult<void>): void => {
        if (settled) {
          return;
        }
        settled = true;
        job.writing = false;
        clearTimer();
        response.off("error", failed);
        response.off("close", abort);
        signal?.removeEventListener("abort", abort);
        job.lifetime.signal.removeEventListener("abort", abort);
        if (end && result.ok) {
          this.answered(job);
        }
        resolve(result);
      };
      const abort = (): void => done(expired());
      const failed = (error: Error): void => done(other(error.message));
      response.on("error", failed);
      response.on("close", abort);
      signal?.addEventListener("abort", abort, { once: true });
      job.lifetime.signal.addEventListener("abort", abort, { once: true });
      if (signal?.aborted || job.lifetime.signal.aborted || response.destroyed) {
        abort();
        return;
      }
      clearTimer = timer(timerMilliseconds(this.limits!.deadline.nanos), () =>
        this.cancel(job, "Deadline"),
      );
      // Node's write callback fires once its bytes are flushed, after the
      // high-water mark has released them. Never queue another guest chunk
      // until then; an abort/close releases this operation exactly once.
      const sent = (error?: Error | null): void => {
        if (error) {
          failed(error);
        } else {
          done(ok(undefined));
        }
      };
      if (end) {
        response.end(job.noBody ? undefined : chunk, sent);
      } else if (!chunk.length || job.noBody) {
        done(ok(undefined));
      } else {
        response.write(chunk, sent);
      }
    });
  }
  private answered(job: Job): void {
    job.clearAfter();
    job.clearAfter = timer(timerMilliseconds(this.limits!.after.nanos), () =>
      this.cancel(job, "Stopping"),
    );
  }
  async cancelled(id: RequestId, signal?: AbortSignal): Promise<CancelReason> {
    const job = this.lookup(id);
    if (!job) {
      return "Stopping";
    }
    if (job.cancelled) {
      return job.cancelled;
    }
    const pending = waiting<CancelReason>(signal);
    job.cancellation.add(pending.waiter);
    try {
      return (await pending.promise) ?? "Stopping";
    } finally {
      job.cancellation.delete(pending.waiter);
    }
  }
  private cancel(job: Job, reason: CancelReason): void {
    if (job.cancelled || this.jobs.get(job.id.sequence) !== job) {
      return;
    }
    job.cancelled = reason;
    job.clearDeadline();
    job.clearAfter();
    for (const waiter of job.cancellation) {
      waiter.resolve(reason);
    }
    job.cancellation.clear();
    if (!job.response.headersSent && reason !== "Disconnected") {
      if (reason === "Deadline") {
        job.response.writeHead(504, { "Content-Type": "text/plain; charset=utf-8" });
        job.response.end("request timed out");
      } else {
        job.response.writeHead(503);
        job.response.end();
      }
    } else if (!job.response.writableFinished) {
      job.response.destroy();
    }
    job.lifetime.abort();
    job.clearCleanup = timer(timerMilliseconds(this.limits!.cleanup.nanos), () =>
      this.finish(job.id, "Abandoned"),
    );
  }
  // An accept completed natively but its operation was never delivered.
  // Keep disposal local to this request, as the SDK's failed handoff does.
  discard(id: RequestId): void {
    const job = this.lookup(id);
    if (!job) {
      return;
    }
    this.cancel(job, "Stopping");
    this.finish(id, "Abandoned");
  }
  finish(id: RequestId, end: RequestEnd): void {
    const job = this.lookup(id);
    if (!job) {
      return;
    }
    this.jobs.delete(id.sequence);
    job.clearDeadline();
    job.clearCleanup();
    job.clearAfter();
    endResponse(job, end);
    job.lifetime.abort();
    for (const waiter of job.cancellation) {
      waiter.resolve(job.cancelled ?? "Stopping");
    }
    job.cancellation.clear();
    if (this.stopping && !this.jobs.size) {
      this.clearDrain();
      this.completeStop();
    }
  }
  private completeStop(): void {
    if (this.transportClosed && !this.jobs.size) {
      this.stopped.resolve();
    }
  }
  stop(): Promise<void> {
    if (this.stopping) {
      return this.stopped.promise;
    }
    this.stopping = true;
    this.unsubscribe();
    for (const waiter of this.waiting) {
      waiter.resolve(ok(null));
    }
    this.waiting.clear();
    // std-http.limits.stopping-answer: a request no handler took gets 503.
    for (const parked of this.ready.splice(0)) {
      this.discard(parked.value.id);
    }
    if (!this.server) {
      this.stopped.resolve();
      return this.stopped.promise;
    }
    this.server.close(() => {
      this.transportClosed = true;
      this.completeStop();
    });
    if (!this.jobs.size) {
      return this.stopped.promise;
    }
    this.clearDrain = timer(timerMilliseconds(this.limits!.drain.nanos), () => {
      // cost: one pass over at most concurrency admitted leases on shutdown.
      for (const job of this.jobs.values()) {
        this.cancel(job, "Stopping");
      }
    });
    return this.stopped.promise;
  }
  async close(): Promise<void> {
    const stopped = this.stop();
    this.clearDrain();
    for (const job of this.jobs.values()) {
      this.finish(job.id, "Abandoned");
    }
    this.server?.closeAllConnections();
    await stopped;
  }
}
