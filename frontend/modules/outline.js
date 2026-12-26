// leafmark — Markdown Outline / TOC (ES Module)
import { EditorView } from "../vendor/codemirror-bundle.js";
import { t } from "../i18n.js";
import { state, dom } from "./state.js";

let hooks = {
  getEditorView: () => null,
  setViewMode: () => {},
  updateCursorAndCounts: () => {},
};

export function initOutline(deps = {}) {
  hooks = { ...hooks, ...deps };
}

// ---------- Markdown Outline / TOC (Issue #20) ----------

function cleanInlineMarkdown(raw) {
  let text = String(raw).trim();
  let prev = "";
  while (text !== prev) {
    prev = text;
    text = text
      .replace(/`([^`]+)`/g, "$1")
      .replace(/\*\*([^*]+)\*\*/g, "$1")
      .replace(/__([^_]+)__/g, "$1")
      .replace(/\*([^*]+)\*/g, "$1")
      .replace(/(^|\s)_([^_]+)_($|\s)/g, "$1$2$3");
  }
  return text.trim();
}

export function extractMarkdownHeadings(text) {
  const src = typeof text === "string" ? text : "";
  const headings = [];
  let offset = 0;
  let lfOffset = 0;
  let lineNumber = 1;
  let fenceChar = null;
  let fenceLen = 0;

  while (offset <= src.length) {
    const nextLf = src.indexOf("\n", offset);
    const lineEnd = nextLf === -1 ? src.length : nextLf;
    const rawLine = src.slice(offset, lineEnd);
    const line = rawLine.endsWith("\r") ? rawLine.slice(0, -1) : rawLine;

    if (fenceChar) {
      const closeMatch = new RegExp(`^ {0,3}${fenceChar}{${fenceLen},}[ \\t]*$`).exec(line);
      if (closeMatch) {
        fenceChar = null;
        fenceLen = 0;
      }
    } else {
      const openMatch = /^ {0,3}(`{3,}|~{3,})/.exec(line);
      if (
        openMatch &&
        !(openMatch[1][0] === "`" && line.slice(openMatch[0].length).includes("`"))
      ) {
        fenceChar = openMatch[1][0];
        fenceLen = openMatch[1].length;
      } else {
        const headingMatch = /^ {0,3}(#{1,6})[ \t]+(.+?)(?:[ \t]+#+[ \t]*)?$/.exec(line);
        if (headingMatch) {
          const level = headingMatch[1].length;
          const cleaned = cleanInlineMarkdown(headingMatch[2]);
          if (cleaned) {
            headings.push({
              level,
              text: cleaned,
              lineNumber,
              from: lfOffset,
            });
          }
        }
      }
    }

    if (nextLf === -1) break;
    offset = nextLf + 1;
    lfOffset += line.length + 1;
    lineNumber += 1;
  }

  return headings;
}

export function updateActiveOutlineItem(currentLine) {
  if (!dom.outlineList || state.outlineHeadings.length === 0) {
    state.activeOutlineLine = -1;
    return;
  }
  let activeLine = -1;
  for (const h of state.outlineHeadings) {
    if (h.lineNumber <= currentLine) {
      activeLine = h.lineNumber;
    } else {
      break;
    }
  }
  if (activeLine === state.activeOutlineLine) return;
  state.activeOutlineLine = activeLine;
  const items = dom.outlineList.querySelectorAll(".outline-item");
  for (const el of items) {
    el.classList.toggle("active", Number(el.dataset.lineNumber) === activeLine);
  }
}

export function jumpToHeading(heading) {
  const editorView = hooks.getEditorView();
  if (!editorView) return;
  if (state.viewMode === "preview") {
    hooks.setViewMode("split");
  }
  const doc = editorView.state.doc;
  const targetLine = Math.max(1, Math.min(doc.lines, heading.lineNumber));
  const pos = doc.line(targetLine).from;
  editorView.dispatch({
    selection: { anchor: pos },
    effects: EditorView.scrollIntoView(pos, { y: "start" }),
  });
  editorView.focus();
  hooks.updateCursorAndCounts();
}

export function renderOutline(text) {
  if (!dom.outlineList) return;
  const headings = extractMarkdownHeadings(text);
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
    btn.dataset.lineNumber = String(heading.lineNumber);
    btn.style.setProperty("--heading-level", String(heading.level));
    btn.textContent = heading.text;
    btn.title = t("outline.itemTitle", {
      level: heading.level,
      line: heading.lineNumber,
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

