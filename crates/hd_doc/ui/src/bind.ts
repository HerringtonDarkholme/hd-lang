// Correlated highlighting (HD_DOC.md I2). A token marked `data-bind` lights
// up every token with the same key in its own signature or example, with a
// translucent pink background. A generic's declaring occurrence carries its
// bound in `data-bound`, so the preview can show the constraints that apply,
// including those of the enclosing implementation.
//
// The page data gives each local its type and borrow range. Its preview names the
// type and the source, which gets a dashed mint underline. Without the
// compiler's facts nothing is shown, and no source is ever guessed.

import { highlightSource } from "./facts.ts";
import type { Sym } from "./data.ts";

const SCOPE = "pre, code";

export function scopeOf(token: Element): Element | null {
  return token.closest(SCOPE);
}

export function lightUp(token: HTMLElement): void {
  clearLights();
  const key = token.dataset.bind;
  const scope = scopeOf(token);
  if (!key || !scope) {
    return;
  }
  for (const same of scope.querySelectorAll<HTMLElement>("[data-bind]")) {
    if (same.dataset.bind === key) {
      same.classList.add("sameBind");
    }
  }
}

export function clearLights(): void {
  for (const lit of document.querySelectorAll(".sameBind, .borrowSource")) {
    lit.classList.remove("sameBind", "borrowSource");
  }
}

const escape = (text: string): string => text.replaceAll("&", "&amp;").replaceAll("<", "&lt;");

/** The preview of a local: its type, and the place it borrows from, underlined. */
export function describeLocal(token: HTMLElement): Sym | undefined {
  const key = token.dataset.bind;
  const type = token.dataset.type;
  const scope = scopeOf(token);
  if (!key || !type || !scope) {
    return undefined;
  }
  const from = highlightSource(token, scope);
  return {
    k: "local",
    q: token.dataset.name ?? token.textContent ?? key,
    d: type,
    ...(from ? { s: `<p>↳ Borrows from <code>${escape(from)}</code></p>` } : {}),
  };
}

/**
 * The preview of a generic parameter: its bounds here and in the enclosing
 * impl. An unbounded parameter has no facts beyond its name, so it gets
 * highlighting only.
 */
export function describeGeneric(token: HTMLElement): Sym | undefined {
  const key = token.dataset.bind;
  if (!key || !token.classList.contains("generic")) {
    return undefined;
  }
  const scopes = [
    scopeOf(token),
    token.closest(".implBlock")?.querySelector(":scope > .grouphead code"),
  ];
  const bounds: string[] = [];
  for (const scope of scopes) {
    for (const decl of scope?.querySelectorAll<HTMLElement>("[data-bound]") ?? []) {
      if (decl.dataset.bind === key && decl.dataset.bound && !bounds.includes(decl.dataset.bound)) {
        bounds.push(decl.dataset.bound);
      }
    }
  }
  if (!bounds.length) {
    return undefined;
  }
  return {
    k: "type parameter",
    q: key,
    d: `${key} < ${bounds.join(" & ")}`,
    h: [[0, key.length, "generic"]],
  };
}
