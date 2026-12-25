import { exampleInput, missingGrants, runnable, type Example } from "./examples.ts";

// Copy exactly the code on screen, without UI labels: an example's omitted
// lines only while Show all code shows them (owner, 2026-12-20).
const COPY =
  '<svg class="idle" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round" aria-hidden="true"><path d="M9 9h12v12H9zM5 15H3V3h12v2"/></svg>';
// Shown with a "Copied" label while a copy has just succeeded (owner, 2026-12-21).
const DONE =
  '<svg class="done" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12.5l4.5 4.5L19 7.5"/></svg>';

function source(pre: HTMLElement): string {
  // A declaration holds one code element per signature; copy them all.
  const code = pre.classList.contains("decl") ? pre : pre.querySelector("code");
  if (!code) {
    return "";
  }
  // A trait declaration's fold label ("Show 46 methods") is UI, not code.
  const hidden = pre.closest(".example")?.querySelector(".allcode input:not(:checked)")
    ? ".omitted, summary"
    : "summary";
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

function copyButton(pre: HTMLElement): HTMLButtonElement {
  const button = document.createElement("button");
  const toggle = pre.closest(".example")?.querySelector<HTMLInputElement>(".allcode input");
  const name = (): string => {
    if (!toggle) {
      return "Copy code";
    }
    return toggle.checked ? "Copy code with setup" : "Copy visible code";
  };
  button.type = "button";
  button.className = "copy";
  const reset = (): void => {
    button.title = name();
    button.setAttribute("aria-label", button.title);
    delete button.dataset.state;
  };
  toggle?.addEventListener("change", reset);
  reset();
  button.innerHTML = COPY + DONE;
  const said = document.createElement("span");
  said.className = "said";
  said.setAttribute("aria-hidden", "true");
  button.append(said);
  let timer: number | undefined;
  button.addEventListener("click", async () => {
    let label = "Copied";
    try {
      await copy(source(pre));
    } catch {
      label = "Copy failed";
    }
    button.setAttribute("aria-label", label);
    button.dataset.state = label === "Copied" ? "done" : "failed";
    said.textContent = label;
    clearTimeout(timer);
    timer = window.setTimeout(reset, 1500);
  });
  return button;
}

export function initCopy(): void {
  for (const pre of document.querySelectorAll<HTMLElement>(
    ".reading pre.decl, .reading .example > pre",
  )) {
    // The block's icon buttons, top right: Show all code, Run, Copy.
    const tools = document.createElement("div");
    tools.className = "tools";
    tools.append(copyButton(pre));
    pre.append(tools);
  }
}

interface Panel {
  openExample(worker: string, input?: string, trigger?: HTMLButtonElement): void;
}

let panel: Promise<Panel> | undefined;
function loadPanel(script: URL): Promise<Panel> {
  const css = document.createElement("link");
  css.rel = "stylesheet";
  css.href = new URL("repl.css", script).href;
  const styled = new Promise<void>((resolve, reject) => {
    css.onload = () => resolve();
    css.onerror = reject;
  });
  document.head.append(css);
  return Promise.all([import(script.href), styled])
    .then(([module]) => module)
    .catch((error) => {
      css.remove();
      panel = undefined;
      throw error;
    });
}

function runButton(
  script: URL,
  worker: URL,
  input: string,
  signal: AbortSignal,
): HTMLButtonElement {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "run-example";
  button.setAttribute("aria-label", "Run in REPL");
  button.title = "Run in REPL";
  button.innerHTML =
    '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round" aria-hidden="true"><path d="M6 4l14 8-14 8Z"/></svg>';
  button.addEventListener("click", async () => {
    button.disabled = true;
    button.setAttribute("aria-busy", "true");
    button.title = "Loading REPL…";
    try {
      const dock = await (panel ??= loadPanel(script));
      if (!signal.aborted) {
        dock.openExample(worker.href, input, button);
      }
      button.title = "Run in REPL";
    } catch {
      button.title = "Retry loading REPL";
    } finally {
      button.removeAttribute("aria-busy");
      button.setAttribute("aria-label", button.title);
      button.disabled = false;
    }
  });
  return button;
}

function panelAssets(): { script: URL; worker: URL } | undefined {
  const site = document.querySelector<HTMLElement>(".site-nav [data-example-repl]")?.dataset;
  if (!site?.exampleRepl || !site.exampleWorker) {
    return;
  }
  const script = new URL(site.exampleRepl, location.href);
  const worker = new URL(site.exampleWorker, location.href);
  if (
    script.origin !== location.origin ||
    worker.origin !== location.origin ||
    !["http:", "https:"].includes(script.protocol) ||
    !script.pathname.endsWith("/assets/repl.js")
  ) {
    return;
  }
  return { script, worker };
}

function unavailableReason(example: Example): string | undefined {
  const missing = missingGrants(example);
  if (missing.length) {
    return `The browser REPL doesn’t grant ${missing.join(", ")}.`;
  }
  if (example.diagnostic) {
    return `The browser REPL couldn’t compile this example (${example.diagnostic}).`;
  }
  return undefined;
}

export function initRun(examples: Example[], signal: AbortSignal): void {
  const assets = panelAssets();
  if (!assets || !Array.isArray(examples)) {
    return;
  }
  const { script, worker } = assets;
  if (location.hash.startsWith("#repl=") && !panel) {
    void (panel = loadPanel(script))
      .then((dock) => {
        if (!signal.aborted) {
          dock.openExample(worker.href);
        }
      })
      .catch(() => {
        /* Copy stays available offline. */
      });
  }
  // Visible snippets may hide different imports. Match the complete source.
  const bySource = new Map(examples.map((example) => [example.source, example]));
  for (const pre of document.querySelectorAll<HTMLElement>(".reading .example > pre")) {
    const source = pre.querySelector("code")?.textContent ?? "";
    const example = bySource.get(source);
    if (!example) {
      continue;
    }
    if (example.linked && runnable(example)) {
      const input = exampleInput(example);
      pre
        .querySelector(":scope > .tools > .copy")
        ?.before(runButton(script, worker, input, signal));
      continue;
    }
    const reason = unavailableReason(example);
    if (reason) {
      const details = document.createElement("details");
      details.className = "run-reason";
      const summary = document.createElement("summary");
      summary.textContent = "Why can’t I run this example here?";
      const explanation = document.createElement("div");
      explanation.textContent = reason;
      details.append(summary, explanation);
      pre.after(details);
    }
  }
}
