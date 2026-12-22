// The one preview component (DESIGN.md I1). Linked symbols, index rows, rail
// entries, generic parameters and search results all render through
// `previewCard`. The floating panel opens after a 300 ms pointer dwell on a
// name, or on keyboard focus, stays open while the pointer or focus moves into
// it, and closes on Escape, scroll, focus departure or pointer exit. A link
// still navigates on click; touch input gets no panel.

import { clearLights, describeGeneric, describeLocal, lightUp } from "./bind.ts";
import { fragment, highlighted, resolve, symbol, type Sym } from "./data.ts";
import { kindIcon } from "./icons.ts";

const DWELL_MS = 300;
const FOCUS_MS = 50;
const GRACE_MS = 160;
const TRIGGER = "[data-sym], [data-bind]";

/**
 * The declaration's header: from its first line that is not a decorator
 * through the line that opens its body, without the `:`. Fields, variants and
 * members stay on the declaration's page (owner, 2026-12-20).
 */
function header(sym: Sym): [string, [number, number, string][]] {
  const text = sym.d ?? "";
  let lo = 0;
  while (text.startsWith("@", lo) && text.includes("\n", lo)) {
    lo = text.indexOf("\n", lo) + 1;
  }
  let hi = text.length;
  for (let at = lo; at < text.length;) {
    const end = text.includes("\n", at) ? text.indexOf("\n", at) : text.length;
    if (text.slice(at, end).trimEnd().endsWith(":")) {
      hi = text.lastIndexOf(":", end);
      break;
    }
    at = end + 1;
  }
  const runs = (sym.h ?? [])
    .filter(([from, to]) => to > lo && from < hi)
    .map(([from, to, cls]): [number, number, string] => [
      Math.max(from, lo) - lo,
      Math.min(to, hi) - lo,
      cls,
    ]);
  return [text.slice(lo, hi), runs];
}

/** Lifecycle messages share the summary's HTML and link base. */
function notices(card: HTMLElement, sym: Sym): void {
  for (const [title, message] of [
    ["Deprecated", sym.dep],
    ["Experimental", sym.exp],
  ] as const) {
    if (message === undefined) {
      continue;
    }
    const row = document.createElement("p");
    row.className = "notice";
    const label = document.createElement("b");
    label.textContent = title;
    row.append(label);
    if (message) {
      row.append(" ", fragment(message));
    }
    card.append(row);
  }
}

/**
 * The preview body. A hover panel shows the kind's icon, the declaration's
 * header and the summary on one line; the trigger is already a link to the
 * declaration (owner, 2026-12-21). A search result's pane shows the
 * declaration, its notices and the summary; the row beside it names the item.
 */
export function previewCard(sym: Sym, full = true): HTMLElement {
  const card = document.createElement("div");
  card.className = full ? "preview" : "preview compact";
  if (!full) {
    if (sym.d) {
      const head = document.createElement("div");
      head.className = "head";
      head.insertAdjacentHTML("beforeend", kindIcon(sym.k));
      head.lastElementChild?.setAttribute("aria-label", sym.k);
      const [text, runs] = header(sym);
      const pre = document.createElement("pre");
      const code = document.createElement("code");
      code.append(highlighted(text, runs));
      pre.append(code);
      head.append(pre);
      card.append(head);
    }
    notices(card, sym);
    if (sym.s) {
      const summary = document.createElement("div");
      summary.className = "summary";
      summary.append(fragment(sym.s.startsWith("<p>") ? sym.s : `<p>${sym.s}</p>`));
      card.append(summary);
    }
    return card;
  }
  // The full card sits beside the search row that names the item and its
  // kind, so it starts at the declaration (owner, 2026-12-21).
  if (sym.d) {
    const pre = document.createElement("pre");
    const code = document.createElement("code");
    code.append(highlighted(sym.d, sym.h));
    pre.append(code);
    card.append(pre);
  }
  notices(card, sym);
  if (sym.s) {
    const summary = document.createElement("div");
    summary.className = "summary";
    summary.append(fragment(sym.s.startsWith("<p>") ? sym.s : `<p>${sym.s}</p>`));
    card.append(summary);
  }
  return card;
}

let tip: HTMLElement | undefined;
let anchor: HTMLElement | null = null;
let openTimer: number | undefined;
let closeTimer: number | undefined;
// Where the pointer is over the open or opening trigger; null when the
// keyboard opened it.
let pointer: { x: number; y: number } | null = null;
let following = 0;

function panel(): HTMLElement {
  if (!tip) {
    tip = document.createElement("div");
    tip.id = "tip";
    tip.setAttribute("role", "tooltip");
    tip.hidden = true;
    tip.addEventListener("pointerenter", () => clearTimeout(closeTimer));
    tip.addEventListener("pointerleave", () => scheduleClose());
    tip.addEventListener("focusout", (event) => {
      if (!tip?.contains(event.relatedTarget as Node | null) && event.relatedTarget !== anchor) {
        scheduleClose();
      }
    });
    document.body.append(tip);
  }
  return tip;
}

export function closePreview(): boolean {
  clearTimeout(openTimer);
  clearTimeout(closeTimer);
  clearLights();
  const wasOpen = tip !== undefined && !tip.hidden;
  // The panel keeps its content while it fades out; the next open replaces it.
  if (tip) {
    tip.hidden = true;
  }
  anchor?.removeAttribute("aria-describedby");
  anchor = null;
  return wasOpen;
}

function scheduleClose(): void {
  clearTimeout(closeTimer);
  closeTimer = window.setTimeout(closePreview, GRACE_MS);
}

/**
 * Below the trigger's line when it fits, else above; always inside the
 * viewport. Opened by the pointer, it starts at the pointer and sits under
 * the line the pointer is on, so it follows the pointer along a wide row
 * or a wrapped name (owner, 2026-12-21); opened by the keyboard, it starts
 * at the trigger.
 */
function place(trigger: HTMLElement, box: HTMLElement): void {
  const at = pointer;
  const lines = at ? [...trigger.getClientRects()] : [];
  const rect =
    lines.find((line) => at!.y >= line.top - 1 && at!.y <= line.bottom + 1) ??
    trigger.getBoundingClientRect();
  const height = box.offsetHeight;
  const from = at ? at.x - 16 : rect.left;
  const left = Math.max(10, Math.min(innerWidth - box.offsetWidth - 12, from));
  const below = rect.bottom + 7;
  const top = below + height < innerHeight - 6 ? below : rect.top - height - 7;
  box.style.left = `${Math.round(left)}px`;
  box.style.top = `${Math.round(Math.max(6, top))}px`;
}

async function describe(trigger: HTMLElement): Promise<Sym | undefined> {
  if (trigger.dataset.bind) {
    lightUp(trigger);
    // A local shows its type and borrow source when the compiler gave them;
    // a lifetime or an unbounded generic has no facts beyond its occurrences.
    return describeLocal(trigger) ?? describeGeneric(trigger);
  }
  const found = await symbol(trigger.dataset.sym ?? "");
  if (
    trigger instanceof HTMLAnchorElement &&
    trigger.matches(".symbol, .rail a") &&
    (!found?.u || resolve(found.u) !== trigger.href)
  ) {
    return undefined;
  }
  return found;
}

async function open(trigger: HTMLElement): Promise<void> {
  const sym = await describe(trigger);
  // A preview must add facts the trigger does not show (DESIGN.md S5): a
  // record with neither a declaration nor a summary would repeat the name.
  if (
    !sym ||
    !(sym.d || sym.s || sym.dep !== undefined || sym.exp !== undefined) ||
    !trigger.isConnected ||
    anchor !== trigger
  ) {
    return;
  }
  const box = panel();
  box.replaceChildren(previewCard(sym, false));
  box.hidden = false;
  trigger.setAttribute("aria-describedby", box.id);
  place(trigger, box);
}

// The part of a trigger the pointer opens it from: an index row's name, not
// the summary beside it (owner, 2026-12-20); any other trigger whole.
function region(trigger: HTMLElement): HTMLElement {
  return (
    (trigger.matches("a.symbol") && trigger.querySelector<HTMLElement>(":scope > span")) || trigger
  );
}

function triggerOf(target: EventTarget | null, pointer = false): HTMLElement | null {
  if (!(target instanceof Element) || tip?.contains(target) || target.closest(".preview")) {
    return null;
  }
  const trigger = target.closest<HTMLElement>(TRIGGER);
  return trigger && pointer && !region(trigger).contains(target) ? null : trigger;
}

function start(trigger: HTMLElement, delay: number): void {
  if (trigger === anchor) {
    clearTimeout(closeTimer);
    return;
  }
  closePreview();
  anchor = trigger;
  openTimer = window.setTimeout(() => void open(trigger), delay);
}

export function initPreview(): void {
  document.addEventListener("pointerover", (event) => {
    const trigger = triggerOf(event.target, true);
    if (trigger && event.pointerType !== "touch") {
      pointer = { x: event.clientX, y: event.clientY };
      start(trigger, DWELL_MS);
    }
  });
  // The panel follows the pointer while it moves over its trigger, once a
  // frame; past the trigger it stays, so the pointer can reach it.
  document.addEventListener(
    "pointermove",
    (event) => {
      if (
        !anchor ||
        event.pointerType === "touch" ||
        !region(anchor).contains(event.target as Node)
      ) {
        return;
      }
      pointer = { x: event.clientX, y: event.clientY };
      following ||= requestAnimationFrame(() => {
        following = 0;
        if (anchor && tip && !tip.hidden) {
          place(anchor, tip);
        }
      });
    },
    { passive: true },
  );
  document.addEventListener("pointerout", (event) => {
    const trigger = triggerOf(event.target, true);
    if (
      !trigger ||
      region(trigger).contains(event.relatedTarget as Node | null) ||
      tip?.contains(event.relatedTarget as Node | null)
    ) {
      return;
    }
    clearTimeout(openTimer);
    scheduleClose();
  });
  document.addEventListener("focusin", (event) => {
    const trigger = triggerOf(event.target);
    if (trigger) {
      if (trigger !== anchor) {
        pointer = null;
      }
      start(trigger, FOCUS_MS);
    }
  });
  document.addEventListener("focusout", (event) => {
    const trigger = triggerOf(event.target);
    if (trigger && !tip?.contains(event.relatedTarget as Node | null)) {
      scheduleClose();
    }
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && tip && !tip.hidden) {
      event.preventDefault();
      if (tip.contains(document.activeElement)) {
        anchor?.focus({ preventScroll: true });
      }
      closePreview();
    } else if (
      event.key === "Tab" &&
      !event.shiftKey &&
      anchor &&
      anchor === document.activeElement &&
      tip &&
      !tip.hidden
    ) {
      const link = tip.querySelector<HTMLAnchorElement>("a[href]");
      if (link) {
        event.preventDefault();
        link.focus();
      }
    }
  });
  // Scrolling moves the trigger away from an open panel, so it closes. A
  // pending open survives: focusing an off-screen token scrolls it into view
  // first. A pointer that leaves its trigger cancels through pointerout.
  addEventListener(
    "scroll",
    () => {
      if (tip && !tip.hidden) {
        closePreview();
      }
    },
    { passive: true },
  );
}
