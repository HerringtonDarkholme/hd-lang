// hd doc's interactive layer (DESIGN.md I1-I6), one module per behavior. The
// static page is complete without it. The page's compiler facts come from its
// data file (facts.ts); each behavior finds the elements they mark and does
// nothing when they are absent.

import { initAllCode } from "./allcode.ts";
import { initCopy } from "./copy.ts";
import { hydrate } from "./facts.ts";
import { initFilter } from "./filter.ts";
import { initKeys, openHelp } from "./keys.ts";
import { initNav } from "./nav.ts";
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

// The behaviors of the page being read; a soft navigation runs them again.
function page(): void {
  void hydrate();
  initFilter();
  initCopy();
  initAllCode();
  initOutline();
}

function start(): void {
  headerTools();
  initTree();
  initPreview();
  initKeys();
  page();
  initNav(page);
}

if (document.readyState === "loading") {
  document.addEventListener("DOMContentLoaded", start, { once: true });
} else {
  start();
}
