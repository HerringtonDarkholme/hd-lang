// Specification Markdown scanner retained for release rule IDs and the
// website and diagnostic-registry test. Repository reports/checks run in HD.
//
// It is a small line-based block scanner, not a full Markdown parser: it knows
// the constructs the chapters use (headings, fences, paragraphs, list items,
// block quotes, tables, footnotes) and the rule ID marker defined in
// spec/STYLE.md. It imports only Node built-ins.

/** One Markdown block, with its 1-based starting line. */
export interface Block {
  readonly kind: "heading" | "paragraph" | "item" | "quote" | "row" | "code";
  /** Prose text with line breaks folded to spaces; raw source for code. */
  readonly text: string;
  readonly line: number;
  /** A fence's info string; empty for other blocks. */
  readonly info: string;
}

/** A rule ID marker found in the prose. */
interface RuleMarker {
  readonly id: string;
  readonly line: number;
  /** The rule text after the marker, as written. */
  readonly text: string;
}

/** The subdirectory of spec/ that holds the numbered language chapters. */
export const LANG_DIRECTORY = "lang";

/** The subdirectory of spec/ that holds the stdlib chapters. */
export const STD_DIRECTORY = "std";

/** The subdirectory of spec/ that holds the CLI chapters. */
export const CLI_DIRECTORY = "cli";

/**
 * The path under spec/ that a chapter had before task #175 moved the
 * language chapters to spec/lang/ and the CLI chapter to spec/cli/. The rule
 * history tools read older revisions through it; other paths map to themselves.
 */
export function legacyChapterPath(name: string): string {
  if (name.startsWith(`${LANG_DIRECTORY}/`)) {
    return name.slice(LANG_DIRECTORY.length + 1);
  }
  if (name === `${CLI_DIRECTORY}/command-line.md`) {
    return "cli.md";
  }
  return name;
}

/** Rule ID syntax: two or more dot-separated lowercase kebab-case segments. */
export const RULE_ID = /^[a-z][a-z0-9]*(?:-[a-z0-9]+)*(?:\.[a-z][a-z0-9]*(?:-[a-z0-9]+)*)+$/;

/** A marker that opens a block or table cell: `r[` ID `]` and a space. */
const LEADING_MARKER = /^r\[([^\]]*)\](?:\s+|$)/;

const FENCE = /^(\s*)(`{3,}|~{3,})(.*)$/;
const HEADING = /^#{1,6}\s+/;
const ITEM = /^(\s*)(?:[-*+]|\d+[.)])\s+/;
const TABLE_RULE = /^\|?\s*:?-{3,}:?\s*(?:\|\s*:?-{3,}:?\s*)*\|?\s*$/;

function fencedBlock(
  lines: readonly string[],
  start: number,
  fence: RegExpExecArray,
): { block: Block; end: number } {
  const body: string[] = [];
  let end = start + 1;
  for (; end < lines.length; end += 1) {
    const closing = FENCE.exec(lines[end]!);
    if (
      closing &&
      closing[2]![0] === fence[2]![0] &&
      closing[2]!.length >= fence[2]!.length &&
      closing[3]!.trim() === ""
    ) {
      break;
    }
    body.push(lines[end]!);
  }
  return {
    block: {
      kind: "code",
      text: body.join("\n"),
      line: start + 1,
      info: fence[3]!.trim().split(/\s+/, 1)[0] ?? "",
    },
    end,
  };
}

/** Splits a Markdown document into blocks. */
export function blocks(markdown: string): Block[] {
  const lines = markdown.split(/\r?\n/);
  const result: Block[] = [];
  let open: { kind: Block["kind"]; parts: string[]; line: number } | undefined;
  const flush = (): void => {
    if (open) {
      result.push({ kind: open.kind, text: open.parts.join(" "), line: open.line, info: "" });
    }
    open = undefined;
  };
  for (let index = 0; index < lines.length; index += 1) {
    const line = lines[index]!;
    const fence = FENCE.exec(line);
    if (fence) {
      flush();
      const parsed = fencedBlock(lines, index, fence);
      result.push(parsed.block);
      index = parsed.end;
      continue;
    }
    if (line.trim() === "") {
      flush();
      continue;
    }
    if (HEADING.test(line)) {
      flush();
      result.push({ kind: "heading", text: line.replace(HEADING, ""), line: index + 1, info: "" });
      continue;
    }
    if (line.trimStart().startsWith("|")) {
      flush();
      if (!TABLE_RULE.test(line.trim())) {
        result.push({ kind: "row", text: line.trim(), line: index + 1, info: "" });
      }
      continue;
    }
    const quote = /^\s*>\s?(.*)$/.exec(line);
    if (quote) {
      if (open?.kind !== "quote") {
        flush();
        open = { kind: "quote", parts: [], line: index + 1 };
      }
      if (quote[1]!.trim() === "") {
        // A blank quoted line separates paragraphs inside one quote.
        flush();
        open = { kind: "quote", parts: [], line: index + 2 };
      } else {
        open.parts.push(quote[1]!.trim());
      }
      continue;
    }
    const item = ITEM.exec(line);
    if (item) {
      flush();
      open = { kind: "item", parts: [line.slice(item[0].length).trim()], line: index + 1 };
      continue;
    }
    if (!open) {
      open = { kind: "paragraph", parts: [], line: index + 1 };
    }
    open.parts.push(line.trim());
  }
  flush();
  return result.filter((block) => block.kind === "code" || block.text.trim() !== "");
}

/** The cells of a table row, trimmed. */
export function cells(row: string): string[] {
  return row
    .replace(/^\|/, "")
    .replace(/\|$/, "")
    .split(/(?<!\\)\|/)
    .map((cell) => cell.trim());
}

const INLINE_CODE = /(`+)(?:(?!\1).)+?\1/g;

/** Replaces inline code spans with a one-word placeholder. */
function withoutInlineCode(text: string): string {
  return text.replaceAll(INLINE_CODE, "CODE");
}

interface MarkerScan {
  readonly markers: RuleMarker[];
  /** Problems with marker syntax or placement, as `line: message`. */
  readonly problems: string[];
}

/**
 * Finds rule ID markers. A marker must open a paragraph, list item, quote, or
 * table cell; one anywhere else in prose is reported, as is a malformed ID.
 */
export function ruleMarkers(all: readonly Block[]): MarkerScan {
  const markers: RuleMarker[] = [];
  const problems: string[] = [];
  const consider = (text: string, line: number): void => {
    const lead = LEADING_MARKER.exec(text);
    if (lead) {
      const id = lead[1]!;
      if (!RULE_ID.test(id)) {
        problems.push(`${line}: malformed rule ID r[${id}]`);
      } else {
        markers.push({ id, line, text: text.slice(lead[0].length).trim() });
      }
    }
    const rest = withoutInlineCode(lead ? text.slice(lead[0].length) : text);
    for (const stray of rest.matchAll(/(?<![\w\]])r\[([^\]\s]*)\]/g)) {
      problems.push(
        `${line}: rule ID marker r[${stray[1]}] must open a paragraph, list item, or table cell`,
      );
    }
  };
  for (const block of all) {
    if (block.kind === "code" || block.kind === "heading") {
      continue;
    }
    if (block.kind === "row") {
      for (const cell of cells(block.text)) {
        consider(cell, block.line);
      }
    } else {
      consider(block.text, block.line);
    }
  }
  return { markers, problems };
}

/** Error, warning, and boundary codes from spec/README.md, and panic codes from chapter 06. */
export function knownCodes(readme: string, controlFlow: string): Set<string> {
  const codes = new Set<string>();
  for (const line of readme.split("\n")) {
    const row = /^\| (Error[^|]*|Warning|Lint finding[^|]*|Boundary failure) \| (.*) \|$/.exec(
      line,
    );
    if (row) {
      for (const match of row[2]!.matchAll(/`([a-z0-9-]+)`/g)) {
        codes.add(match[1]!);
      }
    }
  }
  const panics = /Stable panic categories are exactly([\s\S]*?)\.\s/.exec(controlFlow);
  if (panics) {
    for (const match of panics[1]!.matchAll(/`([a-z0-9-]+)`/g)) {
      codes.add(match[1]!);
    }
  }
  return codes;
}

/** The HTML id the website gives rule `id`, and the fragment that cites it. */
export function ruleIdAnchor(id: string): string {
  return `r-${id}`;
}

/** Whether a code block is an error example: a line ends in `# error` or `# error: CODE`. */
export function isErrorExample(code: string): boolean {
  return /#\s*error(?::\s*[a-z0-9-]+)?\s*$/m.test(code);
}
