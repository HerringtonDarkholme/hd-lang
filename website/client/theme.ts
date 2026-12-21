export const THEME_KEY = "hd-theme";

export function setupTheme(button: Element | null): void {
  if (!button) {
    return;
  }
  const root = document.documentElement;
  try {
    const saved = localStorage.getItem(THEME_KEY);
    if (saved === "dark" || saved === "light") {
      root.dataset.theme = saved;
    }
  } catch {
    // Follow the system when storage is unavailable.
  }
  const dark = () =>
    root.dataset.theme === "dark" ||
    (root.dataset.theme !== "light" && window.matchMedia("(prefers-color-scheme: dark)").matches);
  const label = () => {
    const next = dark() ? "light" : "dark";
    button.setAttribute("aria-label", `Switch to the ${next} theme`);
    button.setAttribute("title", `Switch to the ${next} theme`);
  };
  label();
  button.addEventListener("click", () => {
    const theme = dark() ? "light" : "dark";
    // The two themes cross-fade (owner, 2026-12-21), unless the reader asked
    // for reduced motion or the browser has no view transitions.
    const still = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    const apply = () => {
      root.dataset.theme = theme;
      label();
    };
    if (document.startViewTransition && !still) {
      document.startViewTransition(apply);
    } else {
      apply();
    }
    try {
      localStorage.setItem(THEME_KEY, theme);
    } catch {
      // Storage can be blocked; the choice then lasts for this page only.
    }
    // The framed playground reads the stored choice when it loads; tell it now too.
    for (const frame of document.querySelectorAll("iframe")) {
      try {
        const doc = frame.contentDocument;
        if (doc) {
          doc.documentElement.dataset.theme = theme;
        }
      } catch {
        // A frame from another origin keeps its own theme.
      }
    }
  });
}
