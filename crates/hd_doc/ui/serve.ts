// pnpm doc:dev builds hd once, then regenerates std with templates from
// disk. CSS and the esbuild bundle are served directly for live reload.
import { execFileSync } from "node:child_process";
import { watch } from "node:fs";
import { readFile, stat } from "node:fs/promises";
import { createServer, type ServerResponse } from "node:http";
import { dirname, extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";
import { context } from "esbuild";
import { OPTIONS } from "./build.ts";

const ROOT = dirname(fileURLToPath(import.meta.url));
const REPO = join(ROOT, "../../..");
const SITE = join(REPO, "target", "doc-dev");
const HD =
  process.env.HD ?? join(REPO, "target/debug", process.platform === "win32" ? "hd.exe" : "hd");
if (!process.env.HD) {
  execFileSync("cargo", ["build", "-j", "2", "-p", "hd_command", "--bin", "hd"], {
    cwd: REPO,
    stdio: "inherit",
    timeout: 600000,
  });
}
function generate(): void {
  execFileSync(HD, ["doc", "--std", "--out", SITE], {
    cwd: REPO,
    stdio: "inherit",
    timeout: 120000,
    env: { ...process.env, HD_DOC_TEMPLATES: join(ROOT, "templates") },
  });
}
generate();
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
    if (kinds.has(".html")) {
      try {
        generate();
      } catch (error) {
        console.error(error);
        return;
      }
    }
    send(kinds.size === 1 && kinds.has(".css") ? "css" : "page");
  }, 40);
});

async function fileFor(urlPath: string): Promise<string | null> {
  const relative = normalize("/" + decodeURIComponent(urlPath)).slice(1);
  const base = relative === "style.css" || relative === "assets/doc.js" ? ROOT : SITE;
  let path = join(base, relative);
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
  if (path === join(ROOT, "style.css")) {
    body = (await readFile(join(ROOT, "../src/assets/theme.css"), "utf8")) + body;
  }
  if (extname(path) === ".html") {
    body = body.toString("utf8").replace("</body>", `${RELOAD}\n</body>`);
  }
  response.writeHead(200, { "content-type": type, "cache-control": "no-store" });
  response.end(body);
}).listen(PORT, () => {
  console.log(`hd doc pages: http://localhost:${PORT}/`);
});
