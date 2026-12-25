// Puts the page's compiler facts on its code (#3318). The page itself carries
// none: its data file, `data/<page>.json`, keys each code block by its text
// and lists the block's token spans. A span that names a symbol gets
// `data-sym`, a generic, lifetime or local gets `data-bind`, and a local's
// type and borrow source go on its tokens, for the preview and the
// correlated highlighting to read. Blocks with no facts stay as written.

import { page } from "./page.ts";
import { initRun } from "./copy.ts";
import {
  blockKey,
  pageData,
  type BlockFacts,
  type Binding,
  type TokenFact,
  type PageData,
} from "./data.ts";

/** A binding's key: a generic by its name, so an implementation's bounds apply; a local by its index. */
function bindKey(binding: Binding, index: number): string {
  return binding.k === "local" ? `${binding.n}#${index}` : binding.n;
}

function markBinding(token: HTMLElement, binding: Binding, index: number, start: number): void {
  token.dataset.bind = bindKey(binding, index);
  const declares = binding.d?.[0] === start;
  if (declares) {
    token.tabIndex = 0;
    if (binding.w) {
      token.dataset.bound = binding.w;
    }
  }
  if (binding.k === "local") {
    token.dataset.name = binding.n;
    if (binding.f) {
      sources.set(token, binding.f);
    }
    if (binding.t) {
      token.dataset.type = binding.t;
    }
  }
}

// Store ranges, not a scan of every token per local. Two locals can
// borrow the same place, and only the active binding needs the underline.
const sources = new WeakMap<HTMLElement, [number, number]>();

export function highlightSource(token: HTMLElement, scope: Element): string {
  const range = sources.get(token);
  if (!range) {
    return "";
  }
  const [lo, hi] = range;
  const text = scope.textContent ?? "";
  if (lo < 0 || hi <= lo || hi > text.length) {
    return "";
  }
  for (const part of scope.querySelectorAll<HTMLElement>("[data-source-start]")) {
    const start = Number(part.dataset.sourceStart);
    if (start >= lo && start < hi) {
      part.classList.add("borrowSource");
    }
  }
  return text.slice(lo, hi);
}

/**
 * The highlighter leaves locals and punctuation in ordinary text nodes.
 * Walk the text once, cutting only at compiler boundaries. Source ranges
 * can overlap, so count active ranges and keep both ends as cuts.
 * Cost is linear in UTF-16 units, DOM nodes and facts.
 */
function boundaries(facts: BlockFacts) {
  const cuts = new Map<number, number>();
  function edge(at: number, delta: number): void {
    cuts.set(at, (cuts.get(at) ?? 0) + delta);
  }
  const byStart = new Map<number, TokenFact>();
  for (const fact of facts.t) {
    byStart.set(fact[0], fact);
    edge(fact[0], 0);
    edge(fact[1], 0);
  }
  for (const binding of facts.b ?? []) {
    if (binding.f) {
      edge(binding.f[0], 1);
      edge(binding.f[1], -1);
    }
  }

  return { cuts, byStart };
}

function apply(code: Element, facts: BlockFacts): void {
  const { cuts, byStart } = boundaries(facts);
  const walker = document.createTreeWalker(code, NodeFilter.SHOW_TEXT);
  let node = walker.nextNode();
  let offset = 0;
  let depth = 0;
  let fact: TokenFact | undefined;
  while (node) {
    const next = walker.nextNode();
    const text = node.textContent ?? "";
    const end = offset + text.length;
    const parent = node.parentElement;
    let replacement: DocumentFragment | undefined;
    let copied = 0;
    function tokenFor(start: number, stop: number): HTMLElement {
      if (
        parent &&
        parent !== code &&
        parent.childNodes.length === 1 &&
        start === offset &&
        stop === end
      ) {
        return parent;
      }
      replacement ??= document.createDocumentFragment();
      const token = document.createElement("span");
      token.textContent = text.slice(start - offset, stop - offset);
      replacement.append(text.slice(copied, start - offset), token);
      copied = stop - offset;
      return token;
    }
    function mark(start: number, stop: number): void {
      const token = tokenFor(start, stop);
      if (depth > 0) {
        token.dataset.sourceStart = String(start);
      }
      const what = fact?.[2];
      if (typeof what === "string") {
        token.dataset.sym = what;
        if (start === fact?.[0] && !parent?.closest("a")) {
          token.tabIndex = 0;
        }
      } else if (what !== undefined) {
        const binding = facts.b?.[what];
        if (binding) {
          markBinding(token, binding, what, start);
        }
      }
    }

    for (let start = offset; start < end;) {
      depth += cuts.get(start) ?? 0;
      if (!fact || start >= fact[1]) {
        fact = byStart.get(start);
      }
      let stop = start + 1;
      while (stop < end && !cuts.has(stop)) {
        stop++;
      }
      if (fact || depth > 0) {
        mark(start, stop);
      }
      start = stop;
    }
    if (replacement) {
      replacement.append(text.slice(copied));
      node.parentNode?.replaceChild(replacement, node);
    }
    offset = end;
    node = next;
  }
}

export async function hydrate(): Promise<void> {
  const signal = page();
  const data = await pageData();
  if (!data || signal.aborted) {
    return;
  }
  initRun(data.examples ?? [], signal);
  for (const code of document.querySelectorAll("code")) {
    const facts = data.code[blockKey(code.textContent ?? "")];
    if (facts) {
      apply(code, facts);
    }
  }
  markLinks(data);
}

function markLinks(data: PageData): void {
  // Index rows and the member rail are links already. Verify the
  // destination against the resolved symbol before presenting its facts.
  for (const link of document.querySelectorAll<HTMLAnchorElement>(
    "a.symbol[data-name], .rail a[href^='#']",
  )) {
    const name = link.dataset.name ?? document.getElementById(link.hash.slice(1))?.dataset.name;
    if (name) {
      link.dataset.sym = `${data.page}.${name}`;
    }
  }
  const body = document.getElementById("bodyMethods");
  if (body && data.self) {
    body.dataset.self ??= data.self;
    body.dataset.owner ??= data.page.split(".").at(-1) ?? "";
  }
}
