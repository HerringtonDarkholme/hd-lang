/** The GitHub repository the site is built from. */
export const REPOSITORY_URL = "https://github.com/HerringtonDarkholme/hd-lang";

/** The project's Discord server invite. */
export const DISCORD_URL = "https://discord.gg/WEY7JdtAf";

/** One Markdown source rendered as one site page. */
export interface PageSource {
  /** Repository-relative Markdown path. */
  readonly source: string;
  /** Output path relative to the site root. */
  readonly output: string;
  /** Sidebar label. */
  readonly navTitle: string;
  /** Sidebar section. */
  readonly section: string;
  /** A collapsible group inside the section, such as the spec's "Language". */
  readonly group?: string;
  /**
   * Set for a page that no Markdown file holds: the build generates its
   * Markdown, and renders it as if it were `source`.
   */
  readonly generated?: "glossary" | "metrics";
}

interface NavSection {
  readonly title: string;
  readonly pages: readonly PageSource[];
}

/** The numbered language chapters in spec/lang/; each keeps its spec/NN-name.html URL. */
const SPEC_CHAPTERS: readonly [file: string, title: string][] = [
  ["01-lexical-structure", "Lexical Structure"],
  ["02-grammar", "Grammar"],
  ["03-names-and-scopes", "Names and Scopes"],
  ["04-type-system", "Type System"],
  ["05-expressions", "Expressions"],
  ["06-control-flow", "Control Flow"],
  ["07-functions", "Functions"],
  ["08-data-and-enums", "Data Types and Enums"],
  ["09-traits", "Traits"],
  ["10-modules", "Modules"],
  ["11-requirements-and-suspension", "Requirements and Suspension"],
  ["12-variadic-generics", "Variadic Generics"],
  ["13-values-and-references", "Values And References"],
  ["14-annotations", "Annotations"],
];

/** The stdlib chapters in spec/std/, one per std module, in reading order. */
const STD_CHAPTERS: readonly [module: string, title: string][] = [
  ["archive", "Archive"],
  ["arena", "Arena"],
  ["cli", "Cli"],
  ["cmp", "Cmp"],
  ["collections", "Collections"],
  ["compress", "Compress"],
  ["console", "Console"],
  ["contract", "Contract"],
  ["convert", "Conversions"],
  ["crypto", "Crypto"],
  ["crypto-sha512", "SHA-512"],
  ["crypto-aes", "AES"],
  ["crypto-cipher", "Cipher modes"],
  ["crypto-rand", "Secure random bytes"],
  ["durable", "Durable"],
  ["encoding", "Encoding"],
  ["error", "Error"],
  ["format", "Format"],
  ["fs", "Fs"],
  ["hash", "Hash"],
  ["host", "Host"],
  ["http", "Http"],
  ["url", "URL References"],
  ["io", "Io"],
  ["iter", "Iterators"],
  ["json", "Json"],
  ["mem", "Mem"],
  ["net", "Net"],
  ["num", "Num"],
  ["complex", "Complex"],
  ["bigint", "BigInt"],
  ["ops", "Ops"],
  ["option", "Option"],
  ["path", "Path"],
  ["process", "Process"],
  ["random", "Random"],
  ["regex", "Regex"],
  ["remote", "Remote"],
  ["result", "Result"],
  ["serde", "Serde"],
  ["simd", "Simd"],
  ["sync", "Sync"],
  ["task", "Task"],
  ["testing", "Testing"],
  ["text", "Text"],
  ["thread", "Thread"],
  ["time", "Time"],
  ["validate", "Validation"],
];

const page = (source: string, output: string, navTitle: string, section: string): PageSource => ({
  source,
  output,
  navTitle,
  section,
});

const grouped = (entry: PageSource, group: string): PageSource => ({ ...entry, group });

/** Every rendered page, in reading order. */
export const PAGES: readonly PageSource[] = [
  page("README.md", "index.html", "Home", "Start"),
  page(
    "website/guide/LEARN_IN_10_MINUTES.md",
    "guide/learn-in-10-minutes.html",
    "Learn in 10 Minutes",
    "Start",
  ),
  page("website/guide/README.md", "guide/index.html", "Guide", "Guide"),
  page("website/guide/OVERVIEW.md", "guide/overview.html", "Language Overview", "Guide"),
  page(
    "website/guide/WORKING_WITH_DATA.md",
    "guide/working-with-data.html",
    "Working With Data",
    "Guide",
  ),
  page("website/guide/COMMANDS.md", "guide/commands.html", "The `hd` Command", "Guide"),
  page(
    "website/guide/DIAGNOSTICS.md",
    "guide/diagnostics.html",
    "Understanding Diagnostics",
    "Guide",
  ),
  page("website/guide/USING_HD.md", "guide/using-hd.html", "Using hd", "Guide"),
  page("website/guide/HOST_TRAITS.md", "guide/host-traits.html", "Host Traits", "Guide"),
  // The specification is reference material: one section, closed by default.
  page("spec/README.md", "spec/index.html", "Overview", "Spec"),
  // The number comes from the file name, so a removed chapter (13, GADTs)
  // renumbers nothing and every URL stays.
  ...SPEC_CHAPTERS.map(([file, title]) =>
    grouped(
      page(
        `spec/lang/${file}.md`,
        `spec/${file}.html`,
        `${Number(file.slice(0, 2))}. ${title}`,
        "Spec",
      ),
      "Language",
    ),
  ),
  grouped(page("spec/cli/README.md", "spec/cli/index.html", "Overview", "Spec"), "Command Line"),
  grouped(page("spec/cli/command-line.md", "spec/cli.html", "Commands", "Spec"), "Command Line"),
  grouped(
    page("spec/std/README.md", "spec/std/index.html", "Overview", "Spec"),
    "Standard Library",
  ),
  ...STD_CHAPTERS.map(([module, title]) =>
    grouped(
      page(`spec/std/${module}.md`, `spec/std/${module}.html`, title, "Spec"),
      "Standard Library",
    ),
  ),
  {
    ...page("spec/GLOSSARY.md", "spec/glossary.html", "Glossary", "Spec"),
    generated: "glossary",
  },
  page("spec/STYLE.md", "spec/style.html", "Style Guide", "Spec"),
  // Project pages come last and start closed.
  {
    ...page("bench/metrics/README.md", "metrics.html", "Daily Metrics", "Project"),
    generated: "metrics",
  },
];

/** The playground wrapper page, generated rather than rendered from Markdown. */
export const PLAYGROUND_PAGE = "playground.html";

/** Where a copied playground build lives in the site output. */
export const PLAYGROUND_APP_DIR = "playground";

export function navSections(std: readonly PageSource[] = []): NavSection[] {
  const sections: NavSection[] = [];
  for (const entry of PAGES) {
    const last = sections.at(-1);
    if (last && last.title === entry.section) {
      (last.pages as PageSource[]).push(entry);
    } else {
      sections.push({ title: entry.section, pages: [entry] });
    }
  }
  if (std.length) {
    const spec = sections.findIndex((section) => section.title === "Spec");
    sections.splice(spec, 0, { title: "Std", pages: std });
  }
  return sections;
}

export const pageBySource: ReadonlyMap<string, PageSource> = new Map(
  PAGES.map((entry) => [entry.source, entry]),
);
