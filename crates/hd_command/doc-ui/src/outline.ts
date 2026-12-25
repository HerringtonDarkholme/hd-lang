// Sticky controls and outline tracking (DESIGN.md I6). The method toolbar
// hides on a downward scroll and returns on an upward one, and never while
// it holds focus. The rail marks the method being read, opens its group and
// closes every other group the reader didn't toggle, including one the page
// opened by default. A deep link opens a collapsed impl block and lands below the
// visible sticky stack.

import { glide, MOVE_MS, still } from "./motion.ts";
import { page } from "./page.ts";

const root = document.documentElement;
// A scroll the page makes itself (a jump, `j`, `k`) is not reading, so it
// leaves the toolbar where it is.
let quietUntil = 0;

function headerBottom(): number {
  return document.querySelector("header")?.getBoundingClientRect().bottom ?? 0;
}

/**
 * The height of the sticky stack above `target` once it is scrolled to the
 * top: the header, the method toolbar when the target follows it, and the
 * impl heading when the target is a method in an impl block. Measured from
 * sizes, not positions, so it does not depend on what is stuck right now.
 */
function stackHeight(target: Element): number {
  let height = document.querySelector("header")?.getBoundingClientRect().height ?? 0;
  const bar = document.querySelector<HTMLElement>("#toolbar");
  if (bar && bar.compareDocumentPosition(target) & Node.DOCUMENT_POSITION_FOLLOWING) {
    height += bar.offsetHeight;
  }
  const head = target.closest(".implBlock")?.querySelector<HTMLElement>(":scope > .grouphead");
  if (head && target.tagName === "ARTICLE") {
    height += head.offsetHeight;
  }
  return height;
}

/**
 * Scrolls `id` into view below the sticky stack, opening what hides it. A
 * jump the reader asks for glides there; landing on a page's deep link and
 * a reader who asked for less motion jump at once.
 */
export function reveal(id: string, motion: "smooth" | "instant" = "smooth"): void {
  // Published module URLs predate item pages. Only follow an actual
  // generated declaration link, preserving the member fragment.
  const [name, member] = id.split(".");
  const row = document.getElementById(name ?? "");
  if (row instanceof HTMLAnchorElement && row.matches(".symbol[data-item]")) {
    const url = new URL(row.href);
    if (member) {
      url.hash = id;
    }
    location.replace(url.href);
    return;
  }
  const target = document.getElementById(id);
  if (!target) {
    return;
  }
  // A filter hiding the target gives way to it (filter.ts listens).
  if (target.closest("[hidden]")) {
    document.dispatchEvent(new CustomEvent(UNHIDE));
  }
  for (
    let details = target.closest("details");
    details;
    details = details.parentElement?.closest("details") ?? null
  ) {
    details.open = true;
  }
  document.querySelector("#toolbar")?.classList.remove("away");
  const top = scrollY + target.getBoundingClientRect().top - stackHeight(target) - 8;
  if (motion === "instant") {
    quietUntil = performance.now() + 150;
    scrollTo({ top, behavior: "instant" });
  } else {
    quietUntil = performance.now() + glide(top) + 150;
  }
}

/** The event `reveal` sends when a filter hides its target. */
export const UNHIDE = "hd:unhide";

/** A method and where its top stands on screen. */
export interface Anchor {
  article: HTMLElement;
  top: number;
}

/**
 * The method being read, for a layout change to keep in place: the first
 * shown method with more than a line below the sticky stack (header,
 * toolbar and impl heading). A method whose top has passed under the stack
 * counts as standing just below it, so a change that shortens it brings
 * its signature back rather than leaving the reader further down.
 */
export function readingAnchor(): Anchor | undefined {
  for (const article of visibleMethods()) {
    const box = article.getBoundingClientRect();
    const line = stackHeight(article);
    if (box.bottom > line + 24) {
      return { article, top: Math.max(box.top, line) };
    }
  }
  return undefined;
}

/** Scrolls so `anchor`'s method stands where it stood, if it is shown. */
export function keepAnchor(anchor: Anchor | undefined): void {
  if (anchor?.article.isConnected && anchor.article.offsetHeight > 0) {
    scrollBy({ top: anchor.article.getBoundingClientRect().top - anchor.top, behavior: "instant" });
  }
}

export function visibleMethods(): HTMLElement[] {
  return [...document.querySelectorAll<HTMLElement>("#bodyMethods article")].filter(
    (article) => article.offsetHeight > 0,
  );
}

let current: HTMLElement | undefined;

/** The method being read: the last one whose top has passed the stack. */
export function currentMethod(): HTMLElement | undefined {
  return current;
}

function initToolbar(): void {
  const bar = document.querySelector<HTMLElement>("#toolbar");
  if (!bar) {
    return;
  }
  let last = scrollY;
  addEventListener(
    "scroll",
    () => {
      const dy = scrollY - last;
      if (Math.abs(dy) <= 3) {
        return;
      }
      last = scrollY;
      if (performance.now() < quietUntil) {
        return;
      }
      if (bar.contains(document.activeElement)) {
        bar.classList.remove("away");
        return;
      }
      const stuck = bar.getBoundingClientRect().top <= headerBottom() + 1;
      // A long jump (a link, a search result) is not reading: keep the row.
      bar.classList.toggle("away", dy > 0 && dy < 125 && stuck);
    },
    { passive: true, signal: page() },
  );
  bar.addEventListener("focusin", () => bar.classList.remove("away"));
}

function initTracking(): void {
  const rail = document.querySelector<HTMLElement>(".rail");
  const body = document.querySelector<HTMLElement>("#bodyMethods");
  if (!rail || !body) {
    return;
  }
  // Groups the script may open and close; a reader's toggle takes one out.
  for (const details of rail.querySelectorAll("details")) {
    details.dataset.auto = "";
    details.querySelector("summary")?.addEventListener("click", () => delete details.dataset.auto);
  }
  let link: HTMLAnchorElement | null = null;
  // One highlight slides from the last current method to the next (owner,
  // 2026-12-21); it follows its link while a group opens or closes.
  const marker = document.createElement("div");
  marker.className = "marker";
  marker.setAttribute("aria-hidden", "true");
  rail.prepend(marker);
  const placeMarker = (slide: boolean): void => {
    const box = link?.getBoundingClientRect();
    const shown = link !== null && box !== undefined && box.height > 0;
    marker.classList.toggle("slide", slide && marker.classList.contains("on"));
    marker.classList.toggle("on", shown);
    if (!shown) {
      return;
    }
    const frame = rail.getBoundingClientRect();
    const top = box.top - frame.top + rail.scrollTop;
    const left = box.left - frame.left - rail.clientLeft;
    marker.style.transform = `translate(${left}px, ${top - rail.clientTop}px)`;
    marker.style.width = `${box.width}px`;
    marker.style.height = `${box.height}px`;
  };
  // While a group opens or closes, the links move under the marker: it
  // follows them frame by frame, then settles when the height ends.
  let following = 0;
  const follow = (): void => {
    const until = performance.now() + MOVE_MS;
    cancelAnimationFrame(following);
    const step = (): void => {
      placeMarker(false);
      following = performance.now() < until ? requestAnimationFrame(step) : 0;
    };
    step();
  };
  rail.addEventListener("transitionend", (event) => {
    if (event.propertyName === "block-size") {
      placeMarker(false);
    }
  });
  addEventListener("resize", () => placeMarker(false));
  const markSection = (line: number): void => {
    const sections = [...body.querySelectorAll<HTMLElement>(".methodgroup:not([hidden])")];
    const section =
      sections.findLast((each) => each.getBoundingClientRect().top < line) ?? sections[0];
    for (const jump of document.querySelectorAll<HTMLAnchorElement>("#jumps a")) {
      jump.classList.toggle("here", jump.hash === `#${section?.id}`);
    }
  };
  const update = (): void => {
    const line = headerBottom() + 140;
    markSection(line);
    current = visibleMethods().findLast((article) => article.getBoundingClientRect().top <= line);
    const next = current
      ? rail.querySelector<HTMLAnchorElement>(`a[href="#${CSS.escape(current.id)}"]`)
      : null;
    if (next === link) {
      return;
    }
    link?.classList.remove("current");
    link = next;
    if (!link) {
      placeMarker(false);
      return;
    }
    link.classList.add("current");
    // Only the reader's group stays open: one the page opened by default
    // closes like one the script opened, and a reader's own toggle stays.
    const group = link.closest("details");
    let moved = false;
    for (const other of rail.querySelectorAll<HTMLDetailsElement>("details[data-auto][open]")) {
      if (other !== group) {
        other.open = false;
        moved = true;
      }
    }
    if (group && "auto" in group.dataset && !group.open) {
      group.open = true;
      moved = true;
    }
    const top = link.offsetTop - rail.offsetTop;
    if (top < rail.scrollTop || top > rail.scrollTop + rail.clientHeight - 32) {
      rail.scrollTop = Math.max(0, top - 120);
    }
    if (moved && !still.matches) {
      follow();
    } else {
      placeMarker(true);
    }
  };
  let frame = 0;
  addEventListener(
    "scroll",
    () => {
      frame ||= requestAnimationFrame(() => {
        frame = 0;
        update();
      });
    },
    { passive: true, signal: page() },
  );
  update();
}

/**
 * The fragment a plain primary click follows within this document, from a
 * rail jump or a search result's full URL, when it names an element.
 */
function inPageHash(event: MouseEvent): string | undefined {
  if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
    return undefined;
  }
  const link = (event.target as Element).closest?.<HTMLAnchorElement>("a[href]");
  const url = link ? new URL(link.href) : undefined;
  const here =
    url?.origin === location.origin &&
    url.pathname === location.pathname &&
    url.search === location.search;
  return here && url.hash && document.getElementById(decodeURIComponent(url.hash.slice(1)))
    ? url.hash
    : undefined;
}

export function initOutline(): void {
  initToolbar();
  initTracking();
  if (location.hash.length > 1) {
    requestAnimationFrame(() => reveal(decodeURIComponent(location.hash.slice(1)), "instant"));
  }
  // Several clicks can precede delivery of their hashchanges. Count only
  // transitions we handled on this page, so Back and Forward still reveal.
  // cost: one entry per distinct outstanding URL pair, removed on delivery.
  const pending = new Map<string, number>();
  const transition = (from: string, to: string) => from + "\n" + to;
  addEventListener(
    "hashchange",
    (event) => {
      const key = transition(event.oldURL, event.newURL);
      const count = pending.get(key);
      if (count) {
        if (count === 1) {
          pending.delete(key);
        } else {
          pending.set(key, count - 1);
        }
      } else if (event.newURL === location.href) {
        reveal(decodeURIComponent(location.hash.slice(1)));
      }
    },
    { signal: page() },
  );
  // Preserve native history and :target. Undo the browser jump before
  // paint and reveal now, before later input can hide the destination.
  document.addEventListener(
    "click",
    (event) => {
      const hash = inPageHash(event);
      if (hash === undefined) {
        return;
      }
      const id = decodeURIComponent(hash.slice(1));
      event.preventDefault();
      const target = document.getElementById(id)!;
      const content = target.tagName !== "MAIN" && target.closest("main") !== null;
      if (hash !== location.hash) {
        const top = scrollY;
        const from = location.href;
        location.hash = hash;
        const key = transition(from, location.href);
        pending.set(key, (pending.get(key) ?? 0) + 1);
        scrollTo({ top, behavior: "instant" });
      }
      // Drawer links use :target alone. A repeated method link still
      // reveals its destination even though no hashchange will fire.
      if (content) {
        reveal(id);
      }
    },
    { signal: page() },
  );
  root.classList.add("js");
}
