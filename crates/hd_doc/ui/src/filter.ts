// Local filtering (HD_DOC.md I3) and method density (I4). A filter goes where
// the page marks `data-filter`: the method toolbar, a module's kind links or
// the package's module heading. Method pages use the shared query parser,
// so name, type and `fn!` queries work there as in search; index pages
// filter rows by text. Either way the authored documentation stays, empty
// groups hide, and counts, section links and the rail follow. Clearing
// restores the full listing in source order.

import { MOVE, moving } from "./motion.ts";
import { keepAnchor, readingAnchor, UNHIDE, type Anchor } from "./outline.ts";
import { page } from "./page.ts";
import { pageMethods, searchIndex, type Sym } from "./data.ts";
import { candidate, matches, parseQuery, type Candidate } from "./query.ts";

const FILTER_ICON =
  '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" aria-hidden="true"><path d="M3 6h18M6 12h12M9 18h6"/></svg>';

const icon = (path: string): string =>
  `<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${path}"/></svg>`;
const LIST_ICON = icon("M3 5h18M3 12h18M3 19h18");
const CODE_ICON = icon("M7 6l-6 6 6 6m10-12 6 6-6 6M14 3l-4 18");

let input: HTMLInputElement | undefined;
let returnFocus: HTMLElement | null = null;

/** Focuses the page's filter, remembering where focus was. */
export function focusFilter(from: Element | null): boolean {
  if (!input) {
    return false;
  }
  returnFocus = from instanceof HTMLElement ? from : null;
  input.focus();
  input.select();
  return true;
}

/** Shows `count`, or the authored total again when `count` is null. */
function setCount(el: Element | null | undefined, count: number | null): void {
  if (!el) {
    return;
  }
  const box = el as HTMLElement;
  box.dataset.total ??= box.textContent ?? "";
  box.textContent = count === null ? box.dataset.total : String(count);
}

/** Every link to section or group `id`, with its count, kept in step. */
function syncLinks(id: string, count: number | null, visible: boolean): void {
  for (const link of document.querySelectorAll<HTMLAnchorElement>(`a[href="#${CSS.escape(id)}"]`)) {
    if (link.closest("#jumps, .jump")) {
      link.hidden = !visible;
      setCount(link.querySelector("small"), count);
    } else if (link.closest(".rail")) {
      link.hidden = !visible;
    }
  }
}

/** Matching rows per rail group, so each group shows its own count. */
class GroupCounts {
  readonly #counts = new Map<HTMLDetailsElement, number>();

  readonly #links = new Map<string, HTMLAnchorElement>();

  constructor() {
    for (const group of document.querySelectorAll<HTMLDetailsElement>(".rail details")) {
      // Marker implementations can have a heading but no method rows.
      if (!group.querySelector(":scope > a")) {
        this.#counts.set(group, 0);
      }
      for (const link of group.querySelectorAll<HTMLAnchorElement>(":scope > a[href]")) {
        this.#links.set(link.getAttribute("href")!, link);
      }
    }
  }

  add(href: string, keep: boolean): void {
    const link = this.#links.get(href);
    if (link) {
      link.hidden = !keep;
      const group = link.closest("details");
      if (group) {
        this.#counts.set(group, (this.#counts.get(group) ?? 0) + Number(keep));
      }
    }
  }

  apply(active: boolean): void {
    for (const [group, count] of this.#counts) {
      group.hidden = active && count === 0;
      setCount(group.querySelector("summary small"), active ? count : null);
      if (active && count > 0) {
        group.open = true;
      }
    }
  }
}

function methodCandidate(article: HTMLElement, owner: string, sym?: Sym): Candidate {
  if (sym) {
    return candidate(sym);
  }
  const name = article.dataset.name ?? "";
  return { name, qualified: owner + "." + name };
}

function filterMethods(
  body: HTMLElement,
  query: ReturnType<typeof parseQuery>,
  methods?: Map<string, Sym>,
): number {
  const active = query.kind !== "empty";
  const owner = body.dataset.owner ?? "";

  const groups = new GroupCounts();
  let total = 0;
  for (const section of body.querySelectorAll<HTMLElement>(".methodgroup")) {
    let shown = 0;
    for (const article of section.querySelectorAll<HTMLElement>("article[data-name]")) {
      const keep = matches(query, methodCandidate(article, owner, methods?.get(article.id)));
      article.hidden = !keep;
      shown += Number(keep);
      groups.add("#" + article.id, keep);
    }
    for (const block of section.querySelectorAll<HTMLElement>(".implBlock")) {
      block.hidden = active && !block.querySelector("article[data-name]:not([hidden])");
    }
    section.hidden = active && shown === 0;
    setCount(section.querySelector(":scope > h2 > small"), active ? shown : null);
    syncLinks(section.id, active ? shown : null, !section.hidden);
    total += shown;
  }
  groups.apply(active);
  return total;
}

function filterIndex(root: HTMLElement, text: string): number {
  const needle = text.trim().toLowerCase();
  const active = needle !== "";
  const groups = new GroupCounts();
  let total = 0;
  for (const section of root.querySelectorAll<HTMLElement>(".directory")) {
    let shown = 0;
    for (const row of section.querySelectorAll<HTMLElement>(".symbol[data-name]")) {
      const keep = !active || (row.textContent ?? "").toLowerCase().includes(needle);
      row.hidden = !keep;
      shown += Number(keep);
      groups.add(row.getAttribute("href") ?? "", keep);
    }
    // The section that holds the filter stays, so the filter does too.
    section.hidden = active && shown === 0 && !section.contains(input ?? null);
    setCount(section.querySelector("h2 > small"), active ? shown : null);
    syncLinks(section.id, active ? shown : null, !section.hidden);
    total += shown;
  }
  groups.apply(active);
  return total;
}

/** Whether a method query needs the page's resolved signatures. */
function needsIndex(query: ReturnType<typeof parseQuery>): boolean {
  return (
    query.kind === "type" ||
    query.kind === "impl" ||
    (query.kind === "name" && (query.suspending || query.text.includes(".")))
  );
}

function densityButton(body: HTMLElement): HTMLButtonElement {
  const button = document.createElement("button");
  button.type = "button";
  button.id = "density";
  // An icon beside the filter, named by its tooltip (owner, 2026-12-21).
  button.setAttribute("aria-label", "Signatures only");
  button.title = "Signatures only";
  const render = (): void => {
    const compact = body.classList.contains("compact");
    button.setAttribute("aria-pressed", String(compact));
    button.innerHTML = compact ? CODE_ICON : LIST_ICON;
  };
  let moves: Animation[] = [];
  button.addEventListener("click", () => {
    for (const move of moves) {
      move.finish();
    }
    // Keep the method being read at the same place on screen. The anchor
    // below does it; the browser's own scroll anchoring would chase a node
    // inside a method that changes, from the first layout on.
    const root = document.documentElement;
    root.style.overflowAnchor = "none";
    const line = document.querySelector("#toolbar")?.getBoundingClientRect().bottom ?? 0;
    const shown = [...body.querySelectorAll<HTMLElement>("article:not([hidden])")];
    const anchor = readingAnchor();
    // Only the methods on screen move (owner, 2026-12-21); the rest switch.
    // They start at the anchor: one above it that changed height would move it.
    const first = anchor ? shown.indexOf(anchor.article) : 0;
    const seen = shown.slice(Math.max(first, 0)).filter((article) => {
      const box = article.getBoundingClientRect();
      return box.bottom > line && box.top < innerHeight;
    });
    const from = seen.map((article) => article.getBoundingClientRect().height);
    const compact = body.classList.toggle("compact");
    render();
    const to = seen.map((article) => article.getBoundingClientRect().height);
    // Leaving prose stays rendered while its method closes over it.
    for (const article of compact ? seen : []) {
      article.classList.add("leaving");
    }
    keepAnchor(anchor);
    if (!moving(body)) {
      for (const article of seen) {
        article.classList.remove("leaving");
      }
      root.style.removeProperty("overflow-anchor");
      return;
    }
    moves = seen.flatMap((article, i) => {
      const height = (px: number) => ({
        height: `${px}px`,
        boxSizing: "border-box",
        overflow: "hidden",
      });
      const prose = [{ opacity: compact ? 1 : 0 }, { opacity: compact ? 0 : 1 }];
      return [
        article.animate([height(from[i]!), height(to[i]!)], MOVE),
        ...[...article.children]
          .filter((child) => !child.classList.contains("signature"))
          .map((child) => child.animate(prose, MOVE)),
      ];
    });
    void Promise.allSettled(moves.map((move) => move.finished)).then(() => {
      for (const article of seen) {
        article.classList.remove("leaving");
      }
      root.style.removeProperty("overflow-anchor");
    });
  });
  render();
  return button;
}

export function initFilter(): void {
  const slot = document.querySelector<HTMLElement>("[data-filter]");
  if (!slot) {
    return;
  }
  const what = slot.dataset.filter ?? "entries";
  const body = document.querySelector<HTMLElement>("#bodyMethods");
  const reading = slot.closest<HTMLElement>(".reading");
  if (!reading) {
    return;
  }
  const field = document.createElement("label");
  field.className = "filter";
  field.innerHTML = FILTER_ICON;
  input = document.createElement("input");
  input.type = "search";
  input.placeholder = `Filter ${what}`;
  input.setAttribute("aria-label", `Filter ${what}`);
  input.setAttribute("aria-keyshortcuts", ".");
  input.autocomplete = "off";
  input.spellcheck = false;
  const hint = document.createElement("kbd");
  hint.textContent = ".";
  field.append(input, hint);

  const empty = document.createElement("p");
  empty.className = "note";
  empty.hidden = true;
  empty.setAttribute("role", "status");
  const message = document.createElement("span");
  const clear = document.createElement("button");
  clear.type = "button";
  clear.textContent = "Clear the filter";
  empty.append(message, " ", clear);

  let methods: Map<string, Sym> | undefined;
  let loading = false;
  let letters: string[] = [];
  // Where the reader was when the filter started, and the page's hash then.
  // Clearing the filter returns there, or keeps the match the reader
  // followed in place.
  let home: { anchor: Anchor | undefined; hash: string } | undefined;
  const unfilter = (shown: HTMLElement): void => {
    const back = location.hash === home?.hash ? home.anchor : readingAnchor();
    home = undefined;
    document.documentElement.style.overflowAnchor = "none";
    filterMethods(shown, { kind: "empty" });
    keepAnchor(back);
    document.documentElement.style.removeProperty("overflow-anchor");
    empty.hidden = true;
  };
  // Remembers where a filter started, and returns there when it empties.
  const returned = (shown: HTMLElement, text: string): boolean => {
    if (text.trim()) {
      home ??= { anchor: readingAnchor(), hash: location.hash };
      return false;
    }
    if (!home) {
      return false;
    }
    unfilter(shown);
    return true;
  };
  const run = (): void => {
    const text = input?.value ?? "";
    if (body && returned(body, text)) {
      return;
    }
    const query = parseQuery(text, letters);
    if (body && query.kind === "incomplete") {
      filterMethods(body, { kind: "empty" });
      message.textContent = "Finish the query to filter methods.";
      empty.hidden = false;
      return;
    }
    if (body && !methods && needsIndex(query)) {
      if (loading) {
        return;
      }
      loading = true;
      void Promise.all([pageMethods(), searchIndex()]).then(([resolved, index]) => {
        letters = index?.letters ?? [];
        methods = resolved;
        // Re-read the field in case the user changed it while fetching.
        if (input?.value) {
          run();
        }
      });
      return;
    }
    const shown = body ? filterMethods(body, query, methods) : filterIndex(reading, text);
    empty.hidden = !text.trim() || shown > 0;
    message.textContent = `No ${what} match “${text.trim()}”.`;
  };
  const reset = (): void => {
    if (input) {
      input.value = "";
    }
    run();
  };
  // Every jump to a method goes through `reveal`, which asks a filter hiding
  // it to clear: a followed link, a search result, the same fragment again.
  document.addEventListener(UNHIDE, () => input?.value && reset(), { signal: page() });
  input.addEventListener("input", run);
  input.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && !event.isComposing) {
      event.preventDefault();
      event.stopPropagation();
      reset();
      const back = returnFocus;
      returnFocus = null;
      if (back && back.isConnected) {
        back.focus();
      } else {
        input?.blur();
      }
    }
  });
  clear.addEventListener("click", () => {
    reset();
    input?.focus();
  });

  const tools = document.createElement("div");
  tools.className = "tools";
  if (body && what === "methods") {
    tools.append(densityButton(body));
  }
  tools.append(field);
  slot.append(tools);
  slot.after(empty);
}
