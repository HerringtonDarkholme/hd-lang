// Puts the page's compiler facts on its code (#3318). The page itself carries
// none: its data file, `data/<page>.json`, keys each code block by its text
// and lists the block's token spans. A span that names a symbol gets
// `data-sym`, a generic, lifetime or local gets `data-bind`, and a local's
// type and borrow source go on its tokens, for the preview and the
// correlated highlighting to read. A block whose text has no entry, or a
// span that does not land on one token, stays as it is.

import { blockKey, pageData, type BlockFacts, type Binding } from "./data.ts";

/** Each element of `code` that wraps text directly, by its text's start offset. */
function tokensOf(code: Element): Map<number, HTMLElement> {
  const out = new Map<number, HTMLElement>();
  const walker = document.createTreeWalker(code, NodeFilter.SHOW_TEXT);
  let at = 0;
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const parent = node.parentElement;
    if (parent && parent !== code && !out.has(at) && parent.firstChild === node) {
      out.set(at, parent);
    }
    at += node.textContent?.length ?? 0;
  }
  return out;
}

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
  for (const [start, part] of tokensOf(scope)) {
    if (start >= lo && start + (part.textContent?.length ?? 0) <= hi) {
      part.classList.add("borrowSource");
    }
  }
  return text.slice(lo, hi);
}

function apply(code: Element, facts: BlockFacts): void {
  const tokens = tokensOf(code);
  for (const [start, end, what] of facts.t) {
    const token = tokens.get(start);
    if (!token || (token.textContent?.length ?? 0) !== end - start) {
      continue;
    }
    if (typeof what === "string") {
      token.dataset.sym = what;
      if (!token.closest("a")) {
        token.tabIndex = 0;
      }
      continue;
    }
    const binding = facts.b?.[what];
    if (binding) {
      markBinding(token, binding, what, start);
    }
  }
}

export async function hydrate(): Promise<void> {
  const data = await pageData();
  if (!data) {
    return;
  }
  for (const code of document.querySelectorAll("code")) {
    const facts = data.code[blockKey(code.textContent ?? "")];
    if (facts) {
      apply(code, facts);
    }
  }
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
