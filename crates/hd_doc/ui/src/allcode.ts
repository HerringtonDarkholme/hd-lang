// Show all code (HD_DOC.md S7). The static page has a labelled checkbox under
// the example, and CSS shows the omitted lines while it is checked. Here it
// becomes an icon in the block's tools, and the reveal moves: the box grows,
// the code on screen slides to its new place and the omitted lines fade in
// (owner, 2026-12-20). Hiding runs the same steps backwards.

// Unfold (arrows apart) while closed, fold (arrows together) while open.
const ICONS =
  '<svg class="unfold" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M7 9l5-5 5 5M7 15l5 5 5-5"/></svg>' +
  '<svg class="fold" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M7 4l5 5 5-5M7 20l5-5 5 5"/></svg>';

const EASE = "cubic-bezier(0.2, 0, 0, 1)";

// The first character of code on screen, whose move the reveal follows.
function anchor(code: HTMLElement): Range | undefined {
  const walk = document.createTreeWalker(code, NodeFilter.SHOW_TEXT);
  for (let node = walk.nextNode(); node; node = walk.nextNode()) {
    const at = node.textContent?.search(/\S/) ?? -1;
    if (at >= 0 && !node.parentElement?.closest(".omitted")) {
      const range = document.createRange();
      range.setStart(node, at);
      range.setEnd(node, at + 1);
      return range;
    }
  }
  return undefined;
}

function measure(pre: HTMLElement, code: HTMLElement): { height: number; top: number } {
  const box = pre.getBoundingClientRect();
  return { height: box.height, top: (anchor(code)?.getBoundingClientRect().top ?? 0) - box.top };
}

// Set the toggle to `open`, animating from the current layout to the new one.
// cost: two layouts and three short animations, all on this one block.
function reveal(pre: HTMLElement, code: HTMLElement, input: HTMLInputElement, open: boolean): void {
  const omitted = [...code.querySelectorAll<HTMLElement>(".omitted")];
  const before = measure(pre, code);
  input.checked = open;
  const after = measure(pre, code);
  const timing = { duration: 280, easing: EASE };
  pre.style.overflow = "hidden";
  const grow = pre.animate(
    [{ height: `${before.height}px` }, { height: `${after.height}px` }],
    timing,
  );
  code.animate(
    [{ transform: `translateY(${before.top - after.top}px)` }, { transform: "none" }],
    timing,
  );
  if (open) {
    for (const part of omitted) {
      part.animate([{ opacity: 0 }, { opacity: 1 }], { ...timing, delay: 80, fill: "backwards" });
    }
  }
  grow.finished.then(
    () => pre.style.removeProperty("overflow"),
    () => pre.style.removeProperty("overflow"),
  );
}

export function initAllCode(): void {
  const still = matchMedia("(prefers-reduced-motion: reduce)");
  for (const label of document.querySelectorAll<HTMLLabelElement>(".reading .example > .allcode")) {
    const pre = label.parentElement?.querySelector<HTMLElement>(":scope > pre");
    const code = pre?.querySelector<HTMLElement>(":scope > code");
    const tools = pre?.querySelector<HTMLElement>(":scope > .tools");
    const input = label.querySelector("input");
    if (!pre || !code || !tools || !input) {
      continue;
    }
    // The text stays as the checkbox's name; the icon shows in its place.
    const text = Array.from(label.childNodes).find(
      (node) => node.nodeType === Node.TEXT_NODE && node.textContent?.trim(),
    );
    if (text) {
      const name = document.createElement("span");
      name.className = "name";
      name.textContent = text.textContent?.trim() ?? "";
      text.replaceWith(name);
      label.title = name.textContent;
    }
    label.insertAdjacentHTML("beforeend", ICONS);
    tools.prepend(label);
    input.addEventListener("click", (event) => {
      if (still.matches || typeof pre.animate !== "function") {
        return;
      }
      // Hiding fades the omitted lines out first, then closes the block.
      const open = input.checked;
      event.preventDefault();
      requestAnimationFrame(() => {
        if (open) {
          reveal(pre, code, input, true);
          return;
        }
        const fades = [...code.querySelectorAll<HTMLElement>(".omitted")].map((part) =>
          part.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 120, easing: "ease-out" }),
        );
        Promise.all(fades.map((fade) => fade.finished)).then(
          () => reveal(pre, code, input, false),
          () => reveal(pre, code, input, false),
        );
      });
    });
  }
}
