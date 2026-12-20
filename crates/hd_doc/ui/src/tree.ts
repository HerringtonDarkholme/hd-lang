// The module tree keeps its scroll position across pages in the same tab
// (HD_DOC.md I6), and reveals the active module only when it would be off
// screen. Without storage it starts from the top.

const KEY = "hd-doc-side";

export function initTree(): void {
  const side = document.querySelector<HTMLElement>("#side");
  if (!side) {
    return;
  }
  try {
    side.scrollTop = Number(sessionStorage.getItem(KEY) ?? 0);
  } catch {
    // No storage.
  }
  const active = side.querySelector<HTMLElement>(".active");
  if (active) {
    const top = active.offsetTop - side.offsetTop;
    if (top < side.scrollTop || top + active.offsetHeight > side.scrollTop + side.clientHeight) {
      side.scrollTop = top - side.clientHeight / 2;
    }
  }
  // The clicked module takes the active wash at once, so its fade from the
  // hover's mint plays while the next page loads.
  side.addEventListener("click", (event) => {
    const link = (event.target as Element).closest<HTMLAnchorElement>("a[href]");
    if (!link || link.classList.contains("close") || event.defaultPrevented) {
      return;
    }
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
      return;
    }
    side.querySelector(".active")?.classList.remove("active");
    link.classList.add("active");
  });
  addEventListener("pagehide", () => {
    try {
      sessionStorage.setItem(KEY, String(side.scrollTop));
    } catch {
      // No storage.
    }
  });
}
