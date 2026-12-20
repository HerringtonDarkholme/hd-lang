// The symbol table behind previews and search, fetched once, when a behavior
// first needs it. A page never depends on it: a failed fetch leaves the page
// as it is, and the behaviors that need it do nothing.

export interface Sym {
  /** Kind, as the preview names it: struct, method, module... */
  k: string;
  /** Qualified name. */
  q: string;
  /** Declaration as highlighted HTML, at most a few lines. */
  d?: string;
  /** First documentation paragraph as HTML. */
  s?: string;
  /** Page and anchor, relative to the documentation root; absent when unbuilt. */
  u?: string;
  /** Plain signature text of a callable, for structural queries. */
  t?: string;
  /** The type `self` stands for, for a method. */
  o?: string;
  /** The implementation header a member or an implementation belongs to. */
  b?: string;
}

const script = document.currentScript as HTMLScriptElement | null;

/** The documentation root: the script lives in its assets/ folder. */
export const rootUrl = new URL("../", script?.src ?? location.href);

let table: Promise<Record<string, Sym>> | undefined;

export function symbols(): Promise<Record<string, Sym>> {
  table ??= fetch(new URL("data/symbols.json", rootUrl))
    .then((response) => (response.ok ? (response.json() as Promise<Record<string, Sym>>) : {}))
    .catch(() => ({}));
  return table;
}

/** A link from the symbol table, resolved against the documentation root. */
export function resolve(href: string): string {
  return new URL(href, rootUrl).href;
}

/** Turns HTML from the symbol table into nodes, with root-relative links. */
export function fragment(html: string): DocumentFragment {
  const template = document.createElement("template");
  template.innerHTML = html;
  for (const link of template.content.querySelectorAll<HTMLAnchorElement>("a[href]")) {
    link.href = resolve(link.getAttribute("href") ?? "");
  }
  return template.content;
}

/** Where a symbol belongs, as previews and results label it: a method's trait, "Inherent method", or the kind. */
export function groupOf(sym: Sym): string {
  if (sym.k !== "method" || !sym.b) {
    return sym.k;
  }
  const trait = /^impl(?:\[.*?\])?\s+(.+?)\s+for\s/.exec(sym.b);
  return trait ? trait[1]! : "Inherent method";
}
