// Transitional wire adapter for the remaining coverage/rewrite commands.
// All citation scanning and git-history interpretation now live in tools/src/spec_refs.hd.
// Delete this adapter when those final callers move to HD.
import { execFileSync } from "node:child_process";
import { resolve } from "node:path";
import { allRules, type Corpus } from "./spec-corpus.ts";

export interface Citation {
  /** Repository-relative path. */
  readonly file: string;
  readonly line: number;
  readonly id: string;
  /** `anchor` for `#r-<id>` or `r-<id>`, `id` for a bare rule ID. */
  readonly form: "anchor" | "id";
  /** The Markdown file an anchor names, as written; empty when none. */
  readonly target: string;
  readonly area: string;
  /** Whether the line records history, such as "(since retired)". */
  readonly history: boolean;
  readonly text: string;
}

export interface RuleHistory {
  readonly ids: ReadonlySet<string>;
  readonly removedIn: ReadonlyMap<string, string>;
}
export interface RefIndex {
  readonly live: ReadonlyMap<string, string>;
  readonly history: RuleHistory;
  readonly citations: readonly Citation[];
  readonly dead?: readonly DeadCitation[];
}
export interface DeadCitation extends Citation {
  readonly reason: string;
  readonly failing: boolean;
}
export function deadCitations(index: RefIndex): readonly DeadCitation[] {
  if (index.dead === undefined) {
    throw new Error("dead citations need an HD index result");
  }
  return index.dead;
}
interface HistoryWire {
  readonly ids: string[];
  readonly removedIn: [string, string][];
}
interface IndexWire {
  readonly live: [string, string][];
  readonly history: HistoryWire;
  readonly citations: Citation[];
  readonly dead: DeadCitation[];
}
function read(repo: string, input: string, ...args: string[]): unknown {
  // cost: one HD index/history request per still-unported command, no per-file process.
  return JSON.parse(
    execFileSync(
      "bash",
      [resolve(import.meta.dirname, "../../scripts/hd-tools.sh"), "spec-index", repo, ...args],
      { encoding: "utf8", input, timeout: 30_000, maxBuffer: Infinity },
    ),
  );
}
function history(value: HistoryWire): RuleHistory {
  return { ids: new Set(value.ids), removedIn: new Map(value.removedIn) };
}
export function ruleHistory(repo: string, rev = "HEAD"): RuleHistory {
  return history(read(repo, "", "history", rev) as HistoryWire);
}
export function historicalIds(repo: string, rev = "HEAD"): Set<string> {
  return new Set(ruleHistory(repo, rev).ids);
}
export function buildIndex(corpus: Corpus, repo: string): RefIndex {
  const live = Object.fromEntries(
    allRules(corpus).map(({ chapter, rule }) => [rule.id, `spec/${chapter.name}:${rule.line}`]),
  );
  const value = read(repo, JSON.stringify(live)) as IndexWire;
  return {
    live: new Map(value.live),
    history: history(value.history),
    citations: value.citations,
    dead: value.dead,
  };
}
