import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { mkdir, mkdtemp, readdir, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { after, before, describe, test } from "node:test";
import { fileURLToPath } from "node:url";

import { buildSite, PAGES_BASE } from "../build.ts";
import { claimCard } from "../src/claim.ts";
import type { GrammarIndex } from "../src/ebnf.ts";
import { EFFECT_STEPS, FEATURES, featureSource, STD_FEATURES } from "../src/features.ts";
import { checkHdBlocksParse, compilerCommand, LEARN_PAGE } from "../src/learn-check.ts";
import { renderLayout } from "../src/layout.ts";
import { checkLinks } from "../src/links.ts";
import { createMarkdown, type RenderEnv } from "../src/markdown.ts";
import { PAGES, PLAYGROUND_PAGE } from "../src/pages.ts";
import { editedCode, loadTour, parseTourPage, tourProject } from "../src/tour-pages.ts";
import { tourEditor } from "../src/tour.ts";

const REPO_DIR = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const EXAMPLES_DIR = join(REPO_DIR, "examples");

let scratch = "";
/** The rule index of the Pages-base build in the first test. */
let grammar: GrammarIndex | undefined;

before(async () => {
  scratch = await mkdtemp(join(tmpdir(), "hd-website-"));
});

after(async () => {
  await rm(scratch, { recursive: true, force: true });
});

async function checkStdPages() {
  const dir = join(scratch, "pages");
  const index = await readFile(join(dir, "std/index.html"), "utf8");
  const expected = [...index.matchAll(/<a class="symbol module" href="([^"]+\.html)"/g)]
    .map((match) => match[1])
    .sort();
  const actual = (await readdir(join(dir, "std"), { recursive: true }))
    .filter((name) => name.endsWith(".html") && name !== "index.html")
    .map((name) => name.replaceAll("\\", "/"))
    .sort();
  // An item's page is KIND.NAME.html beside its module's (cli.doc.item-page).
  const item = /(^|\/)(struct|enum|trait|type|fn|constant|builtin)\.[^/]+\.html$/;
  const modules = actual.filter((path) => !item.test(path));
  assert.deepEqual(
    modules.filter((path) => !path.includes("/")),
    expected,
  );
  assert.doesNotMatch(index, /class="symbol module" href="[^"]+" data-name="[^"]*\./);
  assert.match(index, /class="docIntro"><div class="label">.*?Package<\/div><h1>std<\/h1>/);
  assert.ok(!actual.some((name) => name.includes("_internal") || name.startsWith("rt/")));
  assert.ok(!modules.includes("archive/names.html"));
  assert.ok(!modules.includes("collections/list.html"));
  // The pages are hd doc's own, with the site's links from --site-nav.
  assert.match(index, /<nav class="site-nav" aria-label="Site">/);
  assert.ok(index.includes('href="/hd-lang/guide/learn-in-10-minutes.html">Learn</a>'));
  assert.ok(index.includes('href="/hd-lang/std/">Stdlib</a>'));
  // GitHub is the bar's icon on the right, not a site link.
  assert.ok(!index.includes(">GitHub</a>"));
  assert.match(index, /<div class="row" data-tools>.*aria-label="GitHub"/);
  // The landing page's top bar reaches the std reference too.
  const home = await readFile(join(dir, "index.html"), "utf8");
  assert.match(home, /<a href="\/hd-lang\/std\/">Stdlib<\/a>/);
  assert.ok(index.includes('href="style.css"'));
  assert.doesNotMatch(index, /data-example-repl/);
  const archive = await readFile(join(dir, "std/archive.html"), "utf8");
  assert.match(archive, /href="#modules">[^]*?Modules <small>/);
  for (const child of ["tar", "zip"]) {
    assert.ok(archive.includes(`href="archive/${child}.html" data-name="${child}"`));
  }
  for (const [page, name] of [
    ["path", "Component"],
    ["http", "FormError"],
    ["url", "UrlComponent"],
    ["meta", "InlineHint"],
    ["collections", "List"],
  ]) {
    const html = await readFile(join(dir, `std/${page}.html`), "utf8");
    // The index row keeps the old anchor; the item has its own page.
    assert.equal(html.split(`id="${name}"`).length, 2);
    assert.ok(actual.some((path) => path.startsWith(page + "/") && path.endsWith(`.${name}.html`)));
  }
  const tar = await readFile(join(dir, "std/archive/tar.html"), "utf8");
  assert.ok(tar.includes('<details open><summary><a class="module" href="../archive.html">'));
  assert.ok(
    tar.includes('<a class="module active" href="../archive/tar.html" aria-current="page">'),
  );
  assert.ok(tar.includes('<a class="module" href="../collections.html">'));
  assert.doesNotMatch(tar, /_internal\.html/);
  const collections = await readFile(join(dir, "std/collections.html"), "utf8");
  assert.match(
    collections,
    /<h1><span class="ns"><a href="index.html">std<\/a>\.<\/span>collections<\/h1>/,
  );
  assert.doesNotMatch(
    collections,
    /fonts\.googleapis|fonts\.gstatic|spec-link|type-links|module\.svg/,
  );
  assert.ok(collections.includes('href="collections/struct.List.html"'));
  const list = await readFile(join(dir, "std/collections/struct.List.html"), "utf8");
  assert.match(list, /<span class="tok comment"># private fields omitted/);
  const time = await readFile(join(dir, "std/time.html"), "utf8");
  assert.match(time, /id="Duration" data-item href="time\/struct\.Duration\.html"/);
  const duration = await readFile(join(dir, "std/time/struct.Duration.html"), "utf8");
  assert.match(duration, /<article id="Duration\.milliseconds"/);
  // Impl heads are highlighted and linked: read them as text.
  const text = (html: string) => html.replace(/<[^>]+>/g, "");
  const timestamp = await readFile(join(dir, "std/time/struct.Timestamp.html"), "utf8");
  assert.match(text(timestamp), /impl Add\[Duration\] for Timestamp/);
  assert.match(timestamp, /href="\.\.\/ops\/trait\.Add\.html">/);
  const date = await readFile(join(dir, "std/time/struct.Date.html"), "utf8");
  assert.match(text(date), /impl Eq for Date derived/);
  const guide = await readFile(join(dir, "guide/working-with-data.html"), "utf8");
  assert.ok(guide.includes('href="/hd-lang/std/sync.html#AsyncMutex"'));
}

test("the Std tree opens every ancestor even when a namespace has no page", () => {
  const stdPages = ["alpha", "alpha.beta.gamma", "alpha.delta.epsilon", "other"].map((name) => ({
    navTitle: name,
    output: "std/" + name.replaceAll(".", "/") + ".html",
    source: "",
    section: "Std",
  }));
  const html = renderLayout({
    base: "/docs/",
    output: "std/alpha/beta/gamma.html",
    title: "gamma",
    description: "",
    body: "",
    headings: [],
    stdPages,
  });
  assert.equal(html.match(/<details class="nav-module" open>/g)?.length, 2);
  assert.ok(html.includes('<details class="nav-module" open><summary>beta</summary>'));
  assert.ok(html.includes('<details class="nav-module"><summary>delta</summary>'));
  assert.ok(
    html.includes('<a href="/docs/std/alpha/beta/gamma.html" aria-current="page">gamma</a>'),
  );
  assert.ok(html.includes('<li><a href="/docs/std/other.html">other</a></li>'));
});

test("spec example metadata stays out of rendered code and playground links", () => {
  const md = createMarkdown();
  const env: RenderEnv = {
    source: "spec/example.md",
    resolveLink: (href) => href,
    playgroundUrl: (code) => encodeURIComponent(code),
    headings: [],
    slugCounts: new Map(),
  };
  for (const language of ["hd", "text"]) {
    const render = (suffix: string) =>
      md.render("```" + language + suffix + "\nlet answer = 42\n```\n", env);
    assert.equal(render(" complete lang/a.hd|lang/b.hd"), render(""));
  }
});

describe("website build", () => {
  test("renders every spec chapter and guide file under the Pages base", async () => {
    const outDir = join(scratch, "pages");
    const result = await buildSite({
      base: PAGES_BASE,
      outDir,
      playgroundDist: join(scratch, "missing"),
    });
    assert.equal(result.playground, false);
    grammar = result.grammar;
    const sources = new Set(PAGES.map((entry) => entry.source));
    for (const directory of ["spec", "spec/lang", "spec/std", "spec/cli", "website/guide"]) {
      for (const name of await readdir(join(REPO_DIR, directory))) {
        if (name.endsWith(".md")) {
          assert.ok(sources.has(`${directory}/${name}`), `${directory}/${name} is rendered`);
        }
      }
    }
    assert.ok(existsSync(join(outDir, "index.html")));
    for (const entry of PAGES) {
      assert.ok(existsSync(join(outDir, entry.output)), entry.output);
    }

    const types = await readFile(join(outDir, "spec/04-type-system.html"), "utf8");
    assert.match(types, /<span class="tok kw">fn<\/span>/);
    assert.match(types, /href="\/hd-lang\/spec\/09-traits\.html#[a-z0-9-]+"/);
    assert.match(types, /href="\/hd-lang\/assets\/style\.css\?v=[0-9a-f]{10}"/);
    assert.match(types, /href="https:\/\/github\.com\/HerringtonDarkholme\/hd-lang"/);
    assert.match(types, /id="writable-places"/);

    const playground = await readFile(join(outDir, PLAYGROUND_PAGE), "utf8");
    assert.match(playground, /playground is not part of this build/);
    assert.ok(!existsSync(join(outDir, "playground")));
    // Without the playground's worker there is no REPL panel.
    assert.doesNotMatch(types, /repl\.js|data-repl-worker/);
    assert.ok(!existsSync(join(outDir, "assets/repl.js")));
  });

  test("std has the generated public module set and local API links", checkStdPages);

  test("renders rule IDs, callouts, rule tables, and error examples", async () => {
    const data = await readFile(join(scratch, "pages", "spec/08-data-and-enums.html"), "utf8");
    assert.match(
      data,
      /<li><a class="rule-id" id="r-data\.field\.unique" href="#r-data\.field\.unique" title="Rule data\.field\.unique">data\.field\.unique<\/a>Field names must be unique/,
    );
    assert.doesNotMatch(data, /r\[data\./, "no marker is left as text");
    assert.match(data, /<blockquote class="callout callout-why">\s*<p><strong>Why\.<\/strong>/);
    assert.match(data, /<blockquote class="callout callout-note">/);
    assert.match(data, /<table class="rule-table">/);
    assert.match(data, /<td data-label="Rule"><a class="rule-id" id="r-data\.embed\.width"/);
    assert.match(
      data,
      /<div class="code-block error-example"><div class="example-label">Error example<\/div>/,
    );
    assert.match(
      data,
      /<span class="line-error">.*<span class="tok comment error-marker"># error: duplicate-embedded-field<\/span><\/span>/,
    );
    // The style guide's link to a rule anchor resolves on the chapter page.
    const style = await readFile(join(scratch, "pages", "spec/style.html"), "utf8");
    assert.match(style, /href="\/hd-lang\/spec\/08-data-and-enums\.html#r-data\.embed\.width"/);
    // A marker inside a fence or inline code stays text.
    assert.match(style, /language-markdown">1\. r\[data\.field\.unique\] Field names/);
    const readme = await readFile(join(scratch, "pages", "spec/index.html"), "utf8");
    assert.match(readme, /<code>r\[data\.field\.unique\]<\/code>/);
  });

  test("generates the glossary page, links it from the sidebar, and links terms to rules", async () => {
    const page = await readFile(join(scratch, "pages", "spec/glossary.html"), "utf8");
    assert.match(
      page,
      /<a href="\/hd-lang\/spec\/03-names-and-scopes\.html#r-names\.part\.depth"><strong>depth<\/strong><\/a>/,
    );
    assert.match(page, /href="\/hd-lang\/spec\/std\/iter\.html#iterator-adapters"/);
    assert.doesNotMatch(page, /View source on GitHub/, "the page has no Markdown source");
    const types = await readFile(join(scratch, "pages", "spec/04-type-system.html"), "utf8");
    assert.match(types, /<li><a href="\/hd-lang\/spec\/glossary\.html">Glossary<\/a><\/li>/);
  });

  test("renders footnotes as small references and a notes section at the page end", async () => {
    const data = await readFile(join(scratch, "pages", "spec/08-data-and-enums.html"), "utf8");
    assert.doesNotMatch(data, /\[\^miku\]/, "no footnote syntax is left as text");
    // The reference sits inside the Note callout that cites it.
    assert.match(
      data,
      /<blockquote class="callout callout-note">(?:(?!<\/blockquote>)[\s\S])*<sup class="footnote-ref"><a href="#fn-miku" id="fnref-miku" aria-label="Footnote 1">1<\/a><\/sup>/,
    );
    const notes = data.indexOf('<section class="footnotes" aria-label="Footnotes">');
    assert.ok(notes > data.lastIndexOf("r-data.unsupported"), "the notes follow the last rule");
    assert.match(
      data.slice(notes),
      /^<section class="footnotes" aria-label="Footnotes">\s*<ol class="footnotes-list">\s*<li id="fn-miku" class="footnote-item"><p>39 reads as .*<a href="#fnref-miku" class="footnote-backref" aria-label="Back to the reference">/,
    );

    const md = createMarkdown();
    const env: RenderEnv = {
      source: "spec/example.md",
      resolveLink: (href) => href,
      playgroundUrl: () => "",
      headings: [],
      slugCounts: new Map(),
    };
    const html = md.render(
      "- One.[^a]\n- Two.[^a] Three.[^2]\n\n[^a]: Note a.\n[^2]: Note b.\n",
      env,
    );
    assert.match(html, /<li>One\.<sup class="footnote-ref"><a href="#fn-a" id="fnref-a"/);
    assert.match(html, /<li>Two\.<sup class="footnote-ref"><a href="#fn-a" id="fnref-a-2"/);
    assert.match(html, /<a href="#fn-2" id="fnref-2" aria-label="Footnote 2">2<\/a>/);
    assert.match(
      html,
      /href="#fnref-a" class="footnote-backref".*href="#fnref-a-2" class="footnote-backref"/,
    );
  });

  test("builds the landing page from the README and the playground examples", async () => {
    const home = await readFile(join(scratch, "pages", "index.html"), "utf8");
    const readme = await readFile(join(REPO_DIR, "README.md"), "utf8");
    const slogan = /^\*\*(.+)\*\*$/m.exec(readme)![1]!;
    // The heading is the slogan, its last words lit in the logo's colors.
    const heading = /<h1 id="hero-title">(.*?)<\/h1>/.exec(home)?.[1] ?? "";
    assert.equal(heading.replaceAll(/<[^>]+>/g, ""), slogan);
    assert.match(heading, /<span class="hero-glow">/);
    assert.match(home, /<div class="layout layout-home">/);
    assert.match(home, /<a class="button button-primary" href="\/hd-lang\/tour\/">Take the tour/);
    assert.match(home, /<a class="button" href="\/hd-lang\/playground\.html">/);
    assert.match(home, /href="\/hd-lang\/guide\/learn-in-10-minutes\.html">Learn in 10 minutes/);
    // The agentic pillars are the metrics page's, without the correctness gate.
    assert.equal([...home.matchAll(/<article class="agent-pillar" data-widen-item /g)].length, 3);
    assert.match(home, /· Agent scalability<\/p>/);
    assert.doesNotMatch(home, /Correctness gate/);
    // Each card's "How hd gets there" button opens its own text.
    assert.equal([...home.matchAll(/aria-controls="pillar-how-\d"/g)].length, 3);
    // The effect steps are headed by the README's pillars, under their marks.
    assert.match(home, /<code class="explorer-glyph">\$\.with<\/code><span>Provide<\/span>/);
    assert.match(home, /<h3 class="claim-title">Requirements declare<\/h3>/);
    // Each claim card opens its whole example in the playground.
    const examples = [
      ...home.matchAll(/<a href="\/hd-lang\/playground\.html#code=([A-Za-z0-9_-]+)">Run the full/g),
    ].map((match) => Buffer.from(match[1]!, "base64url").toString("utf8"));
    assert.equal(examples.length, FEATURES.length);
    for (const [index, feature] of FEATURES.entries()) {
      assert.equal(
        examples[index],
        await readFile(join(EXAMPLES_DIR, `${feature.example}.hd`), "utf8"),
      );
    }
    // A punchline line is marked, and a diagnostic sits in an error pane.
    assert.match(
      home,
      /<span class="line-mark"><span class="tok kw">fn<\/span> <span class="tok call">send_due!<\/span>/,
    );
    assert.match(home, /<figure class="claim-output claim-output-error">/);
    // Each derivation item shares a key with its code and output lines.
    assert.match(
      home,
      /<li data-link="schema" tabindex="0"><p class="showcase-line"><code class="hd"><span class="tok operator">@<\/span><span class="tok call">fact<\/span>/,
    );
    assert.match(home, /<span class="line-link" data-link="json schema">/);
    assert.match(
      home,
      /<span class="line-link" data-link="schema">SELECT user_id, email FROM users/,
    );
    // Each claim but the derivation showcase has a tab, and the page renders
    // no other README section.
    assert.equal(
      [...home.matchAll(/role="tab"/g)].length,
      EFFECT_STEPS.length + STD_FEATURES.length,
    );
    assert.doesNotMatch(home, /<h2 id="why-hd">/);
  });

  test("claim outputs are real compiler output", () => {
    const dir = mkdtempSync(join(tmpdir(), "hd-claims-"));
    try {
      for (const feature of FEATURES) {
        const { output } = feature;
        if (!output) {
          continue;
        }
        if (output.source === "comment") {
          const source = readFileSync(join(EXAMPLES_DIR, `${feature.example}.hd`), "utf8");
          for (const line of output.lines) {
            assert.ok(source.includes(line), `${feature.title}: ${line}`);
          }
          continue;
        }
        const file = join(dir, "main.hd");
        writeFileSync(file, featureSource(feature, EXAMPLES_DIR));
        const [program, ...args] = compilerCommand();
        const result = spawnSync(program!, [...args, "check", file], { encoding: "utf8" });
        const printed = `${result.stdout}${result.stderr}`.replaceAll(`${dir}/`, "");
        for (const line of output.lines) {
          assert.ok(printed.includes(line), `${feature.title}: ${printed}`);
        }
      }
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test("claim cards cap the snippet and mark its punchline", () => {
    const card = claimCard({
      title: "T",
      blurb: "Uses `x`.",
      code: "fn f() -> i32:\n    1",
      marks: ["1"],
      href: "#",
    });
    assert.match(card, /<p class="claim-blurb">Uses <code>x<\/code>\.<\/p>/);
    assert.match(
      card,
      /\n<span class="line-mark">    <span class="tok num">1<\/span><\/span><\/code>/,
    );
    const long = { title: "T", blurb: "", code: "1\n".repeat(9).trim(), marks: ["1"], href: "#" };
    assert.throws(() => claimCard(long), /at most 8/);
    assert.throws(() => claimCard({ ...long, code: "1", marks: ["2"] }), /not in the snippet/);
  });

  test("renders the split shell with prose and an aside", () => {
    const html = renderLayout({
      base: "/b/",
      output: "tour/1-hello/index.html",
      title: "Tour",
      description: "",
      body: "<h1>Step</h1>",
      headings: [],
      shape: "split",
      aside: '<iframe title="editor"></iframe>',
    });
    assert.match(
      html,
      /<div class="split">\s*<article class="prose split-prose">\s*<h1>Step<\/h1>[\s\S]*<\/article>\s*<aside class="split-aside" aria-label="Live editor">\s*<iframe title="editor">/,
    );
    assert.match(html, /<a href="\/b\/tour\/" aria-current="page">Tour<\/a>/);
  });

  test("renders the tour: contents, one split page per file, and a static listing offline", async () => {
    const outDir = join(scratch, "pages");
    const tour = loadTour(REPO_DIR);
    assert.equal(tour.length, 18);
    const index = await readFile(join(outDir, "tour/index.html"), "utf8");
    assert.match(index, /<a href="\/hd-lang\/tour\/" aria-current="page">Tour<\/a>/);
    for (const page of tour) {
      assert.match(index, new RegExp(`<a href="/hd-lang/tour/${page.number}-${page.slug}/">`));
      const html = await readFile(
        join(outDir, `tour/${page.number}-${page.slug}/index.html`),
        "utf8",
      );
      assert.match(html, /<div class="layout layout-split">/);
      assert.match(
        html,
        new RegExp(`<p class="tour-step">.*· ${page.number} of ${tour.length}</p>`),
      );
      assert.match(
        html,
        new RegExp(`aria-current="page"><span class="tour-number">${page.number}<`),
      );
      // Without the playground build there is no editor script, only the listing.
      assert.match(html, /class="tour-editor tour-offline"/);
      assert.doesNotMatch(html, /tour\.js|id="tour-run"/);
      // The edit and output blocks are check data, not page text.
      assert.doesNotMatch(html, /replace: |```/);
      if (page.number > 1) {
        assert.match(html, /<a class="tour-prev" rel="prev"/);
      }
      if (page.number < tour.length) {
        assert.match(html, /<a class="tour-next" rel="next"/);
      }
    }
  });

  test("serves a playground build at playground/ when one exists", async () => {
    const playgroundDist = join(scratch, "playground-dist");
    await mkdir(join(playgroundDist, "assets"), { recursive: true });
    await writeFile(join(playgroundDist, "index.html"), '<script src="./assets/app.js"></script>');
    await writeFile(join(playgroundDist, "assets/app.js"), "");
    const outDir = join(scratch, "with-playground");
    const result = await buildSite({ base: "/", outDir, playgroundDist });
    assert.equal(result.playground, true);
    assert.match(
      await readFile(join(outDir, "std/index.html"), "utf8"),
      /data-example-repl="\/assets\/repl\.js"/,
    );
    assert.ok(existsSync(join(outDir, "playground/index.html")));
    assert.ok(existsSync(join(outDir, "playground/assets/app.js")));
    const page = await readFile(join(outDir, PLAYGROUND_PAGE), "utf8");
    assert.match(page, /<iframe id="playground-frame" src="\/playground\/"/);
    // A page gets the REPL panel, whose worker is the playground's.
    const chapter = await readFile(join(outDir, "spec/04-type-system.html"), "utf8");
    assert.match(chapter, /<script type="module" src="\/assets\/repl\.js"><\/script>/);
    assert.match(
      chapter,
      /<body data-base="\/" data-repl-worker="\/playground\/assets\/worker\.js">/,
    );
    assert.ok(existsSync(join(outDir, "assets/repl.js")));
    // The playground page has its own REPL view, so no docked panel.
    assert.doesNotMatch(page, /repl\.js|data-repl-worker/);
    // A tour page gets the editor script and the worker it runs code in.
    const tourPage = await readFile(join(outDir, "tour/1-hello/index.html"), "utf8");
    assert.match(tourPage, /<script type="module" src="\/assets\/tour\.js"><\/script>/);
    assert.match(tourPage, /data-worker="\/playground\/assets\/worker\.js"/);
    assert.match(
      tourPage,
      /<script type="application\/json" id="tour-source">\{"src\/main.hd":"# Press Run/,
    );
    assert.ok(existsSync(join(outDir, "assets/tour.js")));
  });

  test("gives snippets Try in REPL and whole programs a playground link", async () => {
    const outDir = join(scratch, "pages");
    const learn = await readFile(join(outDir, "guide/learn-in-10-minutes.html"), "utf8");
    const hello = /<code class="language-hd">([^]*?)<\/code><\/pre>(.*?)<\/div>/.exec(learn);
    assert.ok(hello, "the first hd block renders");
    assert.match(hello[1]!, /hello, hd-lang/);
    assert.equal(
      hello[2],
      '<button type="button" class="try-link try-repl" title="Run this code in the REPL panel">Try in REPL</button>',
    );
    const links = [
      ...learn.matchAll(
        /class="try-link try-playground" href="\/hd-lang\/playground\.html#code=([A-Za-z0-9_-]+)"/g,
      ),
    ];
    // Each block that declares `main` is a whole program: the page has three.
    assert.equal(links.length, 3, "the whole programs on the page");
    for (const link of links) {
      assert.match(Buffer.from(link[1]!, "base64url").toString("utf8"), /^pub fn main!?\(\)/m);
    }
    assert.doesNotMatch(learn, /Try in playground/);
  });
});

describe("tour pages", () => {
  test("tour pages are well formed, and an edit must name one line", () => {
    const text =
      "---\ntitle: T\n---\n\n# Claim\n\nProse.\n\n```hd\na\nb\n```\n\n```output\nx\n```\n";
    const page = parseTourPage("website/tour/01-t.md", text, 1);
    assert.deepEqual(
      [page.title, page.claim, page.prose, page.code],
      ["T", "Claim", "Prose.", "a\nb\n"],
    );
    assert.deepEqual(page.output, ["x"]);
    assert.throws(() => editedCode(page), /has no edit/);
    const edit = text.replace(
      "```output",
      "```edit\nreplace: c\nwith: d\nerror: e\n```\n\n```output",
    );
    assert.throws(() => editedCode(parseTourPage("website/tour/01-t.md", edit, 1)), /0 times/);
    assert.throws(() => parseTourPage("website/tour/01-t.md", text.replace("```hd", "```js"), 1));
    assert.throws(() => parseTourPage("website/tour/t.md", text, 1), /NN-slug/);
    // A tests block may stand in for the output block; an empty with: deletes the line.
    const tested = text.replace(
      "```output\nx\n```",
      "```edit\nreplace: a\nwith:\nfailure: f\n```\n\n```tests\n2 tests passed\n```",
    );
    const testPage = parseTourPage("website/tour/01-t.md", tested, 1);
    assert.deepEqual([testPage.output, testPage.tests], [undefined, "2 tests passed"]);
    assert.deepEqual(testPage.edit, { replace: "a", with: "", failure: "f" });
    assert.equal(editedCode(testPage), "\nb\n");
    assert.throws(
      () => parseTourPage("website/tour/01-t.md", edit.replace("error: e", "failure: f"), 1),
      /needs a ```tests block/,
    );
    assert.throws(
      () =>
        parseTourPage("website/tour/01-t.md", edit.replace("error: e", "error: e\nfailure: f"), 1),
      /one of error: or failure:/,
    );
    assert.throws(
      () => parseTourPage("website/tour/01-t.md", text.replace("```output\nx\n```", ""), 1),
      /```output or ```tests block/,
    );
  });

  test("a tour page's buttons follow its blocks: Run for output, Test for tests", () => {
    const env: RenderEnv = {
      source: "website/tour/01-t.md",
      resolveLink: (href) => href,
      playgroundUrl: () => "",
      headings: [],
      slugCounts: new Map(),
    };
    const render = {
      md: createMarkdown(),
      env,
      pageUrl: (output: string) => output,
      workerUrl: "w.js",
    };
    const page = (blocks: string) =>
      parseTourPage(
        "website/tour/01-t.md",
        `---\ntitle: T\n---\n\n# C\n\n\`\`\`hd\na\n\`\`\`\n\n${blocks}`,
        1,
      );
    const ran = tourEditor(page("```output\nx\n```\n"), render);
    assert.match(ran, /data-primary="run"/);
    assert.match(ran, /class="button button-primary" id="tour-run"/);
    assert.doesNotMatch(ran, /id="tour-test"/);
    const both = tourEditor(page("```output\nx\n```\n\n```tests\n1 test passed\n```\n"), render);
    assert.match(both, /id="tour-run".*class="button" id="tour-test" title="Test"/);
    const tested = tourEditor(page("```tests\n1 test passed\n```\n"), render);
    assert.match(tested, /data-primary="test"/);
    assert.match(
      tested,
      /class="button button-primary" id="tour-test" title="Test \(Ctrl\+Enter\)"/,
    );
    assert.doesNotMatch(tested, /id="tour-run"/);
    assert.match(tested, /Press Test to run the tests\./);
  });

  test("a tour page may hold several files: tabs online, every file listed offline", () => {
    const env: RenderEnv = {
      source: "website/tour/01-t.md",
      resolveLink: (href) => href,
      playgroundUrl: () => "",
      headings: [],
      slugCounts: new Map(),
    };
    const text =
      "---\ntitle: T\n---\n\n# C\n\n```hd\nuse pkg.a.{f}\n```\n\n```hd src/a.hd\n" +
      "pub fn f() -> i32:\n    1\n```\n\n```output\nx\n```\n";
    const page = parseTourPage("website/tour/01-t.md", text, 1);
    assert.deepEqual(page.files, { "src/a.hd": "pub fn f() -> i32:\n    1\n" });
    assert.deepEqual(tourProject(page, "b"), {
      files: { "src/main.hd": "b", "src/a.hd": "pub fn f() -> i32:\n    1\n" },
      main: "src/main.hd",
    });
    for (const bad of ["```hd src/main.hd", "```hd lib/a.hd", "```output src/a.hd"]) {
      assert.throws(
        () => parseTourPage("website/tour/01-t.md", text.replace("```hd src/a.hd", bad), 1),
        /is not ```hd src\/<name>.hd/,
      );
    }
    const render = { md: createMarkdown(), env, pageUrl: (output: string) => output };
    const online = tourEditor(page, { ...render, workerUrl: "w.js" });
    assert.match(
      online,
      /<button type="button" role="tab" class="tour-tab" data-file="src\/main.hd" aria-selected="true">main.hd<\/button><button type="button" role="tab" class="tour-tab" data-file="src\/a.hd" aria-selected="false">a.hd<\/button>/,
    );
    assert.match(online, /data-file="src\/a.hd" hidden>/);
    assert.match(online, /id="tour-source">\{"src\/main.hd":"use pkg.a.\{f\}\\n","src\/a.hd":/);
    const offline = tourEditor(page, render);
    assert.match(offline, /<p class="tour-file-heading">a.hd<\/p>/);
    assert.doesNotMatch(offline, /hidden/);
    // Each listed line carries its hang: its indentation plus one step.
    assert.match(
      offline,
      /<span class="tour-line" style="--hang: 8ch">    <span class="tok num">1/,
    );
  });
});

describe("grammar blocks", () => {
  const RULE_LINK = /<a class="eb-(?:definition|reference|token)" href="([^"]*)"/g;

  test("indexes the specification's rules and lists names no rule defines", () => {
    assert.ok(grammar, "the Pages-base build ran");
    for (const rule of ["source_file", "trait_decl", "requirement_clause", "identifier"]) {
      assert.ok(grammar.definitions.has(rule), rule);
    }
    assert.equal(grammar.definitions.get("requirement_clause")?.[0], "spec/lang/02-grammar.md");
    assert.ok(grammar.linkedCount > 500);
    assert.ok(grammar.abstractTokens.includes("NEWLINE"));
    assert.ok(grammar.abstractTokens.includes("SUITE_END"));
    for (const { name } of grammar.unresolved) {
      assert.ok(!grammar.definitions.has(name), name);
    }
  });

  test("anchors definitions and links references within and across pages", async () => {
    const outDir = join(scratch, "pages");
    const chapter = await readFile(join(outDir, "spec/02-grammar.html"), "utf8");
    assert.match(
      chapter,
      /<a class="eb-definition" href="#rule-trait_decl" id="rule-trait_decl">trait_decl<\/a>/,
    );
    assert.match(chapter, /<a class="eb-reference" href="#rule-trait_member">trait_member<\/a>/);
    assert.match(chapter, /<span class="eb-token">NEWLINE<\/span>/);
    assert.match(chapter, /<span class="eb-terminal">&quot;trait&quot;<\/span>/);
    assert.match(chapter, /<span class="eb-operator">\|<\/span>/);

    const annotations = await readFile(join(outDir, "spec/14-annotations.html"), "utf8");
    assert.match(
      annotations,
      /<a class="eb-reference" href="\/hd-lang\/spec\/02-grammar\.html#rule-impl_member">impl_member<\/a>/,
    );

    // Every rule link on every page names an anchor that exists in its target.
    let checked = 0;
    for (const entry of PAGES) {
      const html = await readFile(join(outDir, entry.output), "utf8");
      for (const [, href] of html.matchAll(RULE_LINK)) {
        const hash = href!.indexOf("#");
        const path = href!.slice(0, hash);
        const target =
          path === "" ? html : await readFile(join(outDir, path.slice(PAGES_BASE.length)), "utf8");
        assert.ok(target.includes(` id="${href!.slice(hash + 1)}"`), `${entry.output}: ${href}`);
        checked += 1;
      }
    }
    // One link per definition and one per reference that names a rule.
    assert.equal(checked, grammar!.definitionCount + grammar!.linkedCount);
  });
});

describe("learn page", () => {
  test("every hd block parses with the compiler", async () => {
    assert.deepEqual(await checkHdBlocksParse(REPO_DIR, LEARN_PAGE), []);
  });
});

describe("read-only data guide", () => {
  test("the example checks and preserves contained mutable references", async () => {
    const text = await readFile(join(REPO_DIR, "website/guide/WORKING_WITH_DATA.md"), "utf8");
    const section = text.split("## Read-only data\n")[1]?.split("\n## ")[0];
    const code = /```hd\n([^]*?)```/.exec(section ?? "")?.[1];
    assert.ok(code, "the read-only data section has a runnable example");
    const file = join(scratch, "read-only-data.hd");
    await writeFile(file, code);
    const [program, ...args] = compilerCommand();
    // cost: one check and two runs of this one guide example, each time bounded.
    const options = { encoding: "utf8", timeout: 120_000 } as const;
    const checked = spawnSync(program!, [...args, "check", file], options);
    assert.equal(checked.status, 0, checked.stderr);
    const ran = spawnSync(program!, [...args, file], options);
    assert.equal(ran.status, 0, ran.stderr);
    const output = /```output\n([^]*?)```/.exec(section ?? "")?.[1];
    assert.equal(output, "Shipping: Ada, 3 jobs\n4\n");
    assert.equal(ran.stdout.replaceAll("\r\n", "\n"), output);

    // Uncomment the early write shown in the guide.
    const early = code.replace("# ada.complete_task()", "ada.complete_task()");
    assert.notEqual(early, code);
    await writeFile(file, early);
    const conflict = spawnSync(program!, [...args, file], options);
    assert.equal(conflict.status, 3, conflict.stderr);
    assert.match(conflict.stderr, /panic: borrow-conflict/);
  });
});

describe("link checker", () => {
  test("reports missing pages, missing anchors, and URLs outside the base", async () => {
    const outDir = join(scratch, "links");
    await mkdir(join(outDir, "spec"), { recursive: true });
    await writeFile(join(outDir, "spec/a.html"), '<h2 id="here">Here</h2>');
    await writeFile(
      join(outDir, "index.html"),
      [
        '<a href="/b/spec/a.html#here">ok</a>',
        '<a href="/b/spec/">dir</a>',
        '<a href="#top" id="top">self</a>',
        '<a href="/b/playground.html#code=abc">state</a>',
        '<link href="/b/playground.html?v=0123abcd">',
        '<a href="/b/spec/missing.html?v=1#x">query</a>',
        '<a href="https://example.com/x">external</a>',
        '<a href="/b/spec/a.html#gone">anchor</a>',
        '<a href="/b/spec/missing.html">page</a>',
        '<a href="/elsewhere/a.html">base</a>',
        '<a href="#nowhere">local</a>',
      ].join("\n"),
    );
    await writeFile(join(outDir, "playground.html"), "");
    await writeFile(join(outDir, "spec/index.html"), "");
    const failures = await checkLinks(outDir, "/b/", ["index.html"]);
    assert.deepEqual(failures, [
      "index.html: /b/spec/missing.html?v=1#x does not resolve to a generated file",
      "index.html: /b/spec/a.html#gone names a missing anchor #gone",
      "index.html: /b/spec/missing.html does not resolve to a generated file",
      "index.html: /elsewhere/a.html is not under the site base /b/",
      "index.html: #nowhere names a missing anchor #nowhere",
    ]);
  });
});
