// hd doc's interactive layer (HD_DOC.md I1-I6), one module per behavior. The
// static page is complete without it. Each behavior finds the elements the
// page marks with data attributes and does nothing when they are absent.

import { initCopy } from "./copy.ts";
import { initFilter } from "./filter.ts";
import { initKeys, openHelp } from "./keys.ts";
import { initOutline } from "./outline.ts";
import { initPreview } from "./preview.ts";
import { initSearch } from "./search.ts";
import { initTheme } from "./theme.ts";
import { initTree } from "./tree.ts";

function headerTools(): void {
  const tools = document.querySelector<HTMLElement>("[data-tools]");
  if (!tools) {
    return;
  }
  initTheme(tools);
  const guide = document.createElement("button");
  guide.type = "button";
  guide.id = "guide";
  guide.textContent = "?";
  guide.setAttribute("aria-label", "Keyboard shortcuts");
  guide.setAttribute("aria-keyshortcuts", "?");
  guide.addEventListener("click", openHelp);
  tools.prepend(guide);
  initSearch(tools);
}

function start(): void {
  headerTools();
  initTree();
  initFilter();
  initCopy();
  initPreview();
  initOutline();
  initKeys();
}

if (document.readyState === "loading") {
  document.addEventListener("DOMContentLoaded", start, { once: true });
} else {
  start();
}
