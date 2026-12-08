// The landing page's claim cards: the effect system's three steps, typed
// derivation, and the standard library's testing support. Every snippet is
// lines copied from a playground example, and every output line is either
// quoted in that example's comments or printed by `hd check` on the stated
// variant; website/test/site.test.ts checks both.

import { readFileSync } from "node:fs";
import { join } from "node:path";

import type { Claim, ClaimLink, ClaimOutput } from "./claim.ts";

/** A run of lines in an example: the first line's trimmed text and the count. */
interface Range {
  readonly from: string;
  readonly lines: number;
}

/** An item listed beside a claim card, tinted together with its lines. */
export interface FeatureLink extends ClaimLink {
  /** The language feature the item names, as hd code. */
  readonly label: string;
  /** What the feature is, in one line. Backticks mark code. */
  readonly summary: string;
  /** How the card's example uses it, shown while the item is lit. */
  readonly detail: string;
}

export interface Feature {
  readonly title: string;
  readonly blurb: string;
  readonly contrast?: string;
  /** Playground example file, without `.hd`. */
  readonly example: string;
  /** A one-place edit to the example that the snippet and output show. */
  readonly variant?: { readonly replace: string; readonly with: string };
  /** The snippet's parts, joined by a blank line. */
  readonly ranges: readonly Range[];
  readonly marks: readonly string[];
  readonly links?: readonly FeatureLink[];
  /**
   * The output pane. `comment`: each line is quoted in the example. `check`:
   * `hd check` prints each line for the variant saved as main.hd.
   */
  readonly output?: ClaimOutput & { readonly source: "comment" | "check" };
}

/**
 * The effect system, one step per README pillar: requirements declare,
 * providers handle, and `!` suspends. A step's title is its tab label; the
 * home page heads its card with the README's pillar label.
 */
export const EFFECT_STEPS: readonly Feature[] = [
  {
    title: "Require",
    blurb: "The signature lists everything `send_due!` may touch: mail and the clock.",
    contrast: "Elsewhere, only the body tells you it reads the clock or sends mail.",
    example: "effects-in-signature",
    ranges: [
      {
        from: "fn send_due!(reminders: &List[Reminder]) -> usize $ Mailer + Clock:",
        lines: 3,
      },
    ],
    marks: ["fn send_due!(reminders: &List[Reminder]) -> usize $ Mailer + Clock:"],
  },
  {
    title: "Provide",
    blurb: "A test installs a fake mailer and a fixed clock for one block.",
    contrast:
      "Python: `mock.patch` or a DI container. Leave a provider out in hd and it does not compile.",
    example: "effects-in-signature",
    ranges: [{ from: 'it("sends due mail and leaves future reminders alone"):', lines: 4 }],
    marks: ["$.with(Mailer=outbox, Clock=clock):"],
  },
  {
    title: "Suspend",
    blurb:
      "`page!` suspends, so its name says so. `join!` runs both fetches at once and joins them.",
    contrast:
      "JavaScript: `async` spreads to every caller, and a forgotten `await` still compiles.",
    example: "concurrency",
    ranges: [
      {
        from: "fn page!(id: i32, limit: Duration = 250ms) -> Result[string, PageError] $ Clock:",
        lines: 3,
      },
    ],
    marks: ["let (profile, orders) = join!(fetch_profile(id), fetch_orders(id))"],
  },
];

/**
 * Typed derivation: one type gives JSON, validation, and a table schema. Its
 * links are the list beside the card, each tied to its code and output.
 */
export const DERIVATION: Feature = {
  title: "One type, three derivations",
  blurb: "`@derive` and a `by Structure` block read the type's fields. No macros, no codegen.",
  example: "derive-data",
  ranges: [
    { from: "@derive(Serialize, Deserialize, Table)", lines: 5 },
    { from: "impl Validate for User by Structure:", lines: 2 },
  ],
  marks: [],
  links: [
    {
      key: "json",
      label: "@derive(Trait)",
      summary: "a trait implemented from the fields",
      detail:
        "Each derivable trait has a template: an ordinary `impl` in plain hd over the compiler's typed walk of a type's fields, written once by its library. Here std's `Serialize` and `Deserialize` let JSON and the host boundary read and write `User`.",
      code: ["@derive(Serialize, Deserialize, Table)"],
      output: ['{"id":7,"email":"ada@example.com"}'],
    },
    {
      key: "validate",
      label: "impl Trait by Structure",
      summary: "a derive written out, with settings",
      detail:
        "`@derive(X)` means this block with an empty body. Write the block when the derive needs settings: here `Validate` takes a rule for each field, `email = [email()]`, and a failure names its path, `$.email`.",
      code: ["impl Validate for User by Structure:", "email = [email()]"],
      output: ["source: $.email: must be a valid email address"],
    },
    {
      key: "schema",
      label: "@fact(...)",
      summary: "a typed value on a type or a field",
      detail:
        "A fact is checked like any other value, and only a template that looks for it reads it. Here a `Table` trait, ordinary library code, reads `@column` to name the first column `user_id`.",
      code: [
        "@derive(Serialize, Deserialize, Table)",
        '@column("user_id") # ← a typed fact that only Table reads',
      ],
      output: ["SELECT user_id, email FROM users"],
    },
  ],
  output: {
    caption: "hd run",
    lines: [
      "SELECT user_id, email FROM users",
      '{"id":7,"email":"ada@example.com"}',
      "validating customer",
      "source: $.email: must be a valid email address",
    ],
    kind: "output",
    source: "comment",
  },
};

/** The standard library's help with correctness: effects, fakes, properties, contracts. */
export const STD_FEATURES: readonly Feature[] = [
  {
    title: "Effects in every signature",
    blurb:
      "The word-frequency CLI declares its arguments, console and file reads. Its pure counting function needs no capabilities.",
    contrast: "A caller can review I/O requirements before reading the implementation.",
    example: "wordtop",
    ranges: [{ from: "pub fn main!() -> ExitCode $ Args + Console + FsRead:", lines: 8 }],
    marks: ["pub fn main!() -> ExitCode $ Args + Console + FsRead:"],
  },
  {
    title: "A CLI test without real I/O",
    blurb:
      "MemoryFs, MemoryConsole and ScriptedArgs test a real CLI without disk access or host arguments.",
    contrast: "The same application function returns the same output and exit status in its test.",
    example: "wordtop",
    ranges: [
      { from: 'it("counts a file without touching disk or the host\'s arguments"):', lines: 8 },
    ],
    marks: ["$.with(Args=arguments, FsRead=fs, Console=console):"],
  },
  {
    title: "Property tests from a derive",
    blurb:
      "`@derive(Arbitrary)` makes the inputs. It checks the money formatter across generated amounts and signed boundaries.",
    example: "derive",
    ranges: [
      { from: "@derive(Arbitrary, Debug, Eq)", lines: 3 },
      {
        from: 'it_prop("parse undoes print", prop=round_trips) # ← 100 generated Money values',
        lines: 1,
      },
    ],
    marks: [
      "@derive(Arbitrary, Debug, Eq)",
      'it_prop("parse undoes print", prop=round_trips) # ← 100 generated Money values',
    ],
    output: {
      caption: "hd test --seed 42, with zero-padding removed",
      lines: ["input: Money { cents: 0 }"],
      kind: "error",
      source: "comment",
    },
  },
  {
    title: "Contracts: require, ensure",
    blurb:
      "Require positive quantities; ensure that a successful reservation removes exactly that many units.",
    example: "contracts",
    ranges: [
      { from: 'require("an order requests a positive quantity"):', lines: 2 },
      { from: "stock[sku] = before - quantity", lines: 5 },
    ],
    marks: ['ensure("reservation conserves stock"):'],
  },
];

/** Every feature on the home page, in page order. */
export const FEATURES: readonly Feature[] = [...EFFECT_STEPS, DERIVATION, ...STD_FEATURES];

/** The example's text with the feature's variant applied. */
export function featureSource(feature: Feature, examplesDir: string): string {
  const source = readFileSync(join(examplesDir, `${feature.example}.hd`), "utf8");
  if (!feature.variant) {
    return source;
  }
  if (!source.includes(feature.variant.replace)) {
    throw new Error(`landing page: ${feature.example}.hd has no "${feature.variant.replace}"`);
  }
  return source.replace(feature.variant.replace, feature.variant.with);
}

/** The lines of `source` starting at the one whose trimmed text is `from`, dedented. */
function excerpt(source: string, range: Range, file: string): string {
  const lines = source.split("\n");
  const start = lines.findIndex((line) => line.trim() === range.from);
  if (start < 0) {
    throw new Error(`landing page: ${file} has no line "${range.from}"`);
  }
  const picked = lines.slice(start, start + range.lines);
  const indent = Math.min(...picked.map((line) => /^ */.exec(line)![0].length));
  return picked.map((line) => line.slice(indent)).join("\n");
}

export function featureClaims(
  features: readonly Feature[],
  examplesDir: string,
  playgroundUrl: (code: string) => string,
): Claim[] {
  return features.map((feature) => {
    const source = featureSource(feature, examplesDir);
    const file = `examples/${feature.example}.hd`;
    const original = readFileSync(join(examplesDir, `${feature.example}.hd`), "utf8");
    return {
      title: feature.title,
      blurb: feature.blurb,
      contrast: feature.contrast,
      code: feature.ranges.map((range) => excerpt(source, range, file)).join("\n\n"),
      marks: feature.marks,
      links: feature.links,
      output: feature.output,
      href: playgroundUrl(original),
    };
  });
}
