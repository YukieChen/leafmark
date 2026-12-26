import { t } from "../i18n.js";
import { dom, state } from "./state.js";
import { quickMatches } from "./quick-open.js";

let hooks;
let matches = [];
let current = -1;

function choose(item) {
  if (!item) return;
  dom.quickOpen.close();
  if (item.tabId != null) hooks.selectTab(item.tabId);
  else hooks.openPath(item.path);
}

function select(index) {
  if (!matches.length) return;
  const rows = dom.quickResults.children;
  rows[current]?.setAttribute("aria-selected", "false");
  current = (index + matches.length) % matches.length;
  const row = rows[current];
  row.setAttribute("aria-selected", "true");
  dom.quickInput.setAttribute("aria-activedescendant", row.id);
  row.scrollIntoView({ block: "nearest" });
}

export function renderMatches() {
  matches = quickMatches(state.workspace.tabs, hooks.getFiles(), dom.quickInput.value);
  current = -1;
  dom.quickInput.removeAttribute("aria-activedescendant");
  const rows = document.createDocumentFragment();
  for (const [index, item] of matches.entries()) {
    const row = document.createElement("div");
    row.id = `quick-option-${index}`;
    row.setAttribute("role", "option");
    row.setAttribute("aria-selected", "false");
    row.title = item.path || item.name;
    const label = document.createElement("span");
    label.textContent = item.name;
    if (item.location && item.location !== item.name) {
      const path = document.createElement("small");
      path.textContent = item.location;
      label.append(path);
    }
    row.append(label);
    if (item.tabId != null) {
      const badge = document.createElement("small");
      badge.textContent = t("quick.opened");
      row.append(badge);
    }
    row.onclick = () => choose(item);
    rows.append(row);
  }
  if (!matches.length) {
    const empty = document.createElement("div");
    empty.className = "outline-empty";
    empty.textContent = t("quick.empty");
    rows.append(empty);
  }
  dom.quickResults.replaceChildren(rows);
  select(0);
}

export function openQuickOpen() {
  dom.quickInput.value = "";
  dom.quickOpen.showModal();
  renderMatches();
  dom.quickInput.focus();
}

export function handleQuickKey(event) {
  if (event.isComposing) return;
  switch (event.key) {
    case "Escape":
      event.stopImmediatePropagation();
      dom.quickOpen.close();
      break;
    case "ArrowDown": select(current + 1); break;
    case "ArrowUp": select(current - 1); break;
    case "Enter": choose(matches[current]); break;
    default:
      if (!(event.ctrlKey || event.metaKey) || !["e", "p"].includes(event.key.toLowerCase())) return;
  }
  event.preventDefault();
}

export function initQuickOpen(deps) {
  hooks = deps;
  dom.quickInput.oninput = renderMatches;
  dom.quickOpen.onclick = event => {
    if (event.target !== dom.quickOpen) return;
    const rect = dom.quickOpen.getBoundingClientRect();
    if (event.clientX < rect.left || event.clientX > rect.right ||
        event.clientY < rect.top || event.clientY > rect.bottom) dom.quickOpen.close();
  };
}
