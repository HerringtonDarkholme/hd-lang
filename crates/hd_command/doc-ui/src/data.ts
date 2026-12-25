// The data behind previews, search and code facts, fetched when a behavior
// first needs it. A page never depends on it: a failed fetch leaves the page
// as it is, and the behaviors that need it do nothing.

interface Marks {
  /** Compiler-rendered inline HTML. A bare mark has an empty message. */
  dep?: string;
  exp?: string;
}

export interface Sym extends Marks {
  /** Kind, as the preview names it: struct, method, module... */
  k: string;
  /** Qualified name. */
  q: string;
  /** The declaration as written. */
  d?: string;
  /** The declaration's highlight runs: `[lo, hi, class]` in UTF-16 units, a `tok` class. */
  h?: [number, number, string][];
  /** First documentation paragraph as HTML. */
  s?: string;
  /** Page and anchor, relative to the documentation root; absent when unbuilt. */
  u?: string;
  /** The type `self` stands for, for a method. */
  o?: string;
  /** The implementation header a member or an implementation belongs to. */
  b?: string;
  /** Resolved trait of a public implementation in the search index. */
  trait?: string;
  /** Declared type parameters and their resolved bounds, null if unbounded. */
  g?: Record<string, string | null>;
  /** 1 for a suspending callable: its declaration has the `fn!` token. */
  x?: 1;
  /** A callable's input types, receiver first, `Self` replaced by the owner. */
  i?: string[];
  /** A callable's result type, `Self` replaced by the owner. */
  r?: string;
}

// The data files `hd doc` writes beside the pages (#3318), schema v1.
// `data/<page>.json` holds one page's facts, where `<page>` is the page's
// path without `.html`. `data/search/index.json` lists the shards and the
// implementor index, and `data/search/<module>.json` holds one module's
// symbols. Every fact comes from the compiler; a fact it cannot establish
// is absent, and the page stays as it is.

/** `[start, end, what]` in UTF-16 units of a code block's text: a symbol id, or an index into the block's bindings. */
export type TokenFact = [start: number, end: number, what: string | number];

export interface Binding {
  /** The name as written. */
  n: string;
  k: "generic" | "lifetime" | "local";
  /** The declaring span, when it is in this block. */
  d?: [number, number];
  /** A generic's written bound, on its declaration. */
  w?: string;
  /** A local's type, as the checker prints it. */
  t?: string;
  /** The span a local borrows from, only when the checker establishes one source. */
  f?: [number, number];
}

export interface BlockFacts {
  t: TokenFact[];
  b?: Binding[];
}

export interface PageData {
  marks?: Record<string, Marks>;
  examples?: import("./examples.ts").Example[];
  v: 1;
  /** The symbol id of the page's item or module; the package name on the entry page. */
  page: string;
  /** The type `self` stands for on a type or trait page. */
  self?: string;
  /** Facts by code block: the key is `blockKey` of the block's text content. */
  code: Record<string, BlockFacts>;
}

/**
 * `[trait id, header as written, type id, 1 when derived]`. The type id is
 * null for a primitive or for any type through a parameter
 * (`impl[N < Integer] Ord for N`).
 */
export type Implementor = [
  trait: string,
  header: string,
  type: string | null,
  derived?: 1 | null,
  args?: string,
];

export interface SearchIndex {
  v: 1;
  /** The module paths that have a shard, `data/search/<module>.json`. */
  shards: string[];
  /** Single-letter public types take precedence over query variables. */
  letters?: string[];
  /** The public implementor index, for `impl Trait` queries. */
  impls: Implementor[];
}

/** A code block's key: FNV-1a over its text's UTF-16 units, as 8 hex digits. */
export function blockKey(text: string): string {
  let hash = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) {
    hash ^= text.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }
  return hash.toString(16).padStart(8, "0");
}

const script = document.currentScript as HTMLScriptElement | null;

/** The documentation root: the script lives in its assets/ folder. */
export const rootUrl = new URL("../", script?.src ?? location.href);

/** A data file, or undefined when it is missing or unreadable. */
async function fetchJson<Value>(path: string): Promise<Value | undefined> {
  try {
    const response = await fetch(new URL(path, rootUrl));
    return response.ok ? ((await response.json()) as Value) : undefined;
  } catch {
    return undefined;
  }
}

let index: Promise<SearchIndex | undefined> | undefined;
const shards = new Map<string, Promise<Record<string, Sym>>>();
let table: Promise<Record<string, Sym>> | undefined;

export function searchIndex(): Promise<SearchIndex | undefined> {
  index ??= fetchJson<SearchIndex>("data/search/index.json").then((data) =>
    data?.v === 1 && Array.isArray(data.shards) && Array.isArray(data.impls) ? data : undefined,
  );
  return index;
}

function shard(module: string): Promise<Record<string, Sym>> {
  let found = shards.get(module);
  if (!found) {
    found = fetchJson<Record<string, Sym>>(`data/search/${module}.json`).then((data) => data ?? {});
    shards.set(module, found);
  }
  return found;
}

/** The shard that holds `id`: the longest module path it starts with. */
function shardOf(id: string, modules: string[]): string | undefined {
  let best: string | undefined;
  for (const module of modules) {
    if ((id === module || id.startsWith(`${module}.`)) && module.length > (best?.length ?? -1)) {
      best = module;
    }
  }
  return best;
}

/** One symbol, for a preview: only its module's shard is fetched. */
export async function symbol(id: string): Promise<Sym | undefined> {
  const modules = (await searchIndex())?.shards ?? [];
  const module = shardOf(id, modules);
  return module ? (await shard(module))[id] : undefined;
}

/** The whole symbol table, for search: every shard, and an entry per public implementation. */
export function symbols(): Promise<Record<string, Sym>> {
  table ??= searchIndex().then(async (found) => {
    const all: Record<string, Sym> = Object.create(null);
    if (!found) {
      return all;
    }
    for (const part of await Promise.all(found.shards.map((module) => shard(module)))) {
      // Method labels can omit the module. Search and show the full path.
      for (const [id, sym] of Object.entries(part)) {
        all[id] = id.endsWith("." + sym.q) ? { ...sym, q: id } : sym;
      }
    }
    found.impls.forEach(([trait, header, type, , args], i) => {
      const owner = type ? all[type] : undefined;
      all[`impl#${i}`] = {
        k: "implementation",
        trait: trait + (args ?? ""),
        q: type ?? header,
        dep: owner?.dep,
        exp: owner?.exp,
        d: header,
        b: header,
        ...(owner?.u ? { u: owner.u } : {}),
      };
    });
    return all;
  });
  return table;
}

/** This page's data file, `data/<page>.json`, where `<page>` is its path below the root without `.html`. */
let currentPage: Promise<PageData | undefined> | undefined;
/** A soft navigation reads the next page's data afresh. */
export function resetPage(): void {
  currentPage = undefined;
}
export function pageData(): Promise<PageData | undefined> {
  currentPage ??= readPage();
  return currentPage;
}

function readPage(): Promise<PageData | undefined> {
  const here = new URL(location.href);
  if (!here.pathname.startsWith(rootUrl.pathname)) {
    return Promise.resolve(undefined);
  }
  let page = decodeURIComponent(here.pathname.slice(rootUrl.pathname.length));
  page = page === "" || page.endsWith("/") ? `${page}index` : page.replace(/\.html$/, "");
  return fetchJson<PageData>(`data/${page}.json`).then((data) =>
    data?.v === 1 && data.code ? data : undefined,
  );
}

/** A structural filter only needs this module. Join by the emitted URL
 * so repeated names in different implementation groups stay distinct. */
export async function pageMethods(): Promise<Map<string, Sym>> {
  const methods = new Map<string, Sym>();
  const data = await pageData();
  if (!data) {
    return methods;
  }
  const index = await searchIndex();
  if (!index) {
    return methods;
  }
  const module = shardOf(data.page, index.shards);
  const traits = new Map<string, string>();
  for (const [trait, header, type, , args] of index.impls) {
    if (type === data.page) {
      traits.set(header, trait + (args ?? ""));
    }
  }
  if (module) {
    for (const sym of Object.values(await shard(module))) {
      if (sym.k === "method" && sym.u) {
        const url = new URL(sym.u, rootUrl);
        if (url.pathname === location.pathname && url.hash) {
          methods.set(url.hash.slice(1), {
            ...sym,
            q: module + "." + sym.q,
            trait: sym.b && traits.get(sym.b),
          });
        }
      }
    }
  }
  return methods;
}

/** A link from the symbol table, resolved against the documentation root. */
export function resolve(href: string): string {
  return new URL(href, rootUrl).href;
}

/** A declaration's first `limit` lines, its runs as `tok` spans. */
export function highlighted(
  text: string,
  runs: [number, number, string][] = [],
  limit = 6,
): DocumentFragment {
  const out = document.createDocumentFragment();
  const lines = text.split("\n");
  const end = lines.slice(0, limit).join("\n").length;
  let at = 0;
  for (const [lo, hi, cls] of runs) {
    if (lo >= end) {
      break;
    }
    if (lo > at) {
      out.append(text.slice(at, lo));
    }
    const span = document.createElement("span");
    span.className = `tok ${cls}`;
    span.textContent = text.slice(lo, Math.min(hi, end));
    out.append(span);
    at = Math.min(hi, end);
  }
  out.append(text.slice(at, end) + (lines.length > limit ? "\n…" : ""));
  return out;
}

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
