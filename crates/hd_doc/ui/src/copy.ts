import { exampleInput, exampleHash, runnable, granted, type Example } from "./examples.ts";

// Copy exactly the visible code or the full example, without UI labels.
const COPY =
  '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round" aria-hidden="true"><path d="M9 9h12v12H9zM5 15H3V3h12v2"/></svg>';

function source(pre: HTMLElement, full = true): string {
  // A declaration holds one code element per signature; copy them all.
  const code = pre.classList.contains("decl") ? pre : pre.querySelector("code");
  if (!code) {
    return "";
  }
  // A trait declaration's fold label ("Show 46 methods") is UI, not code.
  const hidden =
    full || !pre.parentElement?.querySelector(".allcode input:not(:checked)")
      ? "summary"
      : ".omitted, summary";
  if (!code.querySelector(hidden)) {
    return code.textContent ?? "";
  }
  const visible = code.cloneNode(true) as Element;
  for (const part of visible.querySelectorAll(hidden)) {
    part.remove();
  }
  return visible.textContent ?? "";
}

// A local file or a plain HTTP preview may have no Clipboard API.
async function copy(text: string): Promise<void> {
  if (navigator.clipboard) {
    await navigator.clipboard.writeText(text);
    return;
  }
  const focused = document.activeElement;
  const field = document.createElement("textarea");
  field.value = text;
  field.style.cssText = "position:fixed;left:-10000px;top:0";
  document.body.append(field);
  try {
    field.select();
    if (!document.execCommand("copy")) {
      throw new Error("Copy failed");
    }
  } finally {
    field.remove();
    if (focused instanceof HTMLElement) {
      focused.focus({ preventScroll: true });
    }
  }
}

function copyButton(pre: HTMLElement, full: boolean): HTMLButtonElement {
  const button = document.createElement("button");
  const name = full ? "Copy with imports" : "Copy code";
  button.type = "button";
  button.className = full ? "copy-full" : "copy";
  button.setAttribute("aria-label", name);
  if (full) {
    button.textContent = name;
  } else {
    button.innerHTML = COPY;
  }
  button.addEventListener("click", async () => {
    let label = "Copied";
    try {
      await copy(source(pre, full));
    } catch {
      label = "Copy failed";
    }
    button.setAttribute("aria-label", label);
    button.dataset.state = label === "Copied" ? "done" : "failed";
    if (full) {
      button.textContent = label;
    }
    setTimeout(() => {
      button.setAttribute("aria-label", name);
      delete button.dataset.state;
      if (full) {
        button.textContent = name;
      }
    }, 1200);
  });
  return button;
}

export function initCopy(): void {
  for (const pre of document.querySelectorAll<HTMLElement>(
    ".reading pre.decl, .reading .example > pre",
  )) {
    pre.append(copyButton(pre, false));
    pre.parentElement?.querySelector(":scope > .allcode")?.after(copyButton(pre, true));
  }
}

// Use the complete text as identity. Equal snippets can hide different
// imports, and two different blocks can have the same short hash.
export function initRun(examples: Example[], signal: AbortSignal): void {
  const site = document.querySelector<HTMLElement>(".site-nav [data-example-repl]")?.dataset;
  if (!site?.exampleRepl || !site.exampleWorker || !Array.isArray(examples)) {
    return;
  }
  const target = new URL(site.exampleRepl, location.href);
  const url = new URL(site.exampleWorker, location.href);
  if (
    target.origin !== location.origin ||
    url.origin !== location.origin ||
    !["http:", "https:"].includes(target.protocol)
  ) {
    return;
  }
  const bySource = new Map(examples.map((example) => [example.source, example]));
  const blocks = new Map<Example, HTMLElement[]>();
  const jobs = new Map<number, Example>();
  let worker: Worker | undefined;
  let next = 0;
  let idle: number | undefined;

  function start(): Worker {
    const compiler = new Worker(url, { type: "module" });
    compiler.onmessage = ({ data }) => {
      if (signal.aborted || data.kind !== "example") {
        return;
      }
      const example = jobs.get(data.id);
      jobs.delete(data.id);
      if (jobs.size === 0) {
        // Reuse a warm worker while scrolling, release its compiler when idle.
        idle = window.setTimeout(() => {
          compiler.terminate();
          worker = undefined;
        }, 15000);
      }
      if (!example || !granted(data.capabilities)) {
        return;
      }
      void exampleHash(example)
        .then((hash) => {
          if (!hash || signal.aborted) {
            return;
          }
          for (const pre of blocks.get(example) ?? []) {
            const run = document.createElement("a");
            run.className = "run-example";
            run.href = target.href + hash;
            run.textContent = "Run in REPL";
            pre.after(run);
          }
        })
        .catch(() => {
          // A browser unable to encode a share link can still copy the code.
        });
    };
    return compiler;
  }

  // Observe one group per distinct source. Compile it once, on first view.
  const observer = new IntersectionObserver((entries) => {
    if (signal.aborted) {
      return;
    }
    for (const entry of entries) {
      if (!entry.isIntersecting || !(entry.target instanceof HTMLElement)) {
        continue;
      }
      const example = bySource.get(source(entry.target));
      if (!example?.repl) {
        continue;
      }
      for (const pre of blocks.get(example) ?? []) {
        observer.unobserve(pre);
      }
      bySource.delete(example.source);
      clearTimeout(idle);
      worker ??= start();
      jobs.set(++next, example);
      worker.postMessage({ kind: "example", id: next, input: exampleInput(example) });
    }
  });
  signal.addEventListener(
    "abort",
    () => {
      observer.disconnect();
      clearTimeout(idle);
      worker?.terminate();
    },
    { once: true },
  );
  for (const pre of document.querySelectorAll<HTMLElement>(".reading .example > pre")) {
    const example = bySource.get(source(pre));
    if (!example || !runnable(example)) {
      continue;
    }
    const group = blocks.get(example) ?? [];
    group.push(pre);
    blocks.set(example, group);
    observer.observe(pre);
  }
}
