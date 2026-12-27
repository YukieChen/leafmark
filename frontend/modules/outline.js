// Markdown and HTML headings are parsed exclusively in Rust.
import { EditorView } from "../vendor/codemirror-bundle.js";
import { t } from "../i18n.js";
import { state, dom } from "./state.js";

let hooks = {
  getEditorView: () => null,
  setViewMode: () => {},
  updateCursorAndCounts: () => {},
  syncPreviewToEditor: () => {},
};

export function initOutline(deps = {}) {
  hooks = { ...hooks, ...deps };
}

// ---------- Outline / TOC ----------

export function updateActiveOutlineItem(currentLine) {
  if (!dom.outlineList || state.outlineHeadings.length === 0) {
    state.activeOutlineLine = -1;
    return;
  }
  let activeLine = -1;
  for (const h of state.outlineHeadings) {
    if (h.line <= currentLine) {
      activeLine = h.line;
    } else {
      break;
    }
  }
  if (activeLine === state.activeOutlineLine) return;
  state.activeOutlineLine = activeLine;
  const items = dom.outlineList.querySelectorAll(".outline-item");
  for (const el of items) {
    el.classList.toggle("active", Number(el.dataset.line) === activeLine);
  }
}

export function jumpToHeading(heading) {
  const editorView = hooks.getEditorView();
  if (!editorView) return;
  if (state.viewMode === "preview") {
    hooks.setViewMode("split");
  }
  const doc = editorView.state.doc;
  const targetLine = Math.max(1, Math.min(doc.lines, heading.line));
  const pos = doc.line(targetLine).from;
  const html = heading.outline_id !== undefined || heading.id !== undefined;
  editorView.dispatch({
    selection: { anchor: pos },
    effects: html ? [] : EditorView.scrollIntoView(pos, { y: "start" }),
  });
  editorView.focus();
  hooks.updateCursorAndCounts();
  if (html) {
    // CodeMirror's scrollIntoView aligns the caret, not the whole line block.
    const tabId = state.workspace.activeTabId;
    editorView.requestMeasure({
      key: jumpToHeading,
      read(view) {
        if (state.workspace.activeTabId !== tabId || view.state.doc !== doc) return null;
        return view.documentPadding.top + view.lineBlockAt(pos).top;
      },
      write(top) {
        if (top !== null) hooks.syncPreviewToEditor({ heading, editorTop: top });
      },
    });
  }
}

export function renderOutline(headingsInput) {
  if (!dom.outlineList) return;
  const headings = Array.isArray(headingsInput) ? headingsInput : [];
  state.outlineHeadings = headings;
  state.activeOutlineLine = -1;
  dom.outlineList.textContent = "";

  if (headings.length === 0) {
    const empty = document.createElement("div");
    empty.className = "outline-empty";
    empty.textContent = t("outline.empty");
    dom.outlineList.appendChild(empty);
    return;
  }

  const frag = document.createDocumentFragment();
  for (const heading of headings) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "outline-item";
    btn.setAttribute("role", "listitem");
    btn.dataset.line = String(heading.line);
    btn.style.setProperty("--heading-level", String(heading.level));
    btn.textContent = heading.text;
    btn.title = t("outline.itemTitle", {
      level: heading.level,
      line: heading.line,
      text: heading.text,
    });
    btn.addEventListener("click", () => jumpToHeading(heading));
    frag.appendChild(btn);
  }
  dom.outlineList.appendChild(frag);

  const editorView = hooks.getEditorView();
  if (editorView) {
    const pos = editorView.state.selection.main.head;
    const line = editorView.state.doc.lineAt(pos);
    updateActiveOutlineItem(line.number);
  }
}

