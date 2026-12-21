// Show all code (HD_DOC.md S7). The static page has a labelled checkbox under
// the example, and CSS shows the omitted lines while it is checked. Here it
// becomes an icon in the block's tools, and the change moves line by line
// (owner, 2026-12-21): each omitted line grows from nothing and fades in, so
// the lines below it slide down, and the lines on screen slide sideways as
// their omitted indentation appears. Hiding runs the same steps backwards.

import { MOVE, moving as animates } from "./motion.ts";

// Unfold (arrows apart) while closed, fold (arrows together) while open.
const ICONS =
  '<svg class="unfold" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M7 9l5-5 5 5M7 15l5 5 5-5"/></svg>' +
  '<svg class="fold" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M7 4l5 5 5-5M7 20l5-5 5 5"/></svg>';

/** The left edge of the first character on screen. */
function left(code: HTMLElement): number {
  const walk = document.createTreeWalker(code, NodeFilter.SHOW_TEXT);
  for (let node = walk.nextNode(); node; node = walk.nextNode()) {
    const at = node.textContent?.search(/\S/) ?? -1;
    if (at >= 0 && !node.parentElement?.closest(".omitted")) {
      const range = document.createRange();
      range.setStart(node, at);
      range.setEnd(node, at + 1);
      return range.getBoundingClientRect().left;
    }
  }
  return 0;
}

/**
 * Sets the toggle to `open`, moving each line between its two places. Both
 * layouts are measured before anything paints; the omitted lines stay
 * rendered while they move, and the final state applies at the end.
 * cost: two layouts and one animation per line of this one block.
 */
function reveal(code: HTMLElement, input: HTMLInputElement, open: boolean): Promise<void> {
  const lines = [...code.querySelectorAll<HTMLElement>(".line")];
  const hidden = lines.filter((line) => line.closest(".omitted"));
  const shown = lines.filter((line) => !line.closest(".omitted"));
  input.checked = false;
  const closedLeft = left(code);
  input.checked = true;
  const openLeft = left(code);
  const heights = hidden.map((line) => line.getBoundingClientRect().height);
  // The lines on screen sit `shift` px further left while closed.
  const shift = closedLeft - openLeft;
  const moves: Animation[] = [];
  for (const [index, line] of hidden.entries()) {
    line.style.overflow = "hidden";
    const frames = [
      { height: "0px", opacity: 0 },
      { height: `${heights[index]}px`, opacity: 1 },
    ];
    moves.push(line.animate(open ? frames : frames.reverse(), { ...MOVE, fill: "both" }));
  }
  if (shift !== 0) {
    const frames = [{ transform: `translateX(${shift}px)` }, { transform: "none" }];
    for (const line of shown) {
      moves.push(line.animate(open ? frames : [...frames].reverse(), { ...MOVE, fill: "both" }));
    }
  }
  return Promise.allSettled(moves.map((move) => move.finished)).then(() => {
    input.checked = open;
    for (const move of moves) {
      move.cancel();
    }
    for (const line of hidden) {
      line.style.removeProperty("overflow");
    }
  });
}

export function initAllCode(): void {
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
      const title = (): void => {
        label.title = input.checked ? "Hide setup" : (name.textContent ?? "");
      };
      input.addEventListener("change", title);
      title();
    }
    label.insertAdjacentHTML("beforeend", ICONS);
    tools.prepend(label);
    let moving = false;
    input.addEventListener("click", (event) => {
      if (!animates(pre)) {
        return;
      }
      // The browser has flipped the box; undo that and animate to it.
      const open = input.checked;
      event.preventDefault();
      if (moving) {
        return;
      }
      moving = true;
      requestAnimationFrame(() => {
        void reveal(code, input, open).finally(() => {
          moving = false;
          // The animated click canceled the native change event.
          input.dispatchEvent(new Event("change", { bubbles: true }));
        });
      });
    });
  }
}
