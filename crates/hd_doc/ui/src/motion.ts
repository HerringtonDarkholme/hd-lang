// The doc page's motion (owner, 2026-12-21): one easing and three
// durations, the same as style.css's --motion-* tokens. Every change of
// state that moves, opens or replaces content eases; a reader who asks for
// reduced motion gets every change at once.

/** The reader asked for reduced motion. */
export const still = matchMedia("(prefers-reduced-motion: reduce)");

/** Enter and move: fast out of the start, slow into place. */
export const EASE = "cubic-bezier(0.2, 0, 0, 1)";

/** A layout move, in milliseconds: Show all code, Signatures only, the rail. */
export const MOVE_MS = 240;

export const MOVE: KeyframeAnimationOptions = { duration: MOVE_MS, easing: EASE };

/** Whether `element` should animate now. */
export function moving(element: Element): boolean {
  return !still.matches && typeof element.animate === "function";
}
