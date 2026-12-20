// Soft navigation (owner, 2026-12-20): following a link to another page of
// the documentation swaps the reading area and keeps the header, the module
// tree and its scroll position. The page arrives as the same static HTML a
// full load reads, so nothing renders twice. A file:// page, a failed fetch
// or a page without #main falls back to an ordinary load.

import { resetPage, rootUrl } from "./data.ts";
import { nextPage } from "./page.ts";

const parser = new DOMParser();
const still = matchMedia("(prefers-reduced-motion: reduce)");
let shown = location.pathname;

// Links outside #main stay in the document across pages of other depths,
// so they keep the URL they resolved to on the first page.
function absolute(scope: ParentNode): void {
  for (const link of scope.querySelectorAll<HTMLAnchorElement>("a[href]")) {
    if (!link.getAttribute("href")?.startsWith("#")) {
      link.setAttribute("href", link.href);
    }
  }
}

function target(event: MouseEvent): URL | undefined {
  if (
    event.defaultPrevented ||
    event.button !== 0 ||
    event.metaKey ||
    event.ctrlKey ||
    event.shiftKey ||
    event.altKey
  ) {
    return undefined;
  }
  const link = (event.target as Element).closest?.<HTMLAnchorElement>("a[href]");
  if (!link || link.target || link.hasAttribute("download")) {
    return undefined;
  }
  const url = new URL(link.href);
  const inside = url.origin === location.origin && url.pathname.startsWith(rootUrl.pathname);
  if (!inside || !/(\.html|\/)$/.test(url.pathname) || url.pathname === location.pathname) {
    return undefined;
  }
  return url;
}

// The module tree marks the page's module as the fetched page does.
function markActive(next: Document, url: URL): void {
  const side = document.getElementById("side");
  const marked = next.querySelector<HTMLAnchorElement>("#side a.active");
  if (!side || !marked) {
    return;
  }
  const href = new URL(marked.getAttribute("href") ?? "", url).href;
  for (const link of side.querySelectorAll<HTMLAnchorElement>("a")) {
    const here = link.href === href;
    link.classList.toggle("active", here);
    if (here) {
      link.setAttribute("aria-current", "page");
      for (let up = link.parentElement; up && up !== side; up = up.parentElement) {
        if (up instanceof HTMLDetailsElement) {
          up.open = true;
        }
      }
    } else {
      link.removeAttribute("aria-current");
    }
  }
}

async function go(url: URL, push: boolean, top: number, start: () => void): Promise<void> {
  let next: Document;
  try {
    const response = await fetch(url);
    if (!response.ok) {
      throw new Error(String(response.status));
    }
    next = parser.parseFromString(await response.text(), "text/html");
  } catch {
    location.assign(url);
    return;
  }
  const main = next.getElementById("main");
  const old = document.getElementById("main");
  if (!main || !old) {
    location.assign(url);
    return;
  }
  if (push) {
    history.replaceState({ top: scrollY }, "");
    history.pushState({ top: 0 }, "", url);
  }
  shown = url.pathname;
  const swap = (): void => {
    nextPage();
    resetPage();
    document.title = next.title;
    old.replaceWith(document.adoptNode(main));
    const up = document.getElementById("up");
    const nextUp = next.getElementById("up");
    if (up && nextUp) {
      up.innerHTML = nextUp.innerHTML;
      absolute(up);
    }
    markActive(next, url);
    start();
    if (!url.hash) {
      scrollTo({ top, behavior: "instant" });
    }
  };
  if (document.startViewTransition && !still.matches) {
    document.startViewTransition(swap);
  } else {
    swap();
  }
}

/** `start` runs the page's behaviors again after each swap. */
export function initNav(start: () => void): void {
  if (location.protocol === "file:") {
    return;
  }
  for (const part of document.querySelectorAll("header, #side")) {
    absolute(part);
  }
  history.scrollRestoration = "manual";
  document.addEventListener("click", (event) => {
    const url = target(event);
    if (url) {
      event.preventDefault();
      void go(url, true, 0, start);
    }
  });
  // A hash change within the page also pops; only a page change loads.
  addEventListener("popstate", (event) => {
    if (location.pathname !== shown) {
      const top = (event.state as { top?: number } | null)?.top ?? 0;
      void go(new URL(location.href), false, top, start);
    }
  });
}
