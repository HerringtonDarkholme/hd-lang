/**
 * Gives every code block a Copy button. It shares a row with the block's Try in
 * REPL or playground link; a plain ```text block gets a wrapper to hold it.
 */
function setupCopy() {
  if (!navigator.clipboard) {
    return;
  }
  for (const pre of document.querySelectorAll("main pre.code, .std-doc .trait-sig")) {
    if (pre.closest(".code-window, .claim") || pre.matches(".all-code")) {
      continue;
    }
    // An example with hidden setup holds both forms of its code; Copy
    // copies the form on screen.
    const example = pre.parentElement?.closest(".example");
    let block = example ?? pre.parentElement;
    if (example) {
      block.classList.add("code-block");
    } else if (!block?.classList.contains("code-block")) {
      block = document.createElement("div");
      block.className = "code-block";
      pre.replaceWith(block);
      block.append(pre);
    }
    const actions = document.createElement("div");
    actions.className = "code-actions";
    const copy = document.createElement("button");
    copy.type = "button";
    copy.className = "copy-button";
    copy.textContent = "Copy";
    copy.setAttribute("aria-label", "Copy the code");
    copy.addEventListener("click", async () => {
      try {
        const shown = example ? example.querySelector("pre:not([hidden])") : pre;
        const text = pre.matches(".trait-sig")
          ? [...pre.querySelectorAll("pre")].map((block) => block.textContent).join("\n")
          : shown.textContent;
        await navigator.clipboard.writeText(text ?? "");
        copy.textContent = "Copied";
        copy.dataset.copied = "";
      } catch {
        copy.textContent = "Failed";
      }
      setTimeout(() => {
        copy.textContent = "Copy";
        delete copy.dataset.copied;
      }, 1500);
    });
    const tryLink = block.querySelector(":scope > .try-link");
    if (tryLink) {
      actions.append(tryLink);
    }
    if (example) {
      actions.append(showAll(example));
    }
    actions.append(copy);
    block.append(actions);
  }
}

/** The button that shows an example's hidden setup, and hides it again. */
function showAll(example) {
  const [short, all] = example.querySelectorAll(":scope > pre");
  const button = document.createElement("button");
  button.type = "button";
  button.className = "show-all";
  button.textContent = "Show all code";
  button.setAttribute("aria-expanded", "false");
  button.addEventListener("click", () => {
    const open = all.hidden;
    all.hidden = !open;
    short.hidden = open;
    button.textContent = open ? "Hide setup" : "Show all code";
    button.setAttribute("aria-expanded", String(open));
  });
  return button;
}

function setupMethods() {
  for (const input of document.querySelectorAll(".method-tools input")) {
    const section = input.closest(".item");
    const rows = [...section.querySelectorAll("[data-method]")];
    const empty = section.querySelector(".no-methods");
    input.hidden = false;
    const filter = () => {
      const query = input.value.trim().toLowerCase();
      let count = 0;
      for (const row of rows) {
        row.hidden = !row.dataset.method.toLowerCase().includes(query);
        if (!row.hidden) {
          count++;
        }
      }
      section.querySelector(".method-tools span").textContent = String(count);
      empty.hidden = count !== 0;
    };
    input.addEventListener("input", filter);
    filter();
  }

  // A search result or an outline link can point into a filtered list.
  const reveal = (target) => {
    if (!target) {
      return;
    }
    if (target.closest("[data-method][hidden]")) {
      const input = target.closest(".item").querySelector(".method-tools input");
      input.value = "";
      input.dispatchEvent(new Event("input"));
      target.scrollIntoView();
    }
  };
  document.addEventListener("click", (event) => {
    const hash = event.target.closest("a")?.hash;
    if (hash) {
      reveal(document.getElementById(hash.slice(1)));
    }
  });
  const revealHash = () => reveal(document.querySelector(".std-doc :target"));
  window.addEventListener("hashchange", revealHash);
  revealHash();
}

function setupOutline() {
  const links = [...document.querySelectorAll(".toc a")];
  if (links.length === 0 || !("IntersectionObserver" in window)) {
    return;
  }
  const byId = new Map(links.map((link, index) => [decodeURIComponent(link.hash.slice(1)), index]));
  let active;
  const visible = new Set();
  const observer = new IntersectionObserver(
    (records) => {
      for (const record of records) {
        if (record.isIntersecting) {
          visible.add(record.target.id);
        } else {
          visible.delete(record.target.id);
        }
      }
      // cost: inspect just the headings in the observer band, in outline order.
      let first = links.length;
      for (const id of visible) {
        first = Math.min(first, byId.get(id));
      }
      const current = links[first];
      if (current && current !== active) {
        active?.classList.remove("active");
        active = current;
        current.classList.add("active");
        const group = current.closest(".outline-type");
        if (group && !group.open) {
          for (const other of document.querySelectorAll(".outline-type[open]")) {
            other.open = other.contains(group);
          }
          group.open = true;
          const parent = group.parentElement.closest(".outline-type");
          if (parent) {
            parent.open = true;
          }
        }
        const more = current.closest(".all-methods");
        if (more) {
          more.open = true;
        }
      }
    },
    { rootMargin: "0px 0px -70% 0px" },
  );
  for (const id of byId.keys()) {
    const heading = document.getElementById(id);
    if (heading) {
      observer.observe(heading);
    }
  }
}

/**
 * An item has its own page; a module page keeps the old `#Item` and
 * `#Item.member` anchors on its index rows, and sends them on to the
 * item's page.
 */
function followItemAnchor() {
  const id = decodeURIComponent(location.hash.slice(1));
  const head = id.split(".")[0];
  const link = head && document.getElementById(head)?.closest(".entries > li[id]")?.querySelector("a");
  if (link) {
    location.replace(link.href + (id === head ? "" : "#" + encodeURIComponent(id)));
  }
}

/**
 * The theme toggle: the choice is stored under the website's key, so the
 * site and every `hd doc` page keep one theme.
 */
function setupTheme() {
  const button = document.querySelector(".top .theme-toggle");
  if (!button) {
    return;
  }
  const root = document.documentElement;
  try {
    const stored = localStorage.getItem("hd-theme");
    if (stored === "light" || stored === "dark") {
      root.dataset.theme = stored;
    }
  } catch {
    // Storage can be blocked; the page then follows the system theme.
  }
  const dark = () =>
    root.dataset.theme === "dark" ||
    (root.dataset.theme !== "light" && window.matchMedia("(prefers-color-scheme: dark)").matches);
  button.hidden = false;
  button.addEventListener("click", () => {
    const theme = dark() ? "light" : "dark";
    root.dataset.theme = theme;
    try {
      localStorage.setItem("hd-theme", theme);
    } catch {
      // Storage can be blocked; the choice then lasts for this page only.
    }
  });
}

followItemAnchor();
setupTheme();
window.addEventListener("hashchange", followItemAnchor);
setupCopy();
setupOutline();
if (document.querySelector(".std-doc")) {
  setupMethods();
}
