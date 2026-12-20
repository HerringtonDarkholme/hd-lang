// Listeners on window or document that belong to the page being read take
// this signal. A soft navigation (nav.ts) aborts them before the next page's
// behaviors start, so no listener outlives its page.

let controller = new AbortController();

export function page(): AbortSignal {
  return controller.signal;
}

export function nextPage(): void {
  controller.abort();
  controller = new AbortController();
}
