import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { logoSvg } from "./logo.ts";
import { escapeHtml, inlineCode, type Heading } from "./markdown.ts";
import {
  DISCORD_URL,
  navSections,
  PAGES,
  PLAYGROUND_APP_DIR,
  PLAYGROUND_PAGE,
  REPOSITORY_URL,
  type PageSource,
} from "./pages.ts";

/**
 * The page shells:
 *
 * - `docs`: sidebar, a reading-width article, and an on-page outline.
 * - `wide`: sidebar and a content area that fills the rest (the playground).
 * - `home`: no sidebar on wide screens; the body lays out its own sections.
 * - `split`: two columns, prose on the left and a sticky `aside` on the
 *   right, such as a live editor; they stack on narrow screens.
 * - `app`: no sidebar on wide screens; the body fills the viewport under the
 *   top bar, as the playground does.
 */
export type PageShape = "docs" | "wide" | "home" | "split" | "app";

interface LayoutInput {
  readonly stdPages?: readonly PageSource[];
  readonly stdOutline?: string;
  /** Site base path, beginning and ending with `/`. */
  readonly base: string;
  /** Output path of this page relative to the site root. */
  readonly output: string;
  readonly title: string;
  readonly description: string;
  /** Rendered main content. */
  readonly body: string;
  /** Outline shown beside the content; empty for pages without one. */
  readonly headings: readonly Heading[];
  /** Repository-relative Markdown source, when the page has one. */
  readonly source?: string;
  /** The page shell; `docs` when omitted. */
  readonly shape?: PageShape;
  /** The right-hand column of a `split` page, such as an editor. */
  readonly aside?: string;
  /** Sidebar contents in place of the site's page sections, such as the tour's. */
  readonly nav?: string;
  /** Module scripts the page loads, as paths under the base. */
  readonly scripts?: readonly string[];
  /**
   * Adds the bottom REPL panel, which needs the playground build: its
   * compiler worker loads when the panel first opens.
   */
  readonly repl?: boolean;
}

/** The site asset that runs the REPL panel; website/build.ts bundles it. */
export const REPL_SCRIPT = "assets/repl.js";

/**
 * The site's faces, Outfit for display type, Inter, and JetBrains Mono, as an
 * HTML attribute value. style.css falls back to system fonts when they do not
 * load.
 */
const FONTS_URL =
  "https://fonts.googleapis.com/css2?family=Outfit:wght@400;500;600;700&amp;family=Inter:wght@400;500;600;700&amp;family=JetBrains+Mono:wght@400;500;700&amp;display=swap";

/**
 * A short content hash of a file in website/assets, put in its URL so a
 * deploy that changes the file is never paired with the cached old copy:
 * Pages serves assets with `max-age=600`, and a page from a new deploy
 * styled by a stale stylesheet looked broken for up to ten minutes.
 * Read once per build, at module load.
 */
function assetVersion(name: string): string {
  const bytes = readFileSync(new URL(`../assets/${name}`, import.meta.url));
  return createHash("sha256").update(bytes).digest("hex").slice(0, 10);
}

const STYLE_VERSION = assetVersion("style.css");
const SCRIPT_VERSION = assetVersion("site.js");

/** The localStorage key of the theme toggle; site.js writes it. */
const THEME_KEY = "hd-theme";

const GITHUB_ICON =
  '<svg viewBox="0 0 16 16" width="20" height="20" aria-hidden="true"><path fill="currentColor" d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.013 8.013 0 0016 8c0-4.42-3.58-8-8-8z"/></svg>';

const DISCORD_ICON =
  '<svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true"><path fill="currentColor" d="M20.32 4.37a19.8 19.8 0 0 0-4.89-1.52.07.07 0 0 0-.08.04c-.21.38-.44.87-.61 1.26a18.27 18.27 0 0 0-5.49 0 12.6 12.6 0 0 0-.62-1.26.08.08 0 0 0-.08-.04 19.74 19.74 0 0 0-4.89 1.52.07.07 0 0 0-.03.03C.53 9.05-.32 13.58.1 18.06a.08.08 0 0 0 .03.06 19.9 19.9 0 0 0 5.99 3.03.08.08 0 0 0 .08-.03c.46-.63.87-1.3 1.22-2a.08.08 0 0 0-.04-.1 13.1 13.1 0 0 1-1.87-.9.08.08 0 0 1-.01-.13l.37-.29a.07.07 0 0 1 .08-.01c3.93 1.79 8.18 1.79 12.06 0a.07.07 0 0 1 .08.01l.37.29a.08.08 0 0 1-.01.13c-.6.35-1.22.65-1.87.9a.08.08 0 0 0-.04.1c.36.7.77 1.37 1.22 2a.08.08 0 0 0 .08.03 19.84 19.84 0 0 0 6-3.03.08.08 0 0 0 .03-.06c.5-5.18-.84-9.67-3.55-13.66a.06.06 0 0 0-.03-.03zM8.02 15.33c-1.18 0-2.16-1.09-2.16-2.42 0-1.33.96-2.42 2.16-2.42 1.21 0 2.18 1.1 2.16 2.42 0 1.33-.96 2.42-2.16 2.42zm7.97 0c-1.18 0-2.15-1.09-2.15-2.42 0-1.33.95-2.42 2.15-2.42 1.21 0 2.18 1.1 2.16 2.42 0 1.33-.95 2.42-2.16 2.42z"/></svg>';

const THEME_ICON =
  '<svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true"><path class="icon-sun" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" d="M12 3v2m0 14v2M3 12h2m14 0h2M5.6 5.6l1.4 1.4m10 10 1.4 1.4M5.6 18.4 7 17M17 7l1.4-1.4M16 12a4 4 0 1 1-8 0 4 4 0 0 1 8 0z"/><path class="icon-moon" fill="currentColor" d="M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z"/></svg>';

const SEARCH_ICON =
  '<svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true"><path fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" d="m20 20-4.5-4.5M17 10.5a6.5 6.5 0 1 1-13 0 6.5 6.5 0 0 1 13 0z"/></svg>';

const BRAND_MARK = logoSvg({ id: "brand-logo", variant: "mark", className: "brand-mark" });

function link(base: string, output: string): string {
  return base + output.replace(/(^|\/)index\.html$/, "$1");
}

/** The top bar's links, each with the test that marks it as the current area. */
const PRIMARY: readonly [label: string, output: string, current: (output: string) => boolean][] = [
  ["Home", "index.html", (output) => output === "index.html"],
  ["Learn", "guide/learn-in-10-minutes.html", (output) => output.startsWith("guide/")],
  ["Tour", "tour/index.html", (output) => output.startsWith("tour/")],
  ["Playground", PLAYGROUND_PAGE, (output) => output === PLAYGROUND_PAGE],
];

function primaryLinks(input: LayoutInput): string {
  return PRIMARY.map(([label, output, current]) => {
    const active = current(input.output);
    return `<a href="${link(input.base, output)}"${active ? ' aria-current="page"' : ""}>${label}</a>`;
  }).join("");
}

/** Sections with more pages than this start closed unless they hold the current page. */
const OPEN_SECTION_LIMIT = 20;

/** Sections that start closed unless they hold the current page. */
const CLOSED_SECTIONS: ReadonlySet<string> = new Set(["Spec", "Project"]);

/** Pages the top bar links to, left out of the sidebar's sections. */
const TOP_BAR_ONLY: ReadonlySet<string> = new Set(["index.html"]);

interface ModuleNode {
  readonly name: string;
  readonly children: Map<string, ModuleNode>;
  output?: string;
  open?: boolean;
}

// cost: one visit per path segment, then one per node. The compiler's
// index sets sibling order. A namespace need not have its own page.
function moduleTree(pages: readonly PageSource[], current: string): ModuleNode {
  const root: ModuleNode = { name: "", children: new Map() };
  for (const page of pages) {
    let parent = root;
    for (const name of page.navTitle.split(".")) {
      let node = parent.children.get(name);
      if (!node) {
        node = { name, children: new Map() };
        parent.children.set(name, node);
      }
      if (page.output === current) {
        node.open = true;
      }
      parent = node;
    }
    parent.output = page.output;
  }
  return root;
}

function moduleItems(input: LayoutInput, pages: readonly PageSource[]): string {
  const root = moduleTree(pages, input.output);
  const stack: (ModuleNode | string)[] = [...root.children.values()].reverse();
  const html: string[] = [];
  while (stack.length) {
    const node = stack.pop()!;
    if (typeof node === "string") {
      html.push(node);
      continue;
    }
    const current = node.output === input.output ? ' aria-current="page"' : "";
    const name = escapeHtml(node.name);
    const label = node.output
      ? `<a href="${link(input.base, node.output)}"${current}>${name}</a>`
      : name;
    if (!node.children.size) {
      html.push(`<li>${label}</li>`);
      continue;
    }
    html.push(
      `<li><details class="nav-module"${node.open ? " open" : ""}><summary>${label}</summary><ul>`,
    );
    stack.push("</ul></details></li>", ...[...node.children.values()].reverse());
  }
  return html.join("");
}

const navIcons: Record<string, string> = {
  Start: "M4 12 12 4l8 8v8h-6v-6h-4v6H4z",
  Guide: "M12 6Q7 3 2 5v14q5-2 10 1 5-3 10-1V5q-5-2-10 1v14",
  Std: "m12 2 9 5-9 5-9-5zM3 12l9 5 9-5M3 17l9 5 9-5",
  Spec: "M6 3h8l5 5v13H6zM14 3v6h5M9 13h7M9 17h5",
  Project: "M3 6h7l2 3h9v11H3z",
};

function navIcon(section: string): string {
  return `<svg aria-hidden="true" width="17" height="17" viewBox="0 0 24 24" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round" stroke-linecap="round" fill="none"><path d="${navIcons[section]}"/></svg>`;
}

function groupedPages(input: LayoutInput, pages: readonly PageSource[]): string {
  const item = (href: string, label: string, active: boolean): string =>
    `<li><a href="${href}"${active ? ' aria-current="page"' : ""}>${inlineCode(label)}</a></li>`;
  const entryItem = (entry: PageSource): string =>
    item(link(input.base, entry.output), entry.navTitle, entry.output === input.output);
  // Consecutive pages of one group nest in their own closed list,
  // opened when it holds the current page.
  const items: string[] = [];
  for (let i = 0; i < pages.length;) {
    const group = pages[i]?.group;
    if (group === undefined) {
      items.push(entryItem(pages[i] as PageSource));
      i += 1;
      continue;
    }
    let end = i;
    while (end < pages.length && pages[end]?.group === group) {
      end += 1;
    }
    const members = pages.slice(i, end);
    const here = members.some((entry) => entry.output === input.output);
    items.push(
      `<li><details class="nav-group"${here ? " open" : ""}><summary>${escapeHtml(group)}</summary><ul>${members.map(entryItem).join("")}</ul></details></li>`,
    );
    i = end;
  }
  return items.join("");
}

function sidebar(input: LayoutInput): string {
  const std = input.output.startsWith("std/");
  const sections = input.nav
    ? [input.nav]
    : navSections(input.stdPages).map((section) => {
        const pages = section.pages.filter((entry) => !TOP_BAR_ONLY.has(entry.output));
        const icon = std ? navIcon(section.title) : "";
        if (std && section.title === "Start") {
          return `<a class="nav-start" href="${link(input.base, pages[0].output)}">${icon}Getting started</a>`;
        }
        if (section.title === "Std") {
          return `<details class="nav-section" open><summary>${icon}${std ? "Standard library" : "Std"}</summary><ul>${moduleItems(input, pages)}</ul></details>`;
        }
        const current = pages.some((entry) => entry.output === input.output);
        const open =
          current ||
          (!std && !CLOSED_SECTIONS.has(section.title) && pages.length <= OPEN_SECTION_LIMIT);
        return `<details class="nav-section"${open ? " open" : ""}><summary>${icon}${escapeHtml(section.title)}</summary><ul>${groupedPages(input, pages)}</ul></details>`;
      });
  return `<nav class="sidebar" id="sidebar" aria-label="Site">
${std ? '<noscript><a href="#content">Close navigation</a></noscript>' : ""}
<div class="sidebar-primary">${primaryLinks(input)}<a href="${REPOSITORY_URL}">GitHub</a><a href="${DISCORD_URL}">Discord</a></div>
${sections.join("")}</nav>`;
}

/** Chapters with fewer outline entries than this get no on-page outline. */
const OUTLINE_MINIMUM = 3;

function outline(headings: readonly Heading[]): string {
  const entries = headings.filter((heading) => heading.level === 2 || heading.level === 3);
  if (entries.length < OUTLINE_MINIMUM) {
    return "";
  }
  const items = entries
    .map(
      (heading) =>
        `<li class="toc-${heading.level}"><a href="#${escapeHtml(heading.id)}">${escapeHtml(heading.text)}</a></li>`,
    )
    .join("");
  return `<aside class="toc" aria-labelledby="toc-title"><h2 id="toc-title">On this page</h2><ul>${items}</ul></aside>`;
}

function pager(input: LayoutInput): string {
  const index = PAGES.findIndex((entry) => entry.output === input.output);
  if (index < 0) {
    return "";
  }
  const neighbor = (entry: PageSource | undefined, rel: "prev" | "next"): string =>
    entry
      ? `<a class="pager-${rel}" rel="${rel}" href="${link(input.base, entry.output)}"><span>${rel === "prev" ? "Previous" : "Next"}</span>${inlineCode(entry.navTitle)}</a>`
      : "<span></span>";
  return `<nav class="pager" aria-label="Pages">${neighbor(PAGES[index - 1], "prev")}${neighbor(PAGES[index + 1], "next")}</nav>`;
}

function main(input: LayoutInput, shape: PageShape): string {
  const sourceLink = input.source
    ? `<p class="source-link"><a href="${REPOSITORY_URL}/blob/main/${input.source}">View source on GitHub</a></p>`
    : "";
  if (shape === "home") {
    return `<main id="content" class="content content-home">
${input.body}
</main>`;
  }
  if (shape === "app") {
    return `<main id="content" class="content content-app">
${input.body}
</main>`;
  }
  if (shape === "split") {
    return `<main id="content" class="content content-split">
<div class="split">
<article class="prose split-prose">
${input.body}
${pager(input)}
</article>
<aside class="split-aside" aria-label="Live editor">
${input.aside ?? ""}
</aside>
</div>
</main>`;
  }
  const section = PAGES.find((entry) => entry.output === input.output)?.section;
  const breadcrumb = section ? `<p class="breadcrumb">${escapeHtml(section)}</p>\n` : "";
  return `<main id="content" class="content">
<article class="${shape === "wide" ? "wide" : "prose"}">
${breadcrumb}${input.body}
</article>
${sourceLink}
${pager(input)}
</main>
${shape === "wide" ? "" : (input.stdOutline ?? outline(input.headings))}`;
}

export function renderLayout(input: LayoutInput): string {
  const { base } = input;
  const shape = input.shape ?? "docs";
  const std = input.output.startsWith("std/");
  const search =
    std && input.title.startsWith("std.") ? "Search " + escapeHtml(input.title.slice(4)) : "Search";
  const pageTitle = input.output === "index.html" ? "hd-lang" : `${input.title} · hd-lang`;
  return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${escapeHtml(pageTitle)}</title>
<meta name="description" content="${escapeHtml(input.description)}">
<meta name="color-scheme" content="light dark">
<meta name="darkreader-lock">
<meta name="theme-color" content="#0b0f14" media="(prefers-color-scheme: dark)">
<meta name="theme-color" content="#f7fafa" media="(prefers-color-scheme: light)">
<script>try{var t=localStorage.getItem("${THEME_KEY}");if(t==="light"||t==="dark")document.documentElement.dataset.theme=t}catch(e){}</script>
${
  std
    ? ""
    : `<link rel="preconnect" href="https://fonts.googleapis.com">
<link rel="preconnect" href="https://fonts.gstatic.com" crossorigin>
<link rel="stylesheet" href="${FONTS_URL}">`
}
<link rel="stylesheet" href="${base}assets/style.css?v=${STYLE_VERSION}">
<link rel="icon" href="${base}assets/favicon.svg" type="image/svg+xml">
<script src="${base}assets/site.js?v=${SCRIPT_VERSION}" defer></script>${[
    ...(input.repl ? [REPL_SCRIPT] : []),
    ...(input.scripts ?? []),
  ]
    .map((script) => `\n<script type="module" src="${base}${script}"></script>`)
    .join("")}
</head>
<body${std ? ' class="std-page"' : ""} data-base="${escapeHtml(base)}"${
    input.repl
      ? ` data-repl-worker="${escapeHtml(`${base}${PLAYGROUND_APP_DIR}/assets/worker.js`)}"`
      : ""
  }>
<a class="skip-link" href="#content">Skip to content</a>
<header class="topbar">
  <div class="topbar-inner">
  ${std ? '<noscript><a class="menu-button" href="#sidebar" aria-label="Open navigation">☰</a></noscript>' : ""}
  <button class="menu-button" type="button" aria-controls="sidebar" aria-expanded="false" aria-label="Toggle navigation">
    <span></span><span></span><span></span>
  </button>
  <a class="brand" href="${base}" aria-label="hd-lang home">${BRAND_MARK}<span class="brand-name">hd-lang</span></a>
  <nav class="topnav" aria-label="Primary">${primaryLinks(input)}</nav>
  ${
    std && input.title.startsWith("std.")
      ? `
  <button type="button" class="search module-search" aria-haspopup="dialog" disabled>
    ${SEARCH_ICON}${search}<kbd class="search-key" aria-hidden="true">/</kbd>
  </button>
  <dialog class="module-dialog" aria-label="${search}">
    <input type="search" id="search-input" placeholder="${search}" aria-label="${search}" autocomplete="off" autofocus>
    <ul id="search-results" hidden></ul>
  </dialog>`
      : `
<div class="search" role="search">
    ${SEARCH_ICON}
    <input type="search" id="search-input" placeholder="${search}" aria-label="${std ? search : "Search the documentation"}" autocomplete="off">
    <kbd class="search-key" aria-hidden="true">/</kbd>
    <ul id="search-results" hidden></ul>
  </div>`
  }
  <button class="theme-toggle" type="button" aria-label="Toggle dark theme" title="Toggle dark theme">${THEME_ICON}</button>
  ${std ? "" : `<a class="icon-link" href="${DISCORD_URL}" aria-label="hd-lang on Discord" title="Discord">${DISCORD_ICON}</a>`}
  <a class="icon-link" href="${REPOSITORY_URL}" aria-label="hd-lang on GitHub" title="GitHub">${GITHUB_ICON}</a>
  </div>
</header>
<div class="layout layout-${shape}">
${sidebar(input)}
${main(input, shape)}
</div>
</body>
</html>
`;
}
