// Editor states: one CodeMirror state per project file, so each file keeps
// its own undo history, selection, and diagnostics.

import { basicSetup } from "codemirror";
import { indentWithTab } from "@codemirror/commands";
import { setDiagnostics, type Diagnostic as LintDiagnostic } from "@codemirror/lint";
import { EditorState, Prec, type Extension, type Text } from "@codemirror/state";
import { EditorView, hoverTooltip, keymap } from "@codemirror/view";

import type { WireCompletion } from "./compiler-wire.ts";
import { hd } from "./hd-language.ts";
import type { RunDiagnostic } from "./runner.ts";

interface EditorCallbacks {
  readonly run: () => void;
  readonly check: () => void;
  readonly changed: () => void;
  /**
   * What the name at a 0-based line and UTF-16 character refers to, as the
   * language server's Markdown (`textDocument/hover`), or null.
   */
  readonly hover?: (line: number, character: number) => Promise<string | null>;
  /**
   * The names that may be written at a 0-based line and UTF-16 character,
   * as the language server offers them (`textDocument/completion`).
   */
  readonly complete?: (line: number, character: number) => Promise<readonly WireCompletion[]>;
  /**
   * The documentation of an item `complete` offered, as the language
   * server's Markdown (`completionItem/resolve`), or null.
   */
  readonly resolve?: (item: WireCompletion) => Promise<string | null>;
}

/**
 * The parts of @codemirror/autocomplete's context and result a completion
 * source uses; basicSetup's autocompletion calls the source through the
 * language data's `autocomplete`.
 */
interface CompletionContext {
  readonly state: EditorState;
  readonly pos: number;
  readonly explicit: boolean;
  matchBefore(expr: RegExp): { from: number; to: number; text: string } | null;
}

interface CompletionResult {
  readonly from: number;
  readonly options: readonly {
    label: string;
    type?: string;
    detail?: string;
    /** Asked for only when the item is selected: its documentation. */
    info?: () => Promise<Node | null>;
  }[];
  readonly validFor: RegExp;
}

/** A completion's kind as CodeMirror's icon type; an item has none of its own. */
const COMPLETION_TYPES: Partial<Record<WireCompletion["kind"], string>> = {
  local: "variable",
  method: "method",
  field: "property",
  module: "namespace",
};

const WORD = /[\p{ID_Continue}_]*$/u;

const theme = EditorView.theme({
  "&": { height: "100%", backgroundColor: "var(--editor-bg)", color: "var(--fg)" },
  ".cm-scroller": { fontFamily: "var(--mono)", lineHeight: "1.55" },
  ".cm-content": { caretColor: "var(--fg)" },
  ".cm-cursor, .cm-dropCursor": { borderLeftColor: "var(--fg)" },
  ".cm-gutters": {
    backgroundColor: "var(--editor-bg)",
    color: "var(--muted)",
    borderRight: "1px solid var(--border)",
  },
  ".cm-activeLine": { backgroundColor: "var(--active-line)" },
  ".cm-activeLineGutter": { backgroundColor: "var(--active-line)" },
  "&.cm-focused .cm-selectionBackground, .cm-selectionBackground, .cm-content ::selection": {
    backgroundColor: "var(--selection)",
  },
  ".cm-tooltip": {
    backgroundColor: "var(--panel-bg)",
    color: "var(--fg)",
    border: "1px solid var(--border)",
  },
  ".cm-panels": { backgroundColor: "var(--panel-bg)", color: "var(--fg)" },
  ".cm-hd-hover": { maxWidth: "60ch", padding: "4px 8px" },
  ".cm-hd-hover pre": { margin: "0", fontFamily: "var(--mono)", whiteSpace: "pre-wrap" },
  ".cm-hd-hover p": { margin: "6px 0 0", whiteSpace: "pre-wrap" },
});

export function editorExtensions(callbacks: EditorCallbacks): Extension {
  // One object for every position: the autocompletion tells its sources
  // apart by identity, and a new one per lookup restarts its query forever.
  const completion = [{ autocomplete: completionSource(callbacks) }];
  return [
    Prec.highest(
      keymap.of([
        // Ctrl+Enter and Cmd+Enter run on every platform; with Shift they check.
        { key: "Mod-Enter", run: () => (callbacks.run(), true) },
        { key: "Ctrl-Enter", run: () => (callbacks.run(), true) },
        { key: "Shift-Mod-Enter", run: () => (callbacks.check(), true) },
        { key: "Shift-Ctrl-Enter", run: () => (callbacks.check(), true) },
      ]),
    ),
    basicSetup,
    hd(),
    EditorState.tabSize.of(4),
    keymap.of([indentWithTab]),
    theme,
    EditorView.contentAttributes.of({ "aria-label": "hd source" }),
    EditorState.languageData.of(() => completion),
    hoverTooltip(async (view, pos) => {
      const line = view.state.doc.lineAt(pos);
      const markdown = await callbacks.hover?.(line.number - 1, pos - line.from);
      if (!markdown) {
        return null;
      }
      return { pos, above: true, create: () => ({ dom: hoverDom(markdown) }) };
    }),
    EditorView.updateListener.of((update) => {
      if (update.docChanged) {
        callbacks.changed();
      }
    }),
  ];
}

/**
 * A hover's Markdown as the tooltip shows it: each fenced code block (the
 * signature or type) as code, each other paragraph (the doc) as text.
 */
export function hoverDom(markdown: string): HTMLElement {
  const dom = document.createElement("div");
  dom.className = "cm-hd-hover";
  const parts = markdown.split(/^```[a-z]*\n?/m);
  parts.forEach((part, i) => {
    const text = part.trim();
    if (!text) {
      return;
    }
    const element = document.createElement(i % 2 === 1 ? "pre" : "p");
    element.textContent = text;
    dom.append(element);
  });
  return dom;
}

/** The document offset of a 1-based line and column, clamped into `doc`. */
export function offsetOf(doc: Text, line: number, column: number): number {
  const target = doc.line(Math.min(Math.max(1, line), doc.lines));
  return target.from + Math.min(Math.max(0, column - 1), target.length);
}

/** Run diagnostics as editor lint diagnostics over `doc`. */
export function lintDiagnostics(
  doc: Text,
  diagnostics: readonly RunDiagnostic[],
): LintDiagnostic[] {
  return diagnostics.map((diagnostic) => {
    const from = offsetOf(doc, diagnostic.line, diagnostic.column);
    let to = offsetOf(doc, diagnostic.endLine, diagnostic.endColumn);
    if (to <= from) {
      to = Math.min(doc.lineAt(from).to, from + 1);
    }
    return {
      from,
      to,
      severity: diagnostic.severity,
      source: diagnostic.code,
      message: diagnostic.message,
    };
  });
}

/** `state` with its diagnostics replaced. */
export function withDiagnostics(
  state: EditorState,
  diagnostics: readonly RunDiagnostic[],
): EditorState {
  return state.update(setDiagnostics(state, lintDiagnostics(state.doc, diagnostics))).state;
}

/**
 * The completion source: after a `.`, once a name is begun, or on request
 * (Ctrl+Space), the names the language server offers there.
 */
function completionSource(
  callbacks: EditorCallbacks,
): (context: CompletionContext) => Promise<CompletionResult | null> {
  return async (context: CompletionContext): Promise<CompletionResult | null> => {
    const word = context.matchBefore(WORD);
    const from = word?.from ?? context.pos;
    const dot = context.state.sliceDoc(from - 1, from) === ".";
    if (!callbacks.complete || (!context.explicit && !dot && from === context.pos)) {
      return null;
    }
    const line = context.state.doc.lineAt(context.pos);
    const items = await callbacks.complete(line.number - 1, context.pos - line.from);
    if (items.length === 0) {
      return null;
    }
    return {
      from,
      options: items.map((item) => ({
        label: item.label,
        type: COMPLETION_TYPES[item.kind],
        detail: item.detail ?? undefined,
        info:
          item.key && callbacks.resolve
            ? async () => {
                const markdown = await callbacks.resolve?.(item);
                return markdown ? hoverDom(markdown) : null;
              }
            : undefined,
      })),
      validFor: /^[\p{ID_Continue}_]*$/u,
    };
  };
}
