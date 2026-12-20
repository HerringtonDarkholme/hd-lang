// Correlated highlighting (HD_DOC.md I2). A token marked `data-bind` lights
// up every token with the same key in its own signature or example, with a
// translucent pink background. A generic's declaring occurrence carries its
// bound in `data-bound`, so the preview can show the constraints that apply,
// including those of the enclosing implementation.
//
// Borrow sources (the dashed mint underline) need facts from the compiler.
// The pages do not carry them yet, so no source is ever guessed.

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
  for (const lit of document.querySelectorAll(".sameBind")) {
    lit.classList.remove("sameBind");
  }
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
  const escape = (text: string): string => text.replaceAll("&", "&amp;").replaceAll("<", "&lt;");
  return {
    k: "type parameter",
    q: key,
    d: `${escape(key)} &lt; ${bounds.map(escape).join(" &amp; ")}`,
  };
}
