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
