// The doc page's motion (owner, 2026-12-21): one easing and three
// durations, the same as style.css's --motion-* tokens. Every change of
// state that moves, opens or replaces content eases; a reader who asks for
// reduced motion gets every change at once.

/** The reader asked for reduced motion. */
export const still = matchMedia("(prefers-reduced-motion: reduce)");

const [X1, Y1, X2, Y2] = [0.2, 0, 0, 1];

/** Enter and move: fast out of the start, slow into place. */
export const EASE = `cubic-bezier(${X1}, ${Y1}, ${X2}, ${Y2})`;

/** The longest scroll a jump takes, however far it goes (owner, 2026-12-21). */
export const GLIDE_MS = 500;

/** A layout move, in milliseconds: Show all code, Signatures only, the rail. */
export const MOVE_MS = 240;

export const MOVE: KeyframeAnimationOptions = { duration: MOVE_MS, easing: EASE };

/** Whether `element` should animate now. */
export function moving(element: Element): boolean {
  return !still.matches && typeof element.animate === "function";
}

/** EASE at `time` in [0, 1]: Newton's method on the curve's x, then its y. */
function eased(time: number): number {
  const point = (first: number, second: number, along: number): number =>
    3 * first * along * (1 - along) ** 2 + 3 * second * along ** 2 * (1 - along) + along ** 3;
  let along = time;
  for (let round = 0; round < 8; round++) {
    const slope =
      3 * X1 * (1 - along) ** 2 + 6 * (X2 - X1) * along * (1 - along) + 3 * (1 - X2) * along ** 2;
    if (Math.abs(slope) < 1e-6) {
      break;
    }
    along = Math.min(1, Math.max(0, along - (point(X1, X2, along) - time) / slope));
  }
  return point(Y1, Y2, along);
}

let gliding = 0;

/**
 * Scrolls the page to `top` along EASE, in at most GLIDE_MS: a short hop
 * is quicker, a long jump still ends within GLIDE_MS. The browser's own
 * smooth scroll grows with distance and takes seconds on a long page. A
 * reader who asked for less motion jumps at once. Returns the duration.
 */
export function glide(top: number): number {
  cancelAnimationFrame(gliding);
  const from = scrollY;
  const distance = top - from;
  const duration = still.matches ? 0 : Math.min(GLIDE_MS, 200 + Math.abs(distance) / 10);
  if (duration === 0 || Math.abs(distance) < 2) {
    scrollTo({ top, behavior: "instant" });
    return 0;
  }
  const start = performance.now();
  const step = (now: number): void => {
    const time = Math.min(1, (now - start) / duration);
    scrollTo({ top: from + distance * eased(time), behavior: "instant" });
    gliding = time < 1 ? requestAnimationFrame(step) : 0;
  };
  gliding = requestAnimationFrame(step);
  return duration;
}

// The reader's own scroll takes over from a glide.
for (const event of ["wheel", "touchstart"]) {
  addEventListener(event, () => cancelAnimationFrame(gliding), { passive: true });
}
