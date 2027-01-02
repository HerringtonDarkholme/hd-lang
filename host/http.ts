// The default profile's HTTP client (std-http.send.*): a worker thread
// that `node.ts` starts on a program's first `Http.send!`. The program's
// thread exchanges short start/poll/abort messages on `port` and `flag`.
// This thread owns each request and its response body until completion;
// the guest can poll its clock while it waits, and abort destroys the
// request across every redirect or while its body is still arriving.
//
// - The grant covers a request by its URL's host and port
//   (cli.cap.scope.host, .host.forms), and each redirect target as a new
//   request (cli.cap.scope.redirect).
// - Up to the request's redirect limit are followed; the next is `TooManyRedirects` with
//   its target (std-http.send.redirect-limit). A 303, or a 301 or 302 of a
//   `POST`, continues as a `GET` without a body, as `fetch` does.
// - Every status is a response (std-http.send.status). Headers keep their
//   repeats (std-http.headers.fields); a name arrives in lowercase, and the
//   values of one name keep their order, grouped at the name's first
//   appearance (std-http.headers.case, .order). The body is whole
//   (std-http.bodies). The response's `url` is the last request's URL
//   (std-http.response.url).
// - A request that takes longer than the provider's 30 s bound is
//   `Timeout` (std-http.send.provider-timeout).
// - A derived provider's extra roots and client identity reach each HTTPS
//   hop, and its four phase timeouts bound each hop's connect, TLS
//   handshake, response headers and body (std-http.settings.*). A setting
//   this host does not honour is `UnsupportedSetting` before any work.
import { serve, notifyResult } from "./worker-control.ts";
import type { Flag } from "./worker-control.ts";
import http from "node:http";
import https from "node:https";
import tls from "node:tls";
import { createGrant, isAsciiUrl, unsupportedSetting, writtenHost } from "./core.ts";
import { MAX_DECODED_BYTES, decodedResponse, hasNoBody } from "./http-decode.ts";
import type { DecodedResponse, Header, HttpFailure } from "./http-decode.ts";
import { pathSeparator, resolveTarget } from "./node-files.ts";
import { workerData } from "node:worker_threads";
import type { ClientRequest } from "node:http";
import type { MessagePort } from "node:worker_threads";

// The provider's default timeout (std-http.request.default-timeout).
const DEFAULT_TIMEOUT_MS = 30_000;

interface TlsIdentity {
  certificateChain: string;
  privateKey: string;
}

interface HttpSettings {
  dnsServers: string[] | null;
  tlsRoots: string[];
  tlsIdentity: TlsIdentity | null;
  connectTimeout: number | null;
  tlsHandshakeTimeout: number | null;
  responseHeaderTimeout: number | null;
  bodyReadTimeout: number | null;
}

interface HttpRequest {
  method: string;
  url: string;
  headers: Header[];
  body: Uint8Array;
  redirects: number;
  settings: HttpSettings | null;
  grants?: Record<string, boolean | string[]>;
}

interface HttpResponse extends DecodedResponse {
  url?: string;
}

type HttpResult = HttpResponse | HttpFailure;

interface OnceRequest {
  url: URL;
  host: string;
  method: string;
  headers: Header[];
  body: Uint8Array;
  ms: number;
  signal: AbortSignal;
  settings?: HttpSettings | null;
}

type HttpControlRequest =
  | ({ op: "start" } & HttpRequest)
  | { op: "poll" | "abort"; operation: number }
  | { op: "open" };

interface HttpState {
  controller: AbortController;
  result: HttpResult | null;
}

interface HttpWorkerData {
  port: MessagePort;
  flag: Flag;
  reactor?: Flag;
}

interface ErrorLike {
  code?: string;
  message?: unknown;
}

const errorLike = (error: unknown): ErrorLike =>
  typeof error === "object" && error !== null ? (error as ErrorLike) : {};
const err = (variant: string, text: string | null = null): HttpFailure => ({
  error: variant,
  text,
});

// The settings this host honours (std-http.settings.host-support). A custom
// resolver waits for its resolver-endpoint grant.
const SUPPORTED = [
  "tls.roots",
  "tls.identity",
  "connect_timeout",
  "tls_handshake_timeout",
  "response_header_timeout",
  "body_read_timeout",
];

// Extra roots extend the platform's store, never replace it
// (std-http.settings.tls.extend): Node's `ca` option replaces it, so the
// default store comes first.
const defaultRoots = () =>
  typeof tls.getCACertificates === "function"
    ? tls.getCACertificates("default")
    : tls.rootCertificates;

// The TLS options of a derived provider's settings, for an HTTPS hop.
const tlsOptions = (settings: HttpSettings | null): https.RequestOptions => {
  const options: https.RequestOptions = {};
  if (settings?.tlsRoots?.length) {
    options.ca = [...defaultRoots(), ...settings.tlsRoots];
  }
  if (settings?.tlsIdentity) {
    options.cert = settings.tlsIdentity.certificateChain;
    options.key = settings.tlsIdentity.privateKey;
  }
  return options;
};

const TLS_CODES = new Set([
  "CERT_HAS_EXPIRED",
  "CERT_NOT_YET_VALID",
  "DEPTH_ZERO_SELF_SIGNED_CERT",
  "SELF_SIGNED_CERT_IN_CHAIN",
  "UNABLE_TO_GET_ISSUER_CERT",
  "UNABLE_TO_GET_ISSUER_CERT_LOCALLY",
  "UNABLE_TO_VERIFY_LEAF_SIGNATURE",
]);
const REQUEST_VALIDATION_CODES = new Set(["ERR_INVALID_CHAR", "ERR_INVALID_HTTP_TOKEN"]);

function requestUrl(url: string): URL | null {
  try {
    if (!isAsciiUrl(url)) {
      return null;
    }
    const parsed = new URL(url);
    return ["http:", "https:"].includes(parsed.protocol) ? parsed : null;
  } catch {
    return null;
  }
}

function requestPort(url: URL): number {
  if (url.port) {
    return Number(url.port);
  }
  return url.protocol === "https:" ? 443 : 80;
}
const finalResponse = (
  request: HttpRequest,
  got: HttpResult,
  location: string | undefined,
): boolean =>
  got.error !== undefined ||
  request.redirects === 0 ||
  ![301, 302, 303, 307, 308].includes(got.status!) ||
  location === undefined;
// Those that say who asks, which another host must not learn
// (std-http.send.redirect.cross-host), and those of a body.
const CREDENTIALS = ["authorization", "cookie"];
const OF_BODY = ["content-type", "content-length", "transfer-encoding"];
const without = (headers: Header[], names: string[]): Header[] =>
  headers.filter(([name]) => !names.includes(name.toLowerCase()));
const redirectsToGet = (status: number, method: string): boolean =>
  status === 303 || ((status === 301 || status === 302) && method === "POST");

// The `HttpError` of a failed connection to `host`.
const failure = (error: unknown, host: string): HttpFailure => {
  const detail = errorLike(error);
  const code = detail.code ?? "";
  if (
    code === "ENOTFOUND" ||
    code === "EAI_AGAIN" ||
    code === "EAI_NODATA" ||
    code === "EAI_FAIL"
  ) {
    return err("Dns", host);
  }
  // A fatal TLS alert from the peer, such as `unknown_ca`, surfaces as
  // `EPROTO` with OpenSSL's text (`tlsv1 alert unknown ca`).
  const alert = code === "EPROTO" && /\b(tls|ssl)/i.test(String(detail.message));
  if (TLS_CODES.has(code) || code.startsWith("ERR_TLS") || code.startsWith("ERR_SSL") || alert) {
    return err("Tls", String(detail.message));
  }
  return err("Connect", String(detail.message ?? error));
};

function transportHeaders(headers: Header[], body: Uint8Array, url: URL, host: string): Header[] {
  const encoded: Header[] = headers.some(([name]) => /^accept-encoding$/i.test(name))
    ? headers
    : [
        ...headers,
        [
          "Accept-Encoding",
          headers.some(([name]) => /^range$/i.test(name)) ? "identity" : "gzip, deflate",
        ] as Header,
      ];
  const framed = encoded.some(([name]) => /^(content-length|transfer-encoding)$/i.test(name));
  const sized: Header[] =
    body.length && !framed
      ? [...encoded, ["Content-Length", String(body.length)] as Header]
      : encoded;
  const shown = host.includes(":") ? `[${host}]` : host;
  const authority = url.port ? `${shown}:${url.port}` : shown;
  return sized.some(([name]) => /^host$/i.test(name))
    ? sized
    : [["Host", authority] as Header, ...sized];
}

function requestFailure(error: unknown, secure: boolean, host: string): HttpFailure {
  const detail = errorLike(error);
  if (REQUEST_VALIDATION_CODES.has(detail.code ?? "")) {
    return err("Other", String(detail.message ?? error));
  }
  return secure ? err("Tls", String(detail.message ?? error)) : failure(error, host);
}

// One request without redirects, within `ms` milliseconds, each of its
// phases within the provider's phase timeouts (std-http.settings.phase-timeouts).
const once = ({
  url,
  host,
  method,
  headers,
  body,
  ms,
  signal,
  settings = null,
}: OnceRequest): Promise<HttpResult> =>
  new Promise<HttpResult>((done) => {
    if (ms <= 0) {
      done(err("Timeout"));
      return;
    }
    if (signal.aborted) {
      done(err("Other", "request cancelled"));
      return;
    }
    const secure = url.protocol === "https:";
    const lib = secure ? https : http;
    let settled = false;
    let timer: NodeJS.Timeout | null = null;
    let phaseTimer: NodeJS.Timeout | null = null;
    let req: ClientRequest | null = null;
    const aborted = () => settle(err("Other", "request cancelled"));
    const settle = (result: HttpResult): void => {
      if (!settled) {
        settled = true;
        if (timer !== null) {
          clearTimeout(timer);
        }
        if (phaseTimer !== null) {
          clearTimeout(phaseTimer);
        }
        signal.removeEventListener("abort", aborted);
        done(result);
      }
    };
    // Starts the next phase's timer, ending the previous one; a zero
    // limit expires at once (std-http.settings.zero-timeout).
    const phase = (limit: number | null | undefined): void => {
      if (phaseTimer !== null) {
        clearTimeout(phaseTimer);
      }
      phaseTimer = null;
      if (limit == null || settled) {
        return;
      }
      const expire = () => {
        settle(err("Timeout"));
        req?.destroy();
      };
      if (limit <= 0) {
        expire();
      } else {
        phaseTimer = setTimeout(expire, limit);
      }
    };
    // The connect phase starts before DNS (std-http.settings.phase-timeouts).
    phase(settings?.connectTimeout);
    if (settled) {
      return;
    }
    // A body is sent with its length, as `fetch` sends a byte body,
    // unless the request gives its own framing.
    // Compression negotiation is raw-transport policy. Providers and
    // caller-visible request values keep exactly the headers the caller
    // wrote; only the bytes sent on this transport gain the default.
    // Headers go to Node as a raw list, which keeps repeated names in
    // order but makes Node skip its own `Host`; an HTTP/1.1 request
    // needs one (RFC 9112 3.2), so the URL's authority supplies it unless
    // the request names its own. The host is the one as written, not
    // WHATWG's rewrite of it (std-http.url.no-normalize); a name such as
    // `127.1` is the resolver's to resolve.
    const all = transportHeaders(headers, body, url, host);
    try {
      const request = lib.request({
        protocol: url.protocol,
        host,
        port: url.port || undefined,
        path: url.pathname + url.search,
        method,
        headers: all.flat(),
        agent: false,
        signal,
        ...(secure ? tlsOptions(settings) : {}),
      });
      req = request;
    } catch (error) {
      // Node builds the TLS context here: a root or identity it cannot
      // load is a TLS failure. Request syntax keeps its exact portable
      // validation error on both HTTP and HTTPS.
      settle(requestFailure(error, secure, host));
      return;
    }
    // Connect ends at the TCP connection, the TLS handshake then runs to a
    // secure connection, and the header wait starts once the request is
    // written. Node makes a new connection for every hop (`agent: false`).
    req.on("socket", (socket) => {
      socket.once("connect", () => phase(secure ? settings?.tlsHandshakeTimeout : null));
      if (secure) {
        socket.once("secureConnect", () => phase(null));
      }
    });
    let responded = false;
    req.on("finish", () => {
      if (!responded) {
        phase(settings?.responseHeaderTimeout);
      }
    });
    // Node 24 silently drops response headers past 1000 pairs; a request
    // option does not lift that, the property does (0 is no limit).
    // This transport preserves raw pairs; std-http.headers.combined also
    // permits platforms to combine repeated non-cookie fields.
    req.maxHeadersCount = 0;
    timer = setTimeout(() => {
      settle(err("Timeout"));
      req.destroy();
    }, ms);
    signal.addEventListener("abort", aborted, { once: true });
    req.on("error", (error) => settle(failure(error, host)));
    req.on("response", (res) => {
      responded = true;
      phase(settings?.bodyReadTimeout);
      const groups = new Map<string, string[]>();
      for (let i = 0; i + 1 < res.rawHeaders.length; i += 2) {
        const name = res.rawHeaders[i].toLowerCase();
        if (!groups.has(name)) {
          groups.set(name, []);
        }
        groups.get(name)!.push(res.rawHeaders[i + 1]);
      }
      const pairs: Header[] = [...groups].flatMap(([name, values]) =>
        values.map((value): Header => [name, value]),
      );
      const codings = pairs
        .filter(([name]) => name === "content-encoding")
        .flatMap(([, value]) => value.split(",").map((part) => part.trim().toLowerCase()));
      const decodedIsWireBody = codings.every((coding) => coding === "identity");
      const chunks: Buffer[] = [];
      let received = 0;
      res.on("data", (chunk: Buffer) => {
        received += chunk.length;
        if (
          !hasNoBody(method, res.statusCode!) &&
          decodedIsWireBody &&
          received > MAX_DECODED_BYTES
        ) {
          settle(err("OutputTooLarge"));
          res.destroy();
          return;
        }
        chunks.push(chunk);
      });
      res.on("error", (error) => settle(failure(error, host)));
      res.on("end", () => {
        settle(decodedResponse(method, res.statusCode!, pairs, Buffer.concat(chunks)));
      });
    });
    req.end(body.length ? Buffer.from(body) : undefined);
  });

type Sent = Pick<HttpRequest, "method" | "headers" | "body">;

// What a redirect of `status` sends on, to another host if it is `elsewhere`.
function redirected(sent: Sent, status: number, elsewhere: boolean): Sent {
  const headers = elsewhere ? without(sent.headers, CREDENTIALS) : sent.headers;
  return redirectsToGet(status, sent.method)
    ? { method: "GET", headers: without(headers, OF_BODY), body: new Uint8Array(0) }
    : { ...sent, headers };
}

// A request and its redirects, as the program's grant allows them.
async function send(request: HttpRequest, signal: AbortSignal): Promise<HttpResult> {
  // Every changed setting is checked before any URL, grant or connection
  // work (std-http.settings.preflight).
  const refused = unsupportedSetting(request.settings, SUPPORTED);
  if (refused) {
    return refused;
  }
  const grant = createGrant(request.grants, resolveTarget, pathSeparator);
  let { url } = request;
  let sent: Sent = { method: request.method, headers: request.headers, body: request.body };
  let written = url;
  const deadline = Date.now() + DEFAULT_TIMEOUT_MS;
  for (let redirects = 0; ; redirects++) {
    if (signal.aborted) {
      return err("Other", "request cancelled");
    }
    const parsedUrl = requestUrl(url);
    if (!parsedUrl) {
      return err("InvalidUrl", url);
    }
    const host = writtenHost(written);
    const port = requestPort(parsedUrl);
    if (!grant.coversHost("Http", host, port)) {
      return err("NotGranted", host);
    }
    const got = await once({
      url: parsedUrl,
      host,
      ...sent,
      ms: deadline - Date.now(),
      signal,
      settings: request.settings,
    });
    const location = got.headers?.find(([count]) => count.toLowerCase() === "location")?.[1];
    if (finalResponse(request, got, location)) {
      return got.error !== undefined ? got : { ...got, url };
    }
    const redirectLocation = location!;
    const response = got as HttpResponse;
    // A Location outside printable ASCII is no RFC 3986 URL.
    if (!isAsciiUrl(redirectLocation)) {
      return err("InvalidUrl", redirectLocation);
    }
    const next = new URL(redirectLocation, parsedUrl);
    url = next.href;
    // A relative Location keeps the host as written; an absolute one
    // brings its own.
    if (/^([a-z][a-z0-9+.-]*:)?\/\//i.test(redirectLocation)) {
      written = redirectLocation.startsWith("//")
        ? `${parsedUrl.protocol}${redirectLocation}`
        : redirectLocation;
    }
    if (redirects === request.redirects) {
      return err("TooManyRedirects", url);
    }
    sent = redirected(sent, response.status, next.hostname !== parsedUrl.hostname);
  }
}

// Replies go only to control calls; asynchronous completion never posts
// an unsolicited message that could become another operation's reply.
const operations = new Map<number, HttpState>();
let nextOperation = 1;
const run = (request: HttpControlRequest): unknown => {
  switch (request.op) {
    case "start": {
      const operation = nextOperation++;
      const controller = new AbortController();
      const state: HttpState = { controller, result: null };
      operations.set(
        operation,
        notifyResult(state, workerData as HttpWorkerData, `wait:${operation}`),
      );
      const complete = (result: HttpResult): void => {
        if (operations.get(operation) === state) {
          state.result = result;
        }
      };
      send(request, controller.signal).then(complete, (error: unknown) =>
        complete(err("Other", String(errorLike(error).message ?? error))),
      );
      return { ok: operation };
    }
    case "poll": {
      const state = operations.get(request.operation);
      if (state === undefined) {
        throw new Error("unknown HTTP operation");
      }
      if (state.result === null) {
        return { pending: true };
      }
      operations.delete(request.operation);
      return state.result;
    }
    case "abort":
      operations.get(request.operation)?.controller.abort();
      operations.delete(request.operation);
      return { ok: null };
    case "open":
      return { ok: operations.size };
    default:
      throw new Error("unknown HTTP control call");
  }
};

const { port, flag } = workerData as HttpWorkerData;
serve(port, flag, run);
