// Copy on declarations and examples (HD_DOC.md I5). An example copies its
// complete source, including the imports "Show all code" holds, never the
// button text. Feedback is brief and announced.

const COPY =
  '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round" aria-hidden="true"><path d="M9 9h12v12H9zM5 15H3V3h12v2"/></svg>';

function source(pre: HTMLElement): string {
  const full = pre.closest(".example")?.querySelector(".allcode pre code");
  return (full ?? pre.querySelector("code") ?? pre).textContent ?? "";
}

export function initCopy(): void {
  if (!navigator.clipboard) {
    return;
  }
  for (const pre of document.querySelectorAll<HTMLElement>(
    ".reading pre.decl, .reading .example > pre",
  )) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "copy";
    button.setAttribute("aria-label", "Copy code");
    button.innerHTML = COPY;
    button.addEventListener("click", async () => {
      let label = "Copied";
      try {
        await navigator.clipboard.writeText(source(pre));
      } catch {
        label = "Copy failed";
      }
      button.setAttribute("aria-label", label);
      button.dataset.state = label === "Copied" ? "done" : "failed";
      setTimeout(() => {
        button.setAttribute("aria-label", "Copy code");
        delete button.dataset.state;
      }, 1200);
    });
    pre.append(button);
  }
}
