// The website supplies its own search. Standalone pages search local anchors.
const search = document.querySelector(".top input");
const results = document.querySelector(".doc-results");
const entries = [...document.querySelectorAll(".outline a, .entries > li > a, .side a")].map(
  (link) => ({
    name: link.hash ? decodeURIComponent(link.hash.slice(1)) : link.textContent,
    href: link.getAttribute("href"),
  }),
);
search.hidden = false;
search.addEventListener("input", () => {
  const query = search.value.trim().toLowerCase();
  results.replaceChildren();
  results.hidden = !query;
  if (!query) {
    return;
  }
  for (const entry of entries) {
    if (!entry.name.toLowerCase().includes(query)) {
      continue;
    }
    const link = document.createElement("a");
    link.href = entry.href;
    link.textContent = entry.name;
    results.append(link);
  }
  if (!results.firstChild) {
    results.textContent = "No matches";
  }
});
document.addEventListener("keydown", (event) => {
  if (
    event.key === "/" &&
    !event.ctrlKey &&
    !event.metaKey &&
    !event.altKey &&
    !event.target.closest("input, textarea, [contenteditable]")
  ) {
    event.preventDefault();
    search.focus();
    search.select();
  } else if (event.key === "Escape") {
    results.hidden = true;
    search.blur();
  } else if (event.key === "Enter" && event.target === search && !results.hidden) {
    results.querySelector("a")?.click();
  }
});
document.addEventListener("click", (event) => {
  if (event.target !== search) {
    results.hidden = true;
  }
});
