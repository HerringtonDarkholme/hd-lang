// Keyboard navigation (HD_DOC.md I6): `/` search, `.` the page's filter,
// `j` and `k` the next and previous visible method, `?` this help, Escape
// to dismiss. Single keys never fire while typing, composing or with a
// modifier, and the help dialog can turn them off; the choice is kept in
// localStorage.

import { focusFilter } from "./filter.ts";
import { currentMethod, reveal, visibleMethods } from "./outline.ts";
import { openSearch } from "./search.ts";

const OFF = "hd-doc-keys-off";

function readOn(): boolean {
  try {
    return localStorage.getItem(OFF) === null;
  } catch {
    return true;
  }
}

let enabled = readOn();
let help: HTMLDialogElement | undefined;

function helpDialog(): HTMLDialogElement {
  if (help) {
    return help;
  }
  help = document.createElement("dialog");
  help.id = "guideBox";
  help.setAttribute("aria-label", "Keyboard shortcuts");
  help.innerHTML = `<div class="bar"><h3>Keyboard shortcuts</h3><button type="button">Esc</button></div>
<p><kbd>/</kbd> Search the API · <kbd>.</kbd> Filter this page</p>
<p><kbd>j</kbd> Next method · <kbd>k</kbd> Previous · <kbd>?</kbd> This help</p>
<label><input type="checkbox"> Enable single-key shortcuts</label>`;
  const box = help;
  box.querySelector("button")!.addEventListener("click", () => box.close());
  const toggle = box.querySelector<HTMLInputElement>("input")!;
  toggle.checked = enabled;
  toggle.addEventListener("change", () => {
    enabled = toggle.checked;
    try {
      if (enabled) {
        localStorage.removeItem(OFF);
      } else {
        localStorage.setItem(OFF, "1");
      }
    } catch {
      // No storage: the choice lasts for this page.
    }
  });
  document.body.append(box);
  return box;
}

export function openHelp(): void {
  helpDialog().showModal();
}

function step(direction: 1 | -1): void {
  const rows = visibleMethods();
  if (!rows.length) {
    return;
  }
  const reading = currentMethod();
  const at = reading ? rows.indexOf(reading) : -1;
  const next = rows[Math.min(rows.length - 1, Math.max(0, at + direction))]!;
  history.replaceState(null, "", `#${next.id}`);
  reveal(next.id);
}

/** Single keys act only when on, with no modifier, dialog or text field. */
function listening(event: KeyboardEvent): boolean {
  if (
    event.isComposing ||
    event.altKey ||
    event.ctrlKey ||
    event.metaKey ||
    event.defaultPrevented
  ) {
    return false;
  }
  if (!enabled || document.querySelector("dialog[open]")) {
    return false;
  }
  const target = event.target as HTMLElement;
  return !target.isContentEditable && !target.matches("input, textarea, select");
}

export function initKeys(): void {
  document.addEventListener("keydown", (event) => {
    if (!listening(event)) {
      return;
    }
    const target = event.target as HTMLElement;
    const act = (action: () => void): void => {
      event.preventDefault();
      action();
    };
    switch (event.key) {
      case "/":
        act(openSearch);
        break;
      case "?":
        act(openHelp);
        break;
      case ".":
        if (focusFilter(target)) {
          event.preventDefault();
        }
        break;
      case "j":
        act(() => step(1));
        break;
      case "k":
        act(() => step(-1));
        break;
    }
  });
}
