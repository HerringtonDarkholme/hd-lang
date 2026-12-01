// Lean chapter rule-ID reader retained for release tooling. Markdown and
// legacy-layout parsing stay shared with spec-prose; chapter report and
// comparison logic live in tools/src/rule_inventory.hd.
import { execFileSync } from "node:child_process";
import { readFileSync, readdirSync } from "node:fs";
import { resolve } from "node:path";
import {
  blocks,
  ruleMarkers,
  CLI_DIRECTORY,
  LANG_DIRECTORY,
  legacyChapterPath,
  STD_DIRECTORY,
} from "./spec-prose.ts";

export const SPEC_ROOT = resolve(import.meta.dirname, "..");
export const REPO_ROOT = resolve(SPEC_ROOT, "..");
interface Rule {
  readonly id: string;
}
export interface Chapter {
  readonly name: string;
  readonly rules: readonly Rule[];
}
export interface Corpus {
  readonly chapters: readonly Chapter[];
}

/** How a corpus reads the spec: the names in a directory under spec/, and one file's text. */
interface SpecReader {
  /** The file names in `directory`, relative to spec/ ("." is spec/ itself); [] when it is missing. */
  readonly list: (directory: string) => string[];
  /** A file's text, by its path under spec/; "" when it is missing. */
  readonly read: (name: string) => string;
}

function directoryReader(specRoot: string): SpecReader {
  return {
    list: (directory) => {
      try {
        // cost: one listing per call; callers list the fixed spec tier directories once per run.
        return readdirSync(resolve(specRoot, directory));
      } catch {
        return [];
      }
    },
    read: (name) => {
      try {
        return readFileSync(resolve(specRoot, name), "utf8");
      } catch {
        return "";
      }
    },
  };
}

/** Reads spec/ as git revision `rev` has it. Throws when git cannot resolve `rev`. */
function gitReader(repoRoot: string, rev: string): SpecReader {
  const git = (...args: string[]): string =>
    execFileSync("git", ["-C", repoRoot, ...args], {
      encoding: "utf8",
      maxBuffer: 1 << 28,
      stdio: ["ignore", "pipe", "ignore"],
    });
  git("rev-parse", "--verify", "--quiet", `${rev}^{commit}`);
  return {
    list: (directory) => {
      const path = directory === "." ? "spec/" : `spec/${directory}/`;
      try {
        return git("ls-tree", "--name-only", rev, path)
          .split("\n")
          .filter((line) => line !== "")
          .map((line) => line.slice(path.length));
      } catch {
        return [];
      }
    },
    read: (name) => {
      try {
        return git("show", `${rev}:spec/${name}`);
      } catch {
        return "";
      }
    },
  };
}

/**
 * A reader for a revision from before task #175, which kept the language
 * chapters and cli.md directly in spec/. It serves each chapter at its
 * current path, as `lang/08-data-and-enums.md` or `cli/command-line.md`, so
 * a rule keeps its chapter across the move. A current layout reads as is.
 */
function currentLayout(reader: SpecReader): SpecReader {
  const top = reader.list(".");
  if (top.includes(LANG_DIRECTORY)) {
    return reader;
  }
  return {
    list: (directory) => {
      if (directory === LANG_DIRECTORY) {
        return top.filter((name) => /^\d\d-.*\.md$/.test(name));
      }
      if (directory === CLI_DIRECTORY) {
        return top.includes("cli.md") ? ["command-line.md"] : [];
      }
      return reader.list(directory);
    },
    read: (name) => reader.read(legacyChapterPath(name)),
  };
}

/**
 * The chapter paths under `specRoot`: the numbered language chapters in
 * spec/lang/, then spec/std/ and spec/cli/, each without its README.
 */
export function chapterNames(specRoot: string, reader = directoryReader(specRoot)): string[] {
  const list = (directory: string): string[] =>
    reader
      .list(directory)
      .filter((name) => name.endsWith(".md") && name !== "README.md")
      .sort()
      .map((name) => `${directory}/${name}`);
  return [
    ...list(LANG_DIRECTORY).filter((name) => /^[^/]+\/\d\d-.*\.md$/.test(name)),
    ...list(STD_DIRECTORY),
    ...list(CLI_DIRECTORY),
  ];
}

/** Loads only the rule IDs and chapter names the release notes consume. */
export function loadCorpus(specRoot = SPEC_ROOT, given = directoryReader(specRoot)): Corpus {
  const reader = currentLayout(given);
  return {
    chapters: chapterNames(specRoot, reader).map((name) => ({
      name,
      rules: ruleMarkers(blocks(reader.read(name))).markers.map((rule) => ({ id: rule.id })),
    })),
  };
}

export function loadCorpusAt(repoRoot: string, rev: string): Corpus {
  return loadCorpus(`${rev}:spec`, gitReader(repoRoot, rev));
}

export function allRules(corpus: Corpus): { chapter: Chapter; rule: Rule }[] {
  return corpus.chapters.flatMap((chapter) => chapter.rules.map((rule) => ({ chapter, rule })));
}
