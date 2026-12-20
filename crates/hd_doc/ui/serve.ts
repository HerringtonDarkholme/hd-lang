// Dev server for the doc pages: serves crates/hd_doc/ui/ and reloads the
// open page when a file there changes. A stylesheet change swaps the
// stylesheet in place, with no page reload. The reload snippet is added to
// each HTML response here. It also rebuilds assets/doc.js from src/ on every
// change, and the rebuilt bundle reloads the page like any other file. The
// fonts come from ../src/assets/fonts, where the stylesheet points.
//
//   pnpm doc:dev            # http://localhost:4174/
//   PORT=5000 pnpm doc:dev

import { watch } from "node:fs";
import { readFile, stat } from "node:fs/promises";
import { createServer, type ServerResponse } from "node:http";
import { dirname, extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";
import { context } from "esbuild";
import { OPTIONS } from "./build.ts";

const ROOT = dirname(fileURLToPath(import.meta.url));
const FONTS = join(ROOT, "..", "src", "assets", "fonts");
const PORT = Number(process.env.PORT ?? "4174");

const TYPES: Readonly<Record<string, string>> = {
  ".html": "text/html; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".json": "application/json",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".woff2": "font/woff2",
};

const RELOAD = `<script>
(() => {
  const events = new EventSource("/__reload");
  events.addEventListener("css", () => {
    for (const link of document.querySelectorAll('link[rel="stylesheet"]')) {
      const url = new URL(link.href);
      url.searchParams.set("t", String(Date.now()));
      link.href = url.href;
    }
  });
  events.addEventListener("page", () => location.reload());
})();
</script>`;

const clients = new Set<ServerResponse>();

function send(event: string): void {
  for (const client of clients) {
    client.write(`event: ${event}\ndata: \n\n`);
  }
}

let timer: ReturnType<typeof setTimeout> | undefined;
let pending = new Set<string>();
watch(ROOT, { recursive: true }, (_kind, file) => {
  if (!file || file.endsWith(".ts")) {
    return;
  }
  pending.add(extname(file));
  clearTimeout(timer);
  timer = setTimeout(() => {
    const kinds = pending;
    pending = new Set();
    send(kinds.size === 1 && kinds.has(".css") ? "css" : "page");
  }, 40);
});

async function fileFor(urlPath: string): Promise<string | null> {
  const relative = normalize(decodeURIComponent(urlPath)).replace(/^(\.\.[/\\])+/, "");
  const fonts = relative.match(/^[/\\]src[/\\]assets[/\\]fonts[/\\]([\w.-]+)$/);
  let path = fonts ? join(FONTS, fonts[1]) : join(ROOT, relative);
  if (!fonts && !path.startsWith(ROOT)) {
    return null;
  }
  try {
    if ((await stat(path)).isDirectory()) {
      path = join(path, "index.html");
    }
    await stat(path);
    return path;
  } catch {
    return null;
  }
}

const bundler = await context(OPTIONS);
await bundler.watch();

createServer(async (request, response) => {
  const url = new URL(request.url ?? "/", "http://localhost");
  if (url.pathname === "/__reload") {
    response.writeHead(200, {
      "content-type": "text/event-stream",
      "cache-control": "no-store",
      connection: "keep-alive",
    });
    response.write(": connected\n\n");
    clients.add(response);
    request.on("close", () => clients.delete(response));
    return;
  }
  const path = await fileFor(url.pathname);
  if (!path) {
    response.writeHead(404, { "content-type": "text/plain; charset=utf-8" });
    response.end("not found\n");
    return;
  }
  const type = TYPES[extname(path)] ?? "application/octet-stream";
  let body: Buffer | string = await readFile(path);
  if (extname(path) === ".html") {
    body = body.toString("utf8").replace("</body>", `${RELOAD}\n</body>`);
  }
  response.writeHead(200, { "content-type": type, "cache-control": "no-store" });
  response.end(body);
}).listen(PORT, () => {
  console.log(`hd doc pages: http://localhost:${PORT}/`);
});
