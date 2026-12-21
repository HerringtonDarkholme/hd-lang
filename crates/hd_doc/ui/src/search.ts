// Global API search (HD_DOC.md I3). The header button opens a dialog over
// the symbol table. Results show name, kind and owning path; the selected
// result's declaration and summary show in a pane beside the list (below it
// on a narrow screen), so moving the selection never moves a row (owner,
// 2026-12-21). One highlight slides between rows. Arrow keys move the
// selection, Enter opens it, Escape closes and returns focus.

import { groupOf, resolve, searchIndex, symbols, type Sym } from "./data.ts";
import { kindIcon } from "./icons.ts";
import { closePreview, previewCard } from "./preview.ts";
import { candidate, matches, parseQuery } from "./query.ts";

const LIMIT = 60;

let dialog: HTMLDialogElement | undefined;
let returnFocus: Element | null = null;

/** Exact names first, then prefixes, then the rest; source order within each. */
function rank(spelling: string, lower: string, sym: Sym): number {
  const name = sym.q.slice(sym.q.lastIndexOf(".") + 1);
  if (name === spelling) {
    return 0;
  }
  const folded = name.toLowerCase();
  if (folded === lower) {
    return 1;
  }
  return folded.startsWith(lower) ? 2 : 3;
}

// A local file cannot always fetch the index. Preserve page search from
// the static links, even offline and with no metadata.
function pageSymbols(): Record<string, Sym> {
  const table: Record<string, Sym> = Object.create(null);
  for (const row of document.querySelectorAll<HTMLElement>(
    "article[data-name],a.symbol,.side a.module",
  )) {
    const method = row.tagName === "ARTICLE";
    const qualified = method ? row.id : (row.dataset.name ?? row.textContent ?? "");
    const url =
      row instanceof HTMLAnchorElement ? row.href : new URL("#" + row.id, location.href).href;
    const kind = row.classList.contains("module") ? "module" : "item";
    table[qualified] = {
      q: qualified,
      u: url,
      k: method ? "method" : kind,
    };
  }
  return table;
}
function build(): HTMLDialogElement {
  const box = document.createElement("dialog");
  box.id = "search";
  box.setAttribute("aria-label", "Search the API");
  const row = document.createElement("div");
  row.className = "bar";
  const input = document.createElement("input");
  input.type = "text";
  input.placeholder = "Search declarations and methods";
  input.setAttribute("aria-label", "API search");
  input.setAttribute("role", "combobox");
  input.setAttribute("aria-controls", "results");
  input.setAttribute("aria-expanded", "true");
  input.autocomplete = "off";
  input.spellcheck = false;
  const close = document.createElement("button");
  close.type = "button";
  close.textContent = "Esc";
  close.addEventListener("click", () => box.close());
  row.append(input, close);
  const list = document.createElement("div");
  list.id = "results";
  list.setAttribute("role", "listbox");
  const peek = document.createElement("div");
  peek.className = "peek";
  const body = document.createElement("div");
  body.className = "body";
  body.append(list, peek);
  const marker = document.createElement("div");
  marker.className = "marker";
  marker.setAttribute("aria-hidden", "true");
  const foot = document.createElement("footer");
  foot.textContent = "↑ ↓ Navigate · Enter Open · Esc Close";
  const status = document.createElement("span");
  status.setAttribute("role", "status");
  box.append(row, body, foot, status);

  let shown: Sym[] = [];
  let selected = 0;
  // `slide` moves the highlight from the last row; a new result list places
  // it at once.
  const select = (i: number, scroll: boolean, slide: boolean): void => {
    const hits = list.querySelectorAll<HTMLElement>(".hit");
    const hit = hits[i];
    if (!hit) {
      return;
    }
    selected = i;
    hits.forEach((other, j) => other.setAttribute("aria-selected", String(i === j)));
    marker.classList.toggle("slide", slide);
    marker.style.transform = `translateY(${hit.offsetTop}px)`;
    marker.style.height = `${hit.offsetHeight}px`;
    peek.replaceChildren(previewCard(shown[i]!));
    input.setAttribute("aria-activedescendant", hit.id);
    if (scroll) {
      hit.scrollIntoView({ block: "nearest" });
    }
  };
  let local: Record<string, Sym> | undefined;
  const run = async (): Promise<void> => {
    const data = location.protocol === "file:" ? {} : await symbols();
    const table = Object.keys(data).length ? data : (local ??= pageSymbols());
    const index = location.protocol === "file:" ? undefined : await searchIndex();
    const text = input.value.trim();
    const query = parseQuery(text, index?.letters);
    input.removeAttribute("aria-activedescendant");
    list.replaceChildren();
    peek.replaceChildren();
    if (query.kind === "empty") {
      status.textContent = "";
      shown = [];
      return;
    }
    const spelling = query.kind === "name" ? (query.spelling.split(".").at(-1) ?? "") : "";
    const lower = spelling.toLowerCase();
    shown = Object.values(table)
      .filter(
        (sym) =>
          (query.kind === "impl") === (sym.k === "implementation") &&
          matches(query, candidate(sym)),
      )
      .sort(
        (left, right) =>
          Number(left.dep !== undefined) - Number(right.dep !== undefined) ||
          (query.kind === "name" ? rank(spelling, lower, left) - rank(spelling, lower, right) : 0),
      )
      .slice(0, LIMIT);
    if (!shown.length) {
      const none = document.createElement("p");
      none.className = "none";
      none.textContent =
        query.kind === "incomplete"
          ? "Finish the query to see results."
          : "No matching declarations.";
      status.textContent = none.textContent;
      list.append(none);
      return;
    }
    status.textContent = `Showing ${shown.length} ${shown.length === 1 ? "result" : "results"}.`;
    shown.forEach((sym, i) => {
      const hit = document.createElement(sym.u ? "a" : "div");
      hit.className = "hit";
      hit.id = `result-${i}`;
      hit.setAttribute("role", "option");
      if (hit instanceof HTMLAnchorElement && sym.u) {
        hit.href = resolve(sym.u);
      }
      const name = document.createElement(sym.dep === undefined ? "span" : "s");
      name.textContent = sym.b && sym.k === "implementation" ? sym.b : sym.q;
      const kind = document.createElement("small");
      kind.textContent =
        groupOf(sym) +
        (sym.dep !== undefined ? " · Deprecated" : "") +
        (sym.exp !== undefined ? " · Experimental" : "");
      if (sym.trait) {
        kind.textContent += " · " + sym.trait.split("[")[0];
      }
      // The kind's icon, as the index rows and hover panels show it (owner,
      // 2026-12-21); an empty slot keeps the names aligned.
      const icon = document.createElement("span");
      icon.className = "kind";
      icon.innerHTML = kindIcon(sym.k);
      hit.append(icon, name, kind);
      list.append(hit);
    });
    list.prepend(marker);
    list.scrollTop = 0;
    select(0, false, false);
  };
  input.addEventListener("input", () => void run());
  input.addEventListener("keydown", (event) => {
    if (event.isComposing) {
      return;
    }
    // A search field clears itself on Escape and keeps the dialog open; here
    // Escape always closes.
    if (event.key === "Escape") {
      event.preventDefault();
      box.close();
      return;
    }
    if (!shown.length) {
      return;
    }
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const next = (selected + (event.key === "ArrowDown" ? 1 : -1) + shown.length) % shown.length;
      select(next, true, true);
    } else if (event.key === "Enter") {
      event.preventDefault();
      list.querySelectorAll<HTMLElement>(".hit")[selected]?.click();
    }
  });
  list.addEventListener("pointermove", (event) => {
    const hit = (event.target as Element).closest<HTMLElement>(".hit");
    const i = hit ? Number(hit.id.slice("result-".length)) : -1;
    if (i >= 0 && i !== selected) {
      select(i, false, true);
    }
  });
  list.addEventListener("click", (event) => {
    if ((event.target as Element).closest("a.hit")) {
      box.close();
    }
  });
  box.addEventListener("close", () => {
    (returnFocus as HTMLElement | null)?.focus?.();
    returnFocus = null;
  });
  document.body.append(box);
  return box;
}

export function openSearch(): void {
  closePreview();
  returnFocus = document.activeElement;
  dialog ??= build();
  const input = dialog.querySelector("input")!;
  dialog.showModal();
  input.select();
  if (location.protocol !== "file:") {
    void symbols();
  }
}

/** The header's search button, before the other header tools. */
export function initSearch(tools: HTMLElement): void {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "search";
  button.setAttribute("aria-label", "Search API");
  button.setAttribute("aria-keyshortcuts", "/");
  button.innerHTML =
    '<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" aria-hidden="true"><path d="M17 10a7 7 0 1 0-14 0 7 7 0 1 0 14 0M15 15l6 6"/></svg><span>Search API</span><kbd>/</kbd>';
  button.addEventListener("click", openSearch);
  tools.before(button);
}
