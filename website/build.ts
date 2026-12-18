import { cp, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { existsSync, statSync } from "node:fs";
import { dirname, join, posix, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

import * as esbuild from "esbuild";

import { generatedGlossary } from "./src/generated-glossary.ts";
import { buildOptions, buildPlayground } from "./playground/build.ts";
import { renderHome } from "./src/home.ts";
import { renderLayout, REPL_SCRIPT } from "./src/layout.ts";
import { checkHdBlocksParse, checkTourSnippets, LEARN_PAGE } from "./src/learn-check.ts";
import { stdPages, apiLink, type StdPage } from "./src/std-doc.ts";
import { checkLinks } from "./src/links.ts";
import { buildGrammarIndex, type GrammarIndex } from "./src/ebnf.ts";
import { createMarkdown, fencedBlocks, type Heading, type RenderEnv } from "./src/markdown.ts";
import {
  pageBySource,
  PAGES,
  PLAYGROUND_APP_DIR,
  PLAYGROUND_PAGE,
  REPOSITORY_URL,
} from "./src/pages.ts";
import { metricsPage } from "./src/metrics.ts";
import { loadTour, plainClaim, TOUR_INDEX, tourOutput } from "./src/tour-pages.ts";
import { TOUR_SCRIPT, tourContents, tourEditor, tourIndexBody, tourProse } from "./src/tour.ts";

const WEBSITE_DIR = dirname(fileURLToPath(import.meta.url));
const REPO_DIR = resolve(WEBSITE_DIR, "..");

/** The base path GitHub Pages serves the project site under. */
export const PAGES_BASE = "/hd-lang/";

interface BuildOptions {
  /** URL path the site is served under, such as `/hd-lang/` or `/`. */
  readonly base: string;
  /** Output directory. */
  readonly outDir: string;
  /**
   * A prebuilt playground to copy to `playground/` instead of building
   * website/playground. A directory without an index.html leaves the
   * playground out.
   */
  readonly playgroundDist?: string;
}

interface BuildResult {
  readonly pages: number;
  /** Whether the site includes the playground, which the tour needs. */
  readonly playground: boolean;
  /** The ```ebnf rule index the pages were rendered with. */
  readonly grammar: GrammarIndex;
}

/** The chapter whose rule definitions are canonical when a rule is restated elsewhere. */
const GRAMMAR_CHAPTER = "spec/lang/02-grammar.md";

function normalizeBase(base: string): string {
  const trimmed = base.replace(/^\/+|\/+$/g, "");
  return trimmed === "" ? "/" : `/${trimmed}/`;
}

function siteLink(base: string, output: string): string {
  return base + output.replace(/(^|\/)index\.html$/, "$1");
}

/**
 * Rewrites a link written in a repository Markdown file to its site URL.
 * `tourOutputs` maps each tour page's source to its output path, so a link
 * to website/tour/NN-slug.md opens that tour page.
 */
function linkResolver(
  base: string,
  errors: string[],
  tourOutputs: ReadonlyMap<string, string>,
  modules: ReadonlySet<string>,
): RenderEnv["resolveLink"] {
  return (href, source) => {
    if (/^(?:[a-z][a-z0-9+.-]*:|\/\/|#)/i.test(href)) {
      return href;
    }
    const hash = href.indexOf("#");
    const path = decodeURIComponent(hash < 0 ? href : href.slice(0, hash));
    const fragment = hash < 0 ? "" : href.slice(hash);
    const target = posix.normalize(posix.join(posix.dirname(source), path)).replace(/\/$/, "");
    if (source.startsWith("website/guide/") || source.startsWith("website/tour/")) {
      const api = apiLink(target, fragment, modules);
      if (api) {
        return siteLink(base, api);
      }
    }
    const output = pageBySource.get(target)?.output ?? tourOutputs.get(target);
    if (output) {
      return siteLink(base, output) + fragment;
    }
    // A link to the playground's directory opens the site's playground page.
    if (target === "website/playground") {
      return siteLink(base, PLAYGROUND_PAGE) + fragment;
    }
    const onDisk = join(REPO_DIR, target);
    if (target.startsWith("..") || !existsSync(onDisk)) {
      errors.push(`${source}: link ${href} names a missing repository path`);
      return href;
    }
    const kind = statSync(onDisk).isDirectory() ? "tree" : "blob";
    return `${REPOSITORY_URL}/${kind}/main/${target}${fragment}`;
  };
}

function playgroundUrl(base: string): (code: string) => string {
  return (code) =>
    `${siteLink(base, PLAYGROUND_PAGE)}#code=${Buffer.from(code, "utf8").toString("base64url")}`;
}

async function writeStdPages(
  std: StdPage[],
  base: string,
  playground: boolean,
  write: (output: string, html: string) => Promise<void>,
): Promise<SearchEntry[]> {
  const search: SearchEntry[] = [];
  for (const entry of std) {
    const title = entry.navTitle === "Overview" ? "Standard library" : "std." + entry.navTitle;
    search.push({ title, page: "Std", url: siteLink(base, entry.output) });
    await write(
      entry.output,
      renderLayout({
        base,
        output: entry.output,
        title,
        description: title,
        body: entry.body,
        headings: [],
        stdPages: std,
        stdOutline: entry.outline,
        repl: playground,
      }),
    );
  }
  return search;
}

/**
 * Bundles a page script from website/client/ into the site's assets: the
 * REPL panel (repl.ts) or the tour's editor (tour.ts). The compiler worker
 * each starts comes from the playground build.
 */
async function bundleClient(name: "repl" | "tour", outfile: string): Promise<void> {
  await esbuild.build(
    buildOptions({
      entryPoints: [join(WEBSITE_DIR, "client", `${name}.ts`)],
      outdir: undefined,
      outfile,
      logLevel: "warning",
    }),
  );
}

function firstParagraph(markdown: string): string {
  const paragraph = markdown
    .split(/\n\s*\n/)
    .map((block) => block.trim())
    .find((block) => block !== "" && !/^(?:#|```|\||- |\d+\. )/.test(block));
  const text = (paragraph ?? "")
    .replaceAll(/\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replaceAll(/[`*_]/g, "")
    .replaceAll(/\s+/g, " ");
  return text.length > 200 ? `${text.slice(0, 197)}...` : text;
}

function playgroundBody(base: string, available: boolean): string {
  if (available) {
    return `<h1 class="visually-hidden">Playground</h1>
<div class="playground-frame"><iframe id="playground-frame" src="${base}${PLAYGROUND_APP_DIR}/" data-src="${base}${PLAYGROUND_APP_DIR}/" title="hd-lang playground"></iframe></div>`;
  }
  return `<div class="prose"><h1>Playground</h1>
<p class="notice">The playground is not part of this build. <code>pnpm run website:build</code> builds it and serves it here.</p>
<div id="playground-code-wrap" hidden><p>The code you opened:</p><pre class="code hd"><code id="playground-code"></code></pre></div>
<p>Until then, read <a href="${siteLink(base, "guide/learn-in-10-minutes.html")}">Learn hd-lang in 10 Minutes</a> or install the CLI with <code>curl -fsSL https://raw.githubusercontent.com/HerringtonDarkholme/hd-lang/main/install.sh | sh</code> and run <code>hd examples/contracts.hd</code>.</p></div>`;
}

interface SearchEntry {
  readonly title: string;
  readonly page: string;
  readonly url: string;
}

function searchEntries(
  base: string,
  output: string,
  title: string,
  headings: readonly Heading[],
): SearchEntry[] {
  const url = siteLink(base, output);
  return [
    { title, page: title, url },
    ...headings
      .filter((heading) => heading.level === 2 || heading.level === 3)
      .map((heading) => ({ title: heading.text, page: title, url: `${url}#${heading.id}` })),
  ];
}

async function validateContent(tour: ReturnType<typeof loadTour>): Promise<void> {
  const [failures, tourFailures] = await Promise.all([
    checkHdBlocksParse(REPO_DIR, LEARN_PAGE),
    checkTourSnippets(tour),
  ]);
  if (failures.length > 0) {
    throw new Error(`learn page examples do not parse:\n${failures.join("\n")}`);
  }
  if (tourFailures.length > 0) {
    throw new Error(`tour snippets fail their checks:\n${tourFailures.join("\n")}`);
  }
}

async function installPlayground(outDir: string, playgroundDist?: string): Promise<boolean> {
  const playground = playgroundDist === undefined || existsSync(join(playgroundDist, "index.html"));
  if (playgroundDist === undefined) {
    await buildPlayground(join(outDir, PLAYGROUND_APP_DIR));
  } else if (playground) {
    await cp(playgroundDist, join(outDir, PLAYGROUND_APP_DIR), { recursive: true });
  }
  if (playground) {
    await Promise.all([
      bundleClient("repl", join(outDir, REPL_SCRIPT)),
      bundleClient("tour", join(outDir, TOUR_SCRIPT)),
    ]);
  }
  return playground;
}

function assertLinks(errors: string[], area: string): void {
  if (errors.length > 0) {
    throw new Error(`broken ${area} links:\n${errors.join("\n")}`);
  }
}

export async function buildSite(options: BuildOptions): Promise<BuildResult> {
  const base = normalizeBase(options.base);
  const outDir = resolve(options.outDir);
  const tour = loadTour(REPO_DIR);
  await validateContent(tour);

  await rm(outDir, { recursive: true, force: true });
  await mkdir(outDir, { recursive: true });
  await cp(join(WEBSITE_DIR, "assets"), join(outDir, "assets"), { recursive: true });

  await cp(join(REPO_DIR, "crates/hd_doc/src/assets"), join(outDir, "assets"), { recursive: true });
  const playground = await installPlayground(outDir, options.playgroundDist);

  const md = createMarkdown();
  const linkErrors: string[] = [];
  const std = await stdPages(base);
  const resolveLink = linkResolver(
    base,
    linkErrors,
    new Map(tour.map((page) => [page.source, tourOutput(page)])),
    new Set(std.map((page) => page.navTitle)),
  );
  const search: SearchEntry[] = [];
  const written: string[] = [];
  const write = async (output: string, html: string): Promise<void> => {
    await mkdir(dirname(join(outDir, output)), { recursive: true });
    await writeFile(join(outDir, output), html);
    written.push(output);
  };

  const sources = await Promise.all(
    PAGES.map(async (entry) => {
      let markdown: string;
      if (entry.generated === "glossary") {
        markdown = await generatedGlossary(REPO_DIR);
      } else if (entry.generated === "metrics") {
        markdown = "Daily goal metrics: trend charts for every target.";
      } else {
        markdown = await readFile(join(REPO_DIR, entry.source), "utf8");
      }
      return { entry, markdown };
    }),
  );
  const grammar = buildGrammarIndex(
    sources.map(({ entry, markdown }) => ({
      source: entry.source,
      blocks: fencedBlocks(md, markdown).filter((block) => block.info === "ebnf"),
    })),
    GRAMMAR_CHAPTER,
  );

  for (const { entry, markdown } of sources) {
    const env: RenderEnv = {
      source: entry.source,
      resolveLink,
      playgroundUrl: playgroundUrl(base),
      headings: [],
      slugCounts: new Map(),
      grammar,
    };
    const home = entry.output === "index.html";
    const metrics = entry.generated === "metrics" ? metricsPage(process.env["METRICS_DIR"]) : null;
    if (metrics) {
      env.headings.push(...metrics.headings);
    }
    let body: string;
    if (metrics) {
      body = metrics.body;
    } else if (home) {
      body = renderHome({
        md,
        env,
        readme: markdown,
        examplesDir: join(REPO_DIR, "examples"),
        pageUrl: (output) => siteLink(base, output),
      });
    } else {
      body = md.render(markdown, env);
    }
    const title = env.headings.find((heading) => heading.level === 1)?.text ?? entry.navTitle;
    search.push(...searchEntries(base, entry.output, title, env.headings));
    await write(
      entry.output,
      renderLayout({
        stdPages: std,
        base,
        output: entry.output,
        title,
        description: firstParagraph(markdown),
        body,
        headings: env.headings,
        source: entry.generated ? undefined : entry.source,
        shape: home ? "home" : "docs",
        repl: playground,
      }),
    );
  }
  assertLinks(linkErrors, "source");
  search.push(...(await writeStdPages(std, base, playground, write)));

  await write(
    PLAYGROUND_PAGE,
    renderLayout({
      stdPages: std,
      base,
      output: PLAYGROUND_PAGE,
      title: "Playground",
      description: "Write and run hd-lang code in the browser.",
      body: playgroundBody(base, playground),
      headings: [],
      shape: playground ? "app" : "wide",
    }),
  );
  search.push({ title: "Playground", page: "Playground", url: siteLink(base, PLAYGROUND_PAGE) });

  const pageUrl = (output: string): string => siteLink(base, output);
  const tourEnv = (source: string): RenderEnv => ({
    source,
    resolveLink,
    playgroundUrl: playgroundUrl(base),
    headings: [],
    slugCounts: new Map(),
    grammar,
  });
  const workerUrl = playground ? `${base}${PLAYGROUND_APP_DIR}/assets/worker.js` : undefined;
  await write(
    TOUR_INDEX,
    renderLayout({
      stdPages: std,
      base,
      output: TOUR_INDEX,
      title: "A Tour of hd",
      description:
        "An interactive tour of hd-lang: one claim per page, with code you run and edit in the browser.",
      body: tourIndexBody(tour, { md, env: tourEnv(tour[0]!.source), pageUrl }),
      headings: [],
      nav: tourContents(tour, pageUrl),
    }),
  );
  search.push({ title: "A Tour of hd", page: "Tour", url: pageUrl(TOUR_INDEX) });
  for (const page of tour) {
    const render = { md, env: tourEnv(page.source), pageUrl, workerUrl };
    const output = tourOutput(page);
    await write(
      output,
      renderLayout({
        stdPages: std,
        base,
        output,
        title: `${page.title} · Tour`,
        description: firstParagraph(page.prose),
        body: tourProse(tour, page, render),
        aside: tourEditor(page, render),
        headings: [],
        shape: "split",
        nav: tourContents(tour, pageUrl, page),
        scripts: playground ? [TOUR_SCRIPT] : [],
      }),
    );
    search.push({ title: plainClaim(page), page: "Tour", url: pageUrl(output) });
  }
  assertLinks(linkErrors, "tour");

  await write(
    "404.html",
    renderLayout({
      stdPages: std,
      base,
      output: "404.html",
      title: "Page not found",
      description: "This page does not exist.",
      body: `<h1>Page not found</h1><p>This page does not exist. Start from the <a href="${base}">home page</a> or the <a href="${siteLink(base, "spec/index.html")}">specification</a>.</p>`,
      headings: [],
    }),
  );
  await writeFile(join(outDir, "search-index.json"), JSON.stringify(search));

  const broken = await checkLinks(outDir, base, written);
  if (broken.length > 0) {
    throw new Error(`broken site links:\n${broken.join("\n")}`);
  }
  return { pages: written.length, playground, grammar };
}

async function main(): Promise<void> {
  const { values } = parseArgs({
    options: {
      base: { type: "string", default: process.env.SITE_BASE ?? PAGES_BASE },
      out: { type: "string", default: join(WEBSITE_DIR, "dist") },
    },
  });
  const result = await buildSite({ base: values.base, outDir: values.out });
  const playground = result.playground ? "with the playground" : "without a playground build";
  console.log(`website: ${result.pages} pages, base ${normalizeBase(values.base)}, ${playground}`);
  const { grammar } = result;
  console.log(
    `grammar: ${grammar.definitions.size} rules (${grammar.definitionCount} definitions), ` +
      `${grammar.linkedCount} of ${grammar.referenceCount} references linked`,
  );
  if (grammar.unresolved.length > 0) {
    console.warn(
      `warning: ${grammar.unresolved.length} grammar references name no rule:\n` +
        grammar.unresolved
          .map(({ name, source, line }) => `  ${source}:${line}: ${name}`)
          .join("\n"),
    );
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  main().catch((error: unknown) => {
    console.error(error instanceof Error ? error.message : error);
    process.exitCode = 1;
  });
}
