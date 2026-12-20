// The theme control: system, then the opposite of what the system shows.
// The stylesheet declares every colour with light-dark(), so the control
// only sets `color-scheme` through a class on <html>. The choice is kept in
// localStorage; with no choice the page follows the system.

const KEY = "hd-doc-theme";
const SUN =
  '<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" aria-hidden="true"><path d="M17 12a5 5 0 1 0-10 0 5 5 0 1 0 10 0M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5"/></svg>';

function apply(theme: string | null): void {
  document.documentElement.classList.toggle("dark", theme === "dark");
  document.documentElement.classList.toggle("light", theme === "light");
}

export function initTheme(tools: HTMLElement): void {
  let saved: string | null = null;
  try {
    saved = localStorage.getItem(KEY);
  } catch {
    // No storage.
  }
  apply(saved);
  const button = document.createElement("button");
  button.type = "button";
  button.setAttribute("aria-label", "Toggle theme");
  button.innerHTML = SUN;
  button.addEventListener("click", () => {
    const html = document.documentElement.classList;
    const dark =
      html.contains("dark") ||
      (!html.contains("light") && matchMedia("(prefers-color-scheme: dark)").matches);
    const next = dark ? "light" : "dark";
    apply(next);
    try {
      localStorage.setItem(KEY, next);
    } catch {
      // No storage: the choice lasts for this page.
    }
  });
  tools.prepend(button);
}
