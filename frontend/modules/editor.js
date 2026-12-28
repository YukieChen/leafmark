// leafmark — CodeMirror 6 Editor Module (ES Module)
import {
  EditorState,
  Compartment,
  Prec,
  Transaction,
  EditorView,
  keymap,
  defaultKeymap,
  history,
  historyKeymap,
  undo,
  redo,
  undoDepth,
  redoDepth,
  lineNumbers,
  highlightActiveLine,
  highlightActiveLineGutter,
  drawSelection,
  rectangularSelection,
  placeholder,
  HighlightStyle,
  syntaxHighlighting,
  bracketMatching,
  indentUnit,
  markdown,
  markdownLanguage,
  tags,
  styleTags,
  Tag,
  codeLanguages,
} from "../vendor/codemirror-bundle.js";
import { t } from "../i18n.js";
import {
  state,
  editBuffer,
  dom,
  invoke,
  MAX_IMAGE_BYTES,
  setStatusMessage,
} from "./state.js";
import { updateActiveOutlineItem } from "./outline.js";

let hooks = {
  applySplitRatio: () => {},
  handleEditorInput: () => {},
  handleHistoryStateChange: () => {},
  syncEditorContentNow: async () => {},
};

export function configureEditor(deps = {}) {
  hooks = { ...hooks, ...deps };
}

let editorView = null;
let measureRafId = null;
let currentTabId = null;
const tabStates = new Map();
const pendingPasteRanges = new Set();
const tabScrollPositions = new Map();
const tabCompartmentConfigs = new Map();
const lineWrapCompartment = new Compartment();
const spellcheckCompartment = new Compartment();
const readOnlyCompartment = new Compartment();
const syntaxHighlightCompartment = new Compartment();
const placeholderCompartment = new Compartment();
let suppressEditorChange = false;


// ---------- CodeMirror 6 Editor Setup ----------

const leafmarkEditorTheme = EditorView.theme({
  "&": {
    backgroundColor: "var(--bg-editor, var(--bg))",
    color: "var(--fg, var(--text))",
    fontFamily: "var(--editor-font-family)",
    fontSize: "var(--editor-font-size)",
    height: "100%",
  },
  ".cm-scroller": {
    fontFamily: "var(--editor-font-family)",
    fontSize: "var(--editor-font-size)",
    lineHeight: "var(--editor-line-height)",
    overflow: "auto",
  },
  ".cm-content": {
    padding: "14px 0",
    caretColor: "var(--fg, var(--text))",
  },
  ".cm-cursor, .cm-dropCursor": {
    borderLeftColor: "var(--fg, var(--text))",
  },
  "&.cm-focused .cm-selectionBackground, .cm-selectionBackground": {
    backgroundColor: "var(--selection-bg)",
  },
  ".cm-activeLine": {
    backgroundColor: "color-mix(in srgb, var(--accent) 7%, transparent)",
  },
  ".cm-gutters": {
    backgroundColor: "var(--bg-gutter, var(--bg-elevated))",
    color: "var(--fg-gutter, var(--text-subtle))",
    borderRight: "1px solid var(--border-subtle)",
  },
  ".cm-activeLineGutter": {
    backgroundColor: "color-mix(in srgb, var(--accent) 12%, transparent)",
    color: "var(--fg, var(--text))",
  },
  ".cm-matchingBracket": {
    backgroundColor: "color-mix(in srgb, var(--accent) 22%, transparent)",
    outline: "1px solid var(--accent)",
  },
  ".cm-placeholder": {
    color: "var(--fg-gutter, var(--text-subtle))",
  },
});

const mdHeaderMarkTag = Tag.define();
const mdListMarkTag = Tag.define();
const mdQuoteMarkTag = Tag.define();
// Intentionally unstyled in leafmarkHighlightStyle so EmphasisMark inherits Strong/Emphasis color.
const mdEmphasisMarkTag = Tag.define();
const mdCodeMarkTag = Tag.define();

// Override @lezer/markdown's default grouping of HeaderMark/ListMark/QuoteMark/
// EmphasisMark/CodeMark under tags.processingInstruction (which washes them out
// to --tok-md-punct).
const leafmarkMarkdownStyleExt = {
  props: [
    styleTags({
      HeaderMark: mdHeaderMarkTag,
      ListMark: mdListMarkTag,
      QuoteMark: mdQuoteMarkTag,
      EmphasisMark: mdEmphasisMarkTag,
      CodeMark: mdCodeMarkTag,
    }),
  ],
};

const leafmarkHighlightStyle = HighlightStyle.define([
  { tag: tags.quote, color: "var(--tok-md-quote)", fontStyle: "italic" },
  { tag: tags.heading1, color: "var(--tok-md-heading)", fontWeight: "var(--tok-md-bold-weight, 700)" },
  { tag: tags.heading2, color: "var(--tok-md-heading)", fontWeight: "var(--tok-md-bold-weight, 700)" },
  { tag: tags.heading3, color: "var(--tok-md-heading)", fontWeight: "var(--tok-md-bold-weight, 700)" },
  { tag: tags.heading4, color: "var(--tok-md-heading)", fontWeight: "var(--tok-md-bold-weight, 700)" },
  { tag: tags.heading5, color: "var(--tok-md-heading)", fontWeight: "var(--tok-md-bold-weight, 700)" },
  { tag: tags.heading6, color: "var(--tok-md-heading)", fontWeight: "var(--tok-md-bold-weight, 700)" },
  { tag: tags.heading, color: "var(--tok-md-heading)", fontWeight: "var(--tok-md-bold-weight, 700)" },
  { tag: mdHeaderMarkTag, color: "var(--tok-md-heading)", fontWeight: "var(--tok-md-bold-weight, 700)" },
  { tag: mdListMarkTag, color: "var(--tok-md-list)" },
  { tag: mdQuoteMarkTag, color: "var(--tok-md-quote)" },
  { tag: mdCodeMarkTag, color: "var(--tok-md-inline-code)" },
  { tag: tags.strong, color: "var(--tok-md-bold)", fontWeight: "700" },
  { tag: tags.emphasis, color: "var(--tok-md-italic)", fontStyle: "italic" },
  { tag: tags.strikethrough, color: "var(--tok-md-strike)", textDecoration: "line-through" },
  { tag: tags.link, color: "var(--tok-md-link)", textDecoration: "underline" },
  { tag: tags.url, color: "var(--tok-md-link-url)" },
  { tag: tags.monospace, color: "var(--tok-md-inline-code)" },
  { tag: tags.processingInstruction, color: "var(--tok-md-punct)" },
  { tag: tags.contentSeparator, color: "var(--tok-md-punct)" },
  { tag: tags.comment, color: "var(--tok-code-comment)", fontStyle: "italic" },
  { tag: tags.keyword, color: "var(--tok-code-keyword)" },
  { tag: tags.string, color: "var(--tok-code-string)" },
  { tag: tags.number, color: "var(--tok-code-number)" },
  { tag: tags.bool, color: "var(--tok-code-keyword)" },
  { tag: tags.null, color: "var(--tok-code-keyword)" },
  { tag: tags.variableName, color: "var(--tok-code-variable)" },
  { tag: [tags.function(tags.variableName), tags.function(tags.propertyName)], color: "var(--tok-code-function)" },
  { tag: [tags.typeName, tags.className, tags.namespace], color: "var(--tok-code-type)" },
  { tag: tags.operator, color: "var(--tok-code-operator)" },
  { tag: tags.punctuation, color: "var(--tok-md-punct)" },
  { tag: tags.tagName, color: "var(--tok-code-tag)" },
  { tag: tags.attributeName, color: "var(--tok-code-attr)" },
  { tag: tags.propertyName, color: "var(--tok-code-prop)" },
]);

export function getEditorText() {
  return editorView ? editorView.state.doc.toString() : "";
}

export function focusEditor() {
  if (editorView) {
    editorView.focus();
  }
}

export function requestEditorMeasure() {
  if (!editorView) return;
  editorView.requestMeasure();
  if (measureRafId !== null) {
    cancelAnimationFrame(measureRafId);
  }
  measureRafId = requestAnimationFrame(() => {
    measureRafId = null;
    if (editorView) {
      editorView.requestMeasure();
    }
  });
}

function computeMinimalDiff(oldText, newText) {
  if (oldText === newText) return null;
  let start = 0;
  const minLen = Math.min(oldText.length, newText.length);
  while (start < minLen && oldText.charCodeAt(start) === newText.charCodeAt(start)) {
    start += 1;
  }
  let oldEnd = oldText.length;
  let newEnd = newText.length;
  while (
    oldEnd > start &&
    newEnd > start &&
    oldText.charCodeAt(oldEnd - 1) === newText.charCodeAt(newEnd - 1)
  ) {
    oldEnd -= 1;
    newEnd -= 1;
  }
  return {
    from: start,
    to: oldEnd,
    insert: newText.slice(start, newEnd),
  };
}

export function isMarkdownFilePath(filePath) {
  return filePath == null || filePath === "" || /\.(md|markdown|mdown|mkd|mdx)$/i.test(filePath);
}

export function isHtmlFilePath(path) {
  return /\.html?$/i.test(path);
}

export function isPreviewableFilePath(path) {
  return isMarkdownFilePath(path) || isHtmlFilePath(path);
}

export function detectEditorLanguageKey(filePath) {
  if (isMarkdownFilePath(filePath)) return "markdown";
  if (isHtmlFilePath(filePath)) return "html";
  switch (filePath.slice(filePath.lastIndexOf(".")).toLowerCase()) {
    case ".py": return "python";
    case ".rs": return "rust";
    case ".js":
    case ".mjs":
    case ".cjs": return "javascript";
    case ".json": return "json";
    case ".css": return "css";
    default: return "plain";
  }
}

const languageSupports = new Map(codeLanguages.map(lang => [lang.name.toLowerCase(), lang.support]));
languageSupports.set("markdown", markdown({
  base: markdownLanguage, codeLanguages, extensions: [leafmarkMarkdownStyleExt],
}));

function buildSyntaxExtensions({ disableSyntax, langKey = "markdown" }) {
  const support = languageSupports.get(langKey);
  return disableSyntax || !support ? [] : [support, syntaxHighlighting(leafmarkHighlightStyle)];
}

function buildReadOnlyExtensions(readOnly) {
  return readOnly ? [EditorState.readOnly.of(true), EditorView.editable.of(false)] : [];
}

function spellcheckAttributes(enabled) {
  return EditorView.contentAttributes.of({ spellcheck: String(Boolean(enabled)) });
}

function createEditorExtensions(config) {
  const leafmarkKeymap = Prec.high(
    keymap.of([
      {
        key: "Backspace",
        run: handleAutoCloseBracketBackspace,
      },
      {
        key: "Enter",
        run: handleListEnterCommand,
      },
      {
        key: "Tab",
        run: handleTabIndent,
      },
      {
        key: "Shift-Tab",
        run: handleShiftTabOutdent,
      },
      {
        key: "Mod-b",
        run: (view) => toggleInlineWrap(view, "**"),
      },
      {
        key: "Mod-i",
        run: (view) => toggleInlineWrap(view, "*"),
      },
      {
        key: "Mod-`",
        run: (view) => toggleInlineWrap(view, "`"),
      },
      {
        key: "Mod-k",
        run: insertMarkdownLink,
      },
    ])
  );

  return [
    history({ minDepth: 100 }),
    leafmarkKeymap,
    EditorView.inputHandler.of(handleAutoCloseBracketInput),
    keymap.of([...historyKeymap, ...defaultKeymap]),
    lineNumbers(),
    highlightActiveLine(),
    highlightActiveLineGutter(),
    drawSelection(),
    EditorState.allowMultipleSelections.of(true),
    rectangularSelection(),
    bracketMatching(),
    indentUnit.of("  "),
    EditorState.tabSize.of(2),
    placeholderCompartment.of(placeholder(t("editor.placeholder"))),
    syntaxHighlightCompartment.of(buildSyntaxExtensions(config)),
    readOnlyCompartment.of(buildReadOnlyExtensions(config.readOnly)),
    leafmarkEditorTheme,
    lineWrapCompartment.of(state.displayPrefs.wordWrap ? EditorView.lineWrapping : []),
    EditorView.updateListener.of((update) => {
      if (update.docChanged && currentTabId !== null) {
        tabStates.set(currentTabId, update.state);
        for (const range of pendingPasteRanges) {
          if (range.originTabId !== currentTabId) continue;
          range.from = update.changes.mapPos(range.from, 1);
          range.to = Math.max(range.from, update.changes.mapPos(range.to, -1));
        }
      }
      if (update.docChanged && !suppressEditorChange) {
        hooks.handleEditorInput();
      } else if (update.selectionSet && !suppressEditorChange) {
        updateCursorAndCounts();
      }
      if (!suppressEditorChange) {
        hooks.handleHistoryStateChange();
      }
    }),
    EditorView.domEventHandlers({
      paste(event, view) {
        const items = event.clipboardData?.items;
        if (!items) return false;
        for (const item of items) {
          if (item.kind === "file" && item.type.startsWith("image/")) {
            const file = item.getAsFile();
            if (!file) continue;
            event.preventDefault();
            handleImagePaste(file, view);
            return true;
          }
        }
        return false;
      },
    }),
    spellcheckCompartment.of(spellcheckAttributes(state.displayPrefs.spellcheck)),
    EditorView.contentAttributes.of({
      autocapitalize: "off",
      autocomplete: "off",
      autocorrect: "off",
      "aria-label": t("editor.aria"),
    }),
  ];
}

function createTabState(doc = "", config = {}) {
  return EditorState.create({
    doc,
    extensions: createEditorExtensions(config),
  });
}

export function getEditorHistoryState() {
  if (!editorView || editorView.state.readOnly) {
    return { canUndo: false, canRedo: false };
  }
  return {
    canUndo: undoDepth(editorView.state) > 0,
    canRedo: redoDepth(editorView.state) > 0,
  };
}

export function undoEditor() {
  if (!editorView || editorView.state.readOnly) return false;
  const changed = undo(editorView);
  if (changed) {
    editorView.focus();
    hooks.handleHistoryStateChange();
  }
  return changed;
}

export function redoEditor() {
  if (!editorView || editorView.state.readOnly) return false;
  const changed = redo(editorView);
  if (changed) {
    editorView.focus();
    hooks.handleHistoryStateChange();
  }
  return changed;
}

export function deleteEditorTabState(tabId) {
  tabStates.delete(tabId);
  tabScrollPositions.delete(tabId);
  tabCompartmentConfigs.delete(tabId);
  if (currentTabId === tabId) {
    currentTabId = null;
  }
}

export function applyEditorContentDiff(text, { addToHistory = true, resetScroll = false } = {}) {
  if (!editorView) return false;
  const diff = computeMinimalDiff(editorView.state.doc.toString(), text);
  if (diff) {
    suppressEditorChange = true;
    try {
      editorView.dispatch({
        changes: diff,
        userEvent: "input.replace",
        annotations: Transaction.addToHistory.of(addToHistory),
      });
    } finally {
      suppressEditorChange = false;
    }
  }
  if (resetScroll) {
    setSyncedTop(editorView.scrollDOM, 0);
    editorView.scrollDOM.scrollLeft = 0;
  }
  hooks.handleHistoryStateChange();
  requestEditorMeasure();
  return Boolean(diff);
}

export function switchEditorTab(
  tabId,
  content = "",
  { path, readOnly = false, isLargeFile = false, resetState = false, resetScroll = false } = {}
) {
  if (!editorView) return;

  if (currentTabId != null && currentTabId !== tabId) {
    tabStates.set(currentTabId, editorView.state);
    tabScrollPositions.set(currentTabId, {
      top: editorView.scrollDOM.scrollTop,
      left: editorView.scrollDOM.scrollLeft,
    });
  }

  suppressEditorChange = true;
  try {
    if (tabId == null) {
      currentTabId = null;
      state.editorReadOnly = false;
      state.editorSyntaxDisabled = false;
      editorView.setState(createTabState(""));
      setSyncedTop(editorView.scrollDOM, 0);
      editorView.scrollDOM.scrollLeft = 0;
      return;
    }

    const wantWordWrap = Boolean(state.displayPrefs.wordWrap);
    const wantPlaceholder = t("editor.placeholder");
    const wantReadOnly = Boolean(readOnly);
    const wantDisableSyntax = Boolean(readOnly || isLargeFile);
    const nextConfig = {
      langKey: detectEditorLanguageKey(path),
      wordWrap: wantWordWrap,
      spellcheck: state.displayPrefs.spellcheck,
      placeholder: wantPlaceholder,
      readOnly: wantReadOnly,
      disableSyntax: wantDisableSyntax,
    };
    const useLiveState = tabId === currentTabId && !resetState;
    const shouldCreateFresh = resetState || (!useLiveState && !tabStates.has(tabId));
    if (!useLiveState) {
      editorView.setState(shouldCreateFresh ? createTabState(content, nextConfig) : tabStates.get(tabId));
    }
    currentTabId = tabId;
    state.editorReadOnly = wantReadOnly;
    state.editorSyntaxDisabled = wantDisableSyntax;

    if (!shouldCreateFresh) {
      const prevConfig = tabCompartmentConfigs.get(tabId);
      const effects = [];
      if (prevConfig?.spellcheck !== nextConfig.spellcheck) {
        effects.push(spellcheckCompartment.reconfigure(spellcheckAttributes(nextConfig.spellcheck)));
      }
      if (!prevConfig || prevConfig.wordWrap !== wantWordWrap) {
        effects.push(lineWrapCompartment.reconfigure(wantWordWrap ? EditorView.lineWrapping : []));
      }
      if (!prevConfig || prevConfig.placeholder !== wantPlaceholder) {
        effects.push(placeholderCompartment.reconfigure(placeholder(wantPlaceholder)));
      }
      if (!prevConfig || prevConfig.readOnly !== wantReadOnly) {
        effects.push(readOnlyCompartment.reconfigure(buildReadOnlyExtensions(wantReadOnly)));
      }
      if (prevConfig?.langKey !== nextConfig.langKey || prevConfig.disableSyntax !== wantDisableSyntax) {
        effects.push(syntaxHighlightCompartment.reconfigure(buildSyntaxExtensions(nextConfig)));
      }
      if (effects.length > 0) {
        editorView.dispatch({
          effects,
          annotations: Transaction.addToHistory.of(false),
        });
      }

      const diff = computeMinimalDiff(editorView.state.doc.toString(), content);
      if (diff) {
        editorView.dispatch({
          changes: diff,
          userEvent: "input.replace",
          annotations: Transaction.addToHistory.of(true),
        });
      }
    }

    tabCompartmentConfigs.set(tabId, nextConfig);

    if (!useLiveState || resetScroll) {
      const savedScroll = !resetState && !resetScroll ? tabScrollPositions.get(tabId) : null;
      setSyncedTop(editorView.scrollDOM, savedScroll?.top ?? 0);
      editorView.scrollDOM.scrollLeft = savedScroll ? savedScroll.left : 0;
    }
    tabStates.set(tabId, editorView.state);
  } finally {
    suppressEditorChange = false;
  }

  hooks.handleHistoryStateChange();
  requestEditorMeasure();
}

export function setEditorContent(text, { resetScroll = false, addToHistory = true } = {}) {
  applyEditorContentDiff(text, { addToHistory, resetScroll });
}

function flushPreEnterEdit(currentText) {
  const activeId = state.workspace.activeTabId;
  if (editBuffer.debounceTimer !== null && activeId != null) {
    editBuffer.cancelDebounce();
    hooks.syncEditorContentNow(activeId, currentText).catch(() => {});
  }
}

const blockquotePrefix = /^(?:[ \t]*>)+[ \t]?/;

function countBlockquoteDepth(str) {
  return str.match(/>/g)?.length ?? 0;
}

function renumberSiblings(doc, startLine, prefix, delimiter, nextNumber, changes) {
  const blockquoteDepth = countBlockquoteDepth(prefix);
  const indent = prefix.replace(blockquotePrefix, "");
  let blank = false;
  for (let n = startLine; n <= doc.lines; n++) {
    const { text, from } = doc.line(n);
    const bqPrefix = blockquotePrefix.exec(text)?.[0] ?? "";
    if (countBlockquoteDepth(bqPrefix) !== blockquoteDepth) break;
    if (!text.slice(bqPrefix.length).trimEnd()) {
      if (blank) break;
      blank = true;
      continue;
    }
    blank = false;
    if (!text.startsWith(indent, bqPrefix.length)) break;
    const startOffset = bqPrefix.length + indent.length;
    const rest = text.slice(startOffset);
    if (/^[ \t]/.test(rest)) continue; // Nested item or continuation.
    const marker = /^(\d+)([.)])(?:[ \t]|$)/.exec(rest);
    if (!marker || marker[2] !== delimiter) break;
    const insert = String(nextNumber);
    nextNumber += 1n;
    if (marker[1] !== insert) {
      const start = from + startOffset;
      changes.push({ from: start, to: start + marker[1].length, insert });
    }
  }
}

export function handleListEnterCommand(view) {
  if (currentTabId != null && tabCompartmentConfigs.get(currentTabId)?.langKey !== "markdown") return false;
  if (view.state.readOnly) return false;
  if (view.composing) return false;
  const { state: edState } = view;
  if (edState.selection.ranges.length !== 1) return false;
  const sel = edState.selection.main;
  if (!sel.empty) return false;

  const line = edState.doc.lineAt(sel.head);
  const headOffset = sel.head - line.from;
  const beforeCursor = line.text.slice(0, headOffset);
  const afterCursor = line.text.slice(headOffset);

  // Unordered / task list: ^([ \t]*)([-*+])(\s+\[[ xX]\])?([ \t]+)(.*)$
  const unordered = /^([ \t]*)([-*+])(\s+\[[ xX]\])?([ \t]+)(.*)$/.exec(beforeCursor);
  if (unordered) {
    const [, indent, marker, taskBox, space, itemText] = unordered;
    flushPreEnterEdit(edState.doc.toString());
    if (itemText.trim() === "" && afterCursor.trim() === "") {
      view.dispatch({
        changes: { from: line.from, to: line.to, insert: "" },
        selection: { anchor: line.from },
        scrollIntoView: true,
      });
      return true;
    }
    const nextTask = taskBox ? " [ ]" : "";
    const insertion = `\n${indent}${marker}${nextTask}${space}`;
    view.dispatch({
      changes: { from: sel.head, to: sel.head, insert: insertion },
      selection: { anchor: sel.head + insertion.length },
      scrollIntoView: true,
    });
    return true;
  }

  const ordered = /^((?:[ \t]*>)*[ \t]*)(\d+)([.)])[ \t]+(.*)$/.exec(beforeCursor);
  if (ordered) {
    const [, prefix, number, sep, itemText] = ordered;
    flushPreEnterEdit(edState.doc.toString());
    const exiting = itemText.trim() === "" && afterCursor.trim() === "";
    const current = BigInt(number);
    const from = exiting ? line.from : sel.head;
    const quotePrefix = prefix.includes(">") ? prefix : "";
    const insert = exiting ? quotePrefix : `\n${prefix}${current + 1n}${sep} `;
    const changes = [{ from, to: exiting ? line.to : sel.head, insert }];
    const firstSibling = exiting ? current : current + 2n;
    renumberSiblings(edState.doc, line.number + 1, prefix, sep, firstSibling, changes);
    view.dispatch({
      changes,
      selection: { anchor: from + insert.length },
      scrollIntoView: true,
    });
    return true;
  }

  return false;
}

const bracketPairs = { "(": ")", "[": "]", "{": "}", "`": "`", '"': '"' };
const closingBrackets = Object.values(bracketPairs);

function followsTwoBackticks(doc, from) {
  return doc.sliceString(Math.max(0, from - 2), from) === "``";
}

function isEscaped(doc, from) {
  let start = from;
  while (start > 0 && doc.sliceString(start - 1, start) === "\\") start--;
  return (from - start) % 2 === 1;
}

function shouldPairQuote(doc, from, text, after) {
  if (/\w/.test(after)) return false;
  if (text === "`") return !followsTwoBackticks(doc, from);
  return !/\w/.test(doc.sliceString(Math.max(0, from - 1), from));
}

export function handleAutoCloseBracketInput(view, from, to, text) {
  const { state } = view;
  if (state.readOnly || view.composing || text.length !== 1) return false;
  const close = bracketPairs[text];
  if (!close && !closingBrackets.includes(text)) return false;

  // The bundled CodeMirror doesn't export EditorSelection. Use the live selection's class.
  const EditorSelection = state.selection.constructor;
  let handled = false;
  const change = state.changeByRange(({ from, to, anchor, head, empty }) => {
    if (close && !empty) {
      handled = true;
      return {
        changes: [{ from, insert: text }, { from: to, insert: close }],
        range: EditorSelection.range(anchor + 1, head + 1),
      };
    }
    const range = EditorSelection.cursor(from + 1);
    if (close === text && isEscaped(state.doc, from)) {
      handled = true;
      return { changes: { from, insert: text }, range };
    }
    const after = state.sliceDoc(from, from + 1);
    if (empty && (!close || close === text) && after === text) {
      handled = true;
      return { range };
    }
    if (!close) return { changes: { from, to, insert: text }, range };
    const pair = close === text
      ? shouldPairQuote(state.doc, from, text, after)
      : !/[a-zA-Z0-9]/.test(after);
    handled ||= pair || close === text;
    return {
      changes: { from, insert: pair ? text + close : text },
      range,
    };
  });
  if (!handled) return false;
  view.dispatch({ ...change, userEvent: "input.type", scrollIntoView: true });
  return true;
}

const graphemeSegmenter = typeof Intl.Segmenter === "function"
  ? new Intl.Segmenter(undefined, { granularity: "grapheme" })
  : null;

function previousGraphemeStart(state, from) {
  if (graphemeSegmenter) {
    const line = state.doc.lineAt(from);
    if (from === line.from) return from - 1; // Delete the preceding newline.
    const segment = graphemeSegmenter.segment(line.text).containing(from - line.from - 1);
    return line.from + segment.index;
  }
  const before = state.sliceDoc(Math.max(0, from - 2), from);
  return from - (before.codePointAt(0) > 0xffff ? 2 : 1);
}

export function handleAutoCloseBracketBackspace(view) {
  if (view.state.readOnly || view.composing) return false;
  const { state } = view;

  const inPair = ({ empty, from }) => {
    if (!empty || !from) return false;
    const before = state.sliceDoc(from - 1, from);
    return bracketPairs[before] === state.sliceDoc(from, from + 1) &&
      !(before === "`" && followsTwoBackticks(state.doc, from));
  };
  if (!state.selection.ranges.some(inPair)) return false;

  const EditorSelection = state.selection.constructor;
  const change = state.changeByRange(range => {
    const { from, to } = range;
    if (!range.empty) return { changes: { from, to }, range: EditorSelection.cursor(from) };
    if (from === 0) return { range };
    const paired = inPair(range);
    const start = paired ? from - 1 : previousGraphemeStart(state, from);
    return {
      changes: { from: start, to: paired ? from + 1 : from },
      range: EditorSelection.cursor(start),
    };
  });
  view.dispatch({ ...change, userEvent: "delete.backward", scrollIntoView: true });
  return true;
}

function handleTabIndent(view) {
  if (view.state.readOnly) return false;
  if (view.composing) return false;
  const sel = view.state.selection.main;
  const indent = "  ";
  view.dispatch({
    changes: { from: sel.from, to: sel.to, insert: indent },
    selection: { anchor: sel.from + indent.length },
    scrollIntoView: true,
  });
  return true;
}

function handleShiftTabOutdent(view) {
  if (view.state.readOnly) return false;
  if (view.composing) return false;
  const { state: edState } = view;
  const sel = edState.selection.main;
  const line = edState.doc.lineAt(sel.from);
  let removeLen = 0;
  if (line.text.startsWith("  ")) {
    removeLen = 2;
  } else if (line.text.startsWith("\t") || line.text.startsWith(" ")) {
    removeLen = 1;
  }
  if (removeLen === 0) return true;

  const newFrom = Math.max(line.from, sel.from - removeLen);
  const newTo = Math.max(line.from, sel.to - removeLen);
  view.dispatch({
    changes: { from: line.from, to: line.from + removeLen, insert: "" },
    selection: { anchor: newFrom, head: newTo },
    scrollIntoView: true,
  });
  return true;
}

function countRun(doc, pos, step) {
  let count = 0;
  let i = step < 0 ? pos - 1 : pos;
  while (i >= 0 && i < doc.length && doc.sliceString(i, i + 1) === "*") {
    count += 1;
    i += step;
  }
  return count;
}

function hasOuterMarker(doc, from, to, marker) {
  const len = marker.length;
  if (from < len || doc.length - to < len) return false;
  if (doc.sliceString(from - len, from) !== marker) return false;
  if (doc.sliceString(to, to + len) !== marker) return false;
  if (marker === "*") {
    return countRun(doc, from, -1) % 2 === 1 && countRun(doc, to, 1) % 2 === 1;
  }
  return true;
}

function isSelfWrapped(selected, marker) {
  const len = marker.length;
  if (selected.length < len * 2 || !selected.startsWith(marker) || !selected.endsWith(marker)) {
    return false;
  }
  if (marker === "*") {
    const lead = selected.match(/^\*+/)[0].length;
    const trail = selected.match(/\*+$/)[0].length;
    return lead % 2 === 1 && trail % 2 === 1;
  }
  return true;
}

export function toggleInlineWrap(view, marker) {
  if (!isMarkdownFilePath(state.workspace.activeTab?.path)) return false;
  if (!view || view.state.readOnly || view.composing) return false;
  const { state: edState } = view;
  const { from, to } = edState.selection.main;
  const len = marker.length;

  if (from === to) {
    if (hasOuterMarker(edState.doc, from, from, marker)) {
      view.dispatch({
        changes: { from: from - len, to: from + len, insert: "" },
        selection: { anchor: from - len },
        scrollIntoView: true,
      });
    } else {
      view.dispatch({
        changes: { from, to, insert: marker + marker },
        selection: { anchor: from + len },
        scrollIntoView: true,
      });
    }
    return true;
  }

  if (hasOuterMarker(edState.doc, from, to, marker)) {
    view.dispatch({
      changes: [
        { from: from - len, to: from, insert: "" },
        { from: to, to: to + len, insert: "" },
      ],
      selection: { anchor: from - len, head: to - len },
      scrollIntoView: true,
    });
    return true;
  }

  const selected = edState.sliceDoc(from, to);
  if (isSelfWrapped(selected, marker)) {
    const inner = selected.slice(len, -len);
    view.dispatch({
      changes: { from, to, insert: inner },
      selection: { anchor: from, head: from + inner.length },
      scrollIntoView: true,
    });
    return true;
  }

  view.dispatch({
    changes: { from, to, insert: `${marker}${selected}${marker}` },
    selection: { anchor: from + len, head: to + len },
    scrollIntoView: true,
  });
  return true;
}

export function insertMarkdownLink(view) {
  if (!isMarkdownFilePath(state.workspace.activeTab?.path)) return false;
  if (!view || view.state.readOnly || view.composing) return false;
  const { from, to } = view.state.selection.main;
  const selected = from < to ? view.state.sliceDoc(from, to) : "";

  if (selected && /^https?:\/\/\S+$/i.test(selected)) {
    const insert = `[text](${selected})`;
    view.dispatch({
      changes: { from, to, insert },
      selection: { anchor: from + 1, head: from + 5 },
      scrollIntoView: true,
    });
    return true;
  }

  if (selected) {
    const insert = `[${selected}](url)`;
    const urlStart = from + selected.length + 3;
    view.dispatch({
      changes: { from, to, insert },
      selection: { anchor: urlStart, head: urlStart + 3 },
      scrollIntoView: true,
    });
    return true;
  }

  const insert = "[text](url)";
  view.dispatch({
    changes: { from, to, insert },
    selection: { anchor: from + 1, head: from + 5 },
    scrollIntoView: true,
  });
  return true;
}

export function applyMarkdownFormat(kind) {
  if (!editorView) return false;
  let handled = false;
  if (kind === "bold") handled = toggleInlineWrap(editorView, "**");
  else if (kind === "italic") handled = toggleInlineWrap(editorView, "*");
  else if (kind === "code") handled = toggleInlineWrap(editorView, "`");
  else if (kind === "link") handled = insertMarkdownLink(editorView);
  editorView.focus();
  return handled;
}

function formatMarkdownImage(relPath) {
  const path = /[\s()]/.test(relPath) ? `<${relPath}>` : relPath;
  return `![](${path})`;
}

function readFileAsBase64(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      const commaIdx = result.indexOf(",");
      if (commaIdx === -1) {
        reject(new Error(t("image.base64Error")));
        return;
      }
      resolve(result.slice(commaIdx + 1));
    };
    reader.onerror = () => {
      reject(reader.error || new Error(t("image.readClipboardError")));
    };
    reader.readAsDataURL(file);
  });
}

function imageTarget() {
  const { from, to } = editorView.state.selection.main;
  return { originTabId: currentTabId, from, to };
}

function imageTabChanged({ originTabId }) {
  return currentTabId !== originTabId || state.workspace.activeTabId !== originTabId;
}

function insertImageText(savedRange, text) {
  const length = editorView.state.doc.length;
  const from = Math.max(0, Math.min(savedRange.from, length));
  const to = Math.max(from, Math.min(savedRange.to, length));
  editorView.dispatch({
    changes: { from, to, insert: text },
    selection: { anchor: from + text.length },
    scrollIntoView: true,
  });
  editorView.focus();
}

async function handleImagePaste(file, view) {
  if (state.workspace.activeTab?.readOnly || view.state.readOnly) {
    setStatusMessage(t("image.readOnlyPaste"), true);
    return;
  }
  const tabId = state.workspace.activeTabId;
  if (tabId == null) {
    setStatusMessage(t("image.noTabPaste"), true);
    return;
  }
  if (!state.workspace.activeTab?.path) {
    setStatusMessage(t("image.saveFirstPaste"), true);
    return;
  }
  if (file.size > MAX_IMAGE_BYTES) {
    setStatusMessage(t("image.tooLarge"), true);
    return;
  }
  const target = imageTarget();
  if (imageTabChanged(target)) return;
  pendingPasteRanges.add(target);
  try {
    const dataBase64 = await readFileAsBase64(file);
    const relPath = await invoke("save_clipboard_image", {
      tabId,
      dataBase64,
      originalName: file.name || null,
    });
    if (imageTabChanged(target)) {
      setStatusMessage(t("image.savedTabSwitched", { path: relPath }));
      return;
    }
    if (editorView.state.readOnly || state.workspace.activeTab?.readOnly) {
      setStatusMessage(t("image.readOnlyPaste"), true);
      return;
    }
    insertImageText(target, formatMarkdownImage(relPath));
    setStatusMessage(t("image.saved", { path: relPath }));
  } catch (err) {
    const msg = String(err);
    if (msg.includes("UNTITLED_TAB:")) {
      setStatusMessage(t("image.saveFirstPaste"), true);
    } else if (msg.includes("READ_ONLY_LARGE_FILE:")) {
      setStatusMessage(t("image.readOnlyPaste"), true);
    } else {
      setStatusMessage(t("image.pasteFailed", { err: msg }), true);
    }
  } finally {
    pendingPasteRanges.delete(target);
  }
}

export async function handleDroppedImages(imagePaths, expectedTabId = state.workspace.activeTabId) {
  if (state.workspace.activeTabId !== expectedTabId) return;
  if (!editorView || !imagePaths || imagePaths.length === 0) return;
  if (state.workspace.activeTab?.readOnly || editorView.state.readOnly) {
    setStatusMessage(t("image.readOnlyDrop"), true);
    return;
  }
  const tabId = state.workspace.activeTabId;
  if (tabId == null) {
    setStatusMessage(t("image.noTabDrop"), true);
    return;
  }
  if (!state.workspace.activeTab?.path) {
    setStatusMessage(t("image.saveFirstDrop"), true);
    return;
  }
  const target = imageTarget();
  if (imageTabChanged(target)) return;
  pendingPasteRanges.add(target);
  try {
    await importDroppedImages(imagePaths, target);
  } finally {
    pendingPasteRanges.delete(target);
  }
}

async function importDroppedImages(imagePaths, target) {
  const inserted = [];
  const errors = [];
  for (const sourcePath of imagePaths) {
    try {
      const relPath = await invoke("import_dropped_image", {
        tabId: target.originTabId,
        sourcePath,
      });
      inserted.push(formatMarkdownImage(relPath));
    } catch (err) {
      const msg = String(err);
      if (msg.includes("UNTITLED_TAB:")) {
        setStatusMessage(t("image.saveFirstDrop"), true);
        return;
      }
      if (msg.includes("READ_ONLY_LARGE_FILE:")) {
        setStatusMessage(t("image.readOnlyDrop"), true);
        return;
      }
      errors.push(msg);
    }
  }
  const tabSwitched = imageTabChanged(target);
  if (inserted.length > 0 && !tabSwitched) {
    if (editorView.state.readOnly || state.workspace.activeTab?.readOnly) {
      setStatusMessage(t("image.readOnlyDrop"), true);
      return;
    }
    insertImageText(target, inserted.join("\n"));
  }
  if (errors.length > 0) {
    setStatusMessage(t("image.dropPartialError", { err: errors[0] }), true);
  } else if (inserted.length > 0) {
    if (tabSwitched) {
      setStatusMessage(t("image.droppedTabSwitched"));
    } else {
      setStatusMessage(t("image.inserted", { count: inserted.length }));
    }
  }
}

export function initEditor() {
  if (editorView || !dom.editorHost) return;

  editorView = new EditorView({
    state: createTabState(""),
    parent: dom.editorHost,
  });
}


const cjk = /[\p{Unified_Ideograph}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}ーｰ]/u;
const alphanumeric = /[\p{L}\p{N}]/u;

export function countWordsAndReadingMinutes(text) {
  let words = 0;
  let inWord = false;
  for (const char of text) {
    if (cjk.test(char)) {
      words++;
      inWord = false;
    } else if (alphanumeric.test(char)) {
      if (!inWord) words++;
      inWord = true;
    } else if (!/\p{M}/u.test(char)) {
      inWord = false;
    }
  }
  return { words, minutes: Math.ceil(words / 250) };
}

// CM documents are immutable: moving the cursor need not rescan the text.
const documentCounts = new WeakMap();

export function updateCursorAndCounts() {
  if (!editorView) {
    dom.statusCursor.textContent = "Ln 1, Col 1";
    dom.statusCounts.textContent = t("status.counts", { lines: 1, words: 0, chars: 0, minutes: 0 });
    updateActiveOutlineItem(-1);
    return;
  }
  const doc = editorView.state.doc;
  const sel = editorView.state.selection.main;
  const pos = sel.head;
  const line = doc.lineAt(pos);
  const col = pos - line.from + 1;

  dom.statusCursor.textContent = `Ln ${line.number}, Col ${col}`;
  let counts;
  const largeFile = state.workspace.activeTab?.isLargeFile || doc.length > 2 * 1024 * 1024;
  if (largeFile) {
    counts = t("status.largeCounts", { lines: doc.lines, chars: doc.length });
  } else {
    if (!documentCounts.has(doc)) {
      documentCounts.set(doc, countWordsAndReadingMinutes(doc.toString()));
    }
    counts = t("status.counts", { lines: doc.lines, chars: doc.length, ...documentCounts.get(doc) });
  }
  if (!sel.empty) {
    const chars = sel.to - sel.from;
    if (chars > (largeFile ? 200_000 : 500_000)) {
      // Keep the localized label and character unit, omitting the word-count segment.
      counts += ` · ${t("status.selection", { chars }).replace(/\{words\}[^·]*·\s*/, "")}`;
    } else {
      const { words } = countWordsAndReadingMinutes(doc.sliceString(sel.from, sel.to));
      counts += ` · ${t("status.selection", { words, chars })}`;
    }
  }
  dom.statusCounts.textContent = counts;
  dom.statusCounts.title = counts;
  updateActiveOutlineItem(line.number);
}


function reconfigureActiveTab(effects, settings) {
  editorView.dispatch({
    effects,
    annotations: Transaction.addToHistory.of(false),
  });
  if (currentTabId === null) return;
  tabStates.set(currentTabId, editorView.state);
  const config = tabCompartmentConfigs.get(currentTabId);
  if (config) Object.assign(config, settings);
}

export function applyEditorPerformanceMode(active) {
  if (!editorView) return;
  const wantReadOnly = Boolean(active?.readOnly);
  const wantDisableSyntax = Boolean(active?.readOnly || active?.isLargeFile);
  const effects = [];

  if (wantReadOnly !== state.editorReadOnly) {
    state.editorReadOnly = wantReadOnly;
    effects.push(readOnlyCompartment.reconfigure(buildReadOnlyExtensions(wantReadOnly)));
  }

  const langKey = detectEditorLanguageKey(active?.path);
  if (wantDisableSyntax !== state.editorSyntaxDisabled || langKey !== tabCompartmentConfigs.get(currentTabId)?.langKey) {
    state.editorSyntaxDisabled = wantDisableSyntax;
    effects.push(syntaxHighlightCompartment.reconfigure(buildSyntaxExtensions({ langKey, disableSyntax: wantDisableSyntax })));
  }

  if (effects.length > 0) {
    reconfigureActiveTab(effects, {
      langKey,
      readOnly: wantReadOnly,
      disableSyntax: wantDisableSyntax,
    });
    requestEditorMeasure();
  }
}


let syncRafId = null;
let pendingSync = null;
// Ownership follows input, not the lifetime of a render request.
let markdownScrollOwner = "editor";
let previewDrag = null;
// Only iframe restoration and exact outline jumps are render-specific.
let preservePreviewForSeq = -1;
let userScrollGen = 0;
let frameEvents = null;
let scrollEvents = null;
const programmedTops = new WeakMap();
const scrollKeys = new Set(["ArrowUp", "ArrowDown", "PageUp", "PageDown", "Home", "End", " ", "Space"]);

function bindPreviewGestures(events, scroller, signal) {
  const begin = event => {
    if (event.type === "wheel" && (event.ctrlKey || event.metaKey)) return;
    if (event.type === "keydown" && !scrollKeys.has(event.key)) return;
    if (event.type === "pointerdown" || event.type === "mousedown") {
      // clientX is viewport-relative (the iframe has its own viewport).
      // Only exclude known content hits. The scrollbar edge and missing
      // coordinates must allow a drag to take control before its first scroll.
      const left = scroller === dom.previewPane ? scroller.getBoundingClientRect().left ?? 0 : 0;
      const x = event.clientX - left - (scroller.clientLeft ?? 0);
      if (Number.isFinite(event.clientX) && x >= 0 && x < scroller.clientWidth) return;
      // A compatibility mousedown can follow pointerdown for the same drag.
      if (scroller === dom.previewPane && !previewDrag) {
        previewDrag = { prevOwner: markdownScrollOwner, startTop: scroller.scrollTop, scrolled: false };
      }
    }
    if (scroller === dom.previewPane) markdownScrollOwner = "preview";
    else preservePreviewForSeq = state.renderSeq;
    programmedTops.delete(scroller);
  };
  for (const type of ["wheel", "pointerdown", "mousedown", "touchmove", "keydown"]) {
    events.addEventListener(type, begin, { capture: true, passive: true, signal });
  }
}

function takeEditorControl() {
  markdownScrollOwner = "editor";
  previewDrag = null;
}

function cancelReverseSync() {
  if (pendingSync?.direction !== "preview") return;
  cancelAnimationFrame(syncRafId);
  syncRafId = null;
  pendingSync = null;
}

export function resetPreviewScroll() {
  takeEditorControl();
  cancelReverseSync();
  setSyncedTop(dom.previewPane, 0);
}

export function replaceMarkdownPreview(html) {
  // Discard the old layout's scroll, not the gesture on the outer pane.
  cancelReverseSync();
  if (!html) takeEditorControl();
  dom.preview.innerHTML = html;
}

// Ignore only the scroll event caused by our own write, not the user's
// next gesture. Read back the clamped and pixel-rounded browser position.
function setSyncedTop(scroller, top) {
  const before = scroller.scrollTop;
  // A no-op can preserve a pending write within rounding tolerance, never create one.
  if (!isSyncedTop(scroller, before)) programmedTops.delete(scroller);
  if (Math.abs(before - top) < 1) return;
  scroller.scrollTop = top;
  const after = scroller.scrollTop;
  if (after === before) return;
  programmedTops.set(scroller, after);
}

function isSyncedTop(scroller, position = scroller.scrollTop) {
  const top = programmedTops.get(scroller);
  return top !== undefined && Math.abs(top - position) < 1;
}

function consumeSyncedScroll(scroller) {
  const synced = isSyncedTop(scroller);
  programmedTops.delete(scroller);
  return synced;
}

export function clearHtmlPreview() {
  const frame = dom.htmlPreviewFrame;
  if (!frame) return;
  frameEvents?.abort();
  frameEvents = null;
  preservePreviewForSeq = -1;
  frame.onload = null;
  if (frame.srcdoc) frame.srcdoc = "";
  frame.classList.add("hidden");
  dom.previewPane.classList.remove("showing-html");
  dom.preview.classList.remove("hidden");
}

export function loadHtmlPreview(html, seq, onZoomWheel) {
  const frame = dom.htmlPreviewFrame;
  const previousTop = frame.contentDocument?.scrollingElement?.scrollTop ?? 0;
  const preserve = preservePreviewForSeq === seq - 1;
  const restoreGen = userScrollGen;
  frameEvents?.abort();
  frameEvents = new AbortController();
  const { signal } = frameEvents;
  let bound = null;
  const restore = () => {
    if (signal.aborted || seq !== state.renderSeq) return;
    const target = previewTarget();
    if (!target || !target.events) return;
    const { root, events, scroller } = target;
    if (bound !== root) {
      bound = root;
      root.documentElement.style.zoom = String(state.displayPrefs.zoomPercent / 100);
      bindPreviewGestures(events, scroller, signal);
      events.addEventListener("scroll", onPreviewScroll, { passive: true, signal });
      events.addEventListener("wheel", onZoomWheel, { passive: false, signal });
      // A gesture can precede the first frame that sees the new document.
      if (scroller.scrollTop > 0 && !isSyncedTop(scroller)) {
        userScrollGen++;
        preservePreviewForSeq = seq;
      }
      for (const img of root.querySelectorAll("img")) {
        if (!img.complete) img.addEventListener("load", restore, { once: true, signal });
      }
    }
    if (preservePreviewForSeq === seq) return;
    const sync = state.displayPrefs.scrollSync && state.viewMode === "split";
    if (restoreGen === userScrollGen && (preserve || !sync)) {
      setSyncedTop(scroller, previousTop);
    } else if (sync) {
      syncPreviewToEditor({ respectPreviewScroll: true });
    }
  };
  frame.onload = restore;
  // The latest onload callback may receive an older navigation's event.
  frame.srcdoc = html.replace("<html>", `<html data-render-seq="${seq}">`);
  // Restore before slow images finish, then refine after layout settles.
  function restoreWhenReady() {
    if (bound || signal.aborted || seq !== state.renderSeq) return;
    restore();
    if (!bound) requestAnimationFrame(restoreWhenReady);
  }
  requestAnimationFrame(restoreWhenReady);
}

function previewTarget() {
  if (!isHtmlFilePath(state.workspace.activeTab?.path)) {
    return { root: dom.preview, scroller: dom.previewPane, events: dom.previewPane };
  }
  const frame = dom.htmlPreviewFrame;
  const root = frame?.contentDocument;
  if (!root?.scrollingElement || root.documentElement.dataset.renderSeq !== String(state.renderSeq)) return null;
  return { root, scroller: root.scrollingElement, events: frame.contentWindow };
}

function buildPreviewAnchors({ root, scroller }) {
  // An iframe's client rects already use its viewport, not the outer pane.
  const origin = scroller === dom.previewPane ? scroller.getBoundingClientRect().top : 0;
  const scrollTop = scroller.scrollTop;
  const totalLines = editorView.state.doc.lines;

  const byLine = new Map();
  const nodes = root.querySelectorAll("[data-source-line]");
  for (const el of nodes) {
    const raw = el.getAttribute("data-source-line");
    const line = Number.parseInt(raw, 10);
    if (!Number.isFinite(line) || line < 1 || line > totalLines) continue;
    const top = el.getBoundingClientRect().top - origin + scrollTop;
    const existing = byLine.get(line);
    if (existing === undefined || top < existing) {
      byLine.set(line, top);
    }
  }

  const anchors = Array.from(byLine.entries())
    .sort((a, b) => a[0] - b[0])
    .map(([line, top]) => ({ line, top }));

  if (anchors.length === 0 || anchors[0].line > 1) {
    anchors.unshift({ line: 1, top: 0 });
  } else if (anchors[0].top > 0) {
    anchors[0].top = 0;
  }

  let prevTop = 0;
  for (const anchor of anchors) {
    if (anchor.top < prevTop) {
      anchor.top = prevTop;
    } else {
      prevTop = anchor.top;
    }
  }

  const endLine = totalLines + 1;
  const endTop = Math.max(prevTop, scroller.scrollHeight);
  if (anchors[anchors.length - 1].line < endLine) {
    anchors.push({ line: endLine, top: endTop });
  } else {
    anchors[anchors.length - 1].top = endTop;
  }

  return anchors;
}

function interpolateLineToTop(anchors, sourceLine) {
  if (anchors.length === 0) return 0;
  if (sourceLine <= anchors[0].line) return anchors[0].top;
  const last = anchors[anchors.length - 1];
  if (sourceLine >= last.line) return last.top;

  let lo = 0;
  let hi = anchors.length - 1;
  while (lo + 1 < hi) {
    const mid = (lo + hi) >> 1;
    if (anchors[mid].line <= sourceLine) {
      lo = mid;
    } else {
      hi = mid;
    }
  }

  const a = anchors[lo];
  const b = anchors[hi];
  if (b.line <= a.line) return a.top;
  const t = (sourceLine - a.line) / (b.line - a.line);
  return a.top + t * (b.top - a.top);
}

function interpolateTopToLine(anchors, previewTop) {
  if (anchors.length === 0) return 1;
  if (previewTop <= anchors[0].top) return anchors[0].line;
  const last = anchors[anchors.length - 1];
  if (previewTop >= last.top) return last.line;

  let lo = 0;
  let hi = anchors.length - 1;
  while (lo + 1 < hi) {
    const mid = (lo + hi) >> 1;
    if (anchors[mid].top <= previewTop) {
      lo = mid;
    } else {
      hi = mid;
    }
  }

  const a = anchors[lo];
  const b = anchors[hi];
  if (b.top <= a.top) return a.line;
  const t = (previewTop - a.top) / (b.top - a.top);
  return a.line + t * (b.line - a.line);
}

export function syncPreviewToEditor({ respectPreviewScroll = false, heading = null, editorTop } = {}) {
  if (heading && editorView) setSyncedTop(editorView.scrollDOM, editorTop);
  const target = previewTarget();
  if ((!heading && !state.displayPrefs.scrollSync) || state.viewMode !== "split" || !editorView || !target) {
    return;
  }
  if (respectPreviewScroll) {
    if (preservePreviewForSeq === state.renderSeq) return;
    if (target.scroller === dom.previewPane && markdownScrollOwner === "preview") return;
  } else {
    userScrollGen++;
    // A heading can be more precise than the editor's source line.
    preservePreviewForSeq = heading ? state.renderSeq : -1;
  }

  const scroller = editorView.scrollDOM;
  const docPadTop = editorView.documentPadding?.top ?? 0;
  const maxEditor = Math.max(0, scroller.scrollHeight - scroller.clientHeight);
  const pane = target.scroller;
  const maxPreview = Math.max(0, pane.scrollHeight - pane.clientHeight);
  if (maxPreview <= 0) return;

  let targetTop;
  if (heading) {
    const exact = /^lm-h-\d+$/.test(heading.outline_id)
      ? target.root.querySelector(`[data-outline-id="${heading.outline_id}"]`)
      : null;
    const node = exact || (heading.id && target.root.getElementById?.(heading.id));
    targetTop = node && (exact || Number(node.dataset.sourceLine) === heading.line)
      ? node.getBoundingClientRect().top + pane.scrollTop
      : interpolateLineToTop(buildPreviewAnchors(target), heading.line);
  } else if (scroller.scrollTop <= 1) {
    targetTop = 0;
  } else if (maxEditor > 0 && scroller.scrollTop >= maxEditor - 1) {
    targetTop = maxPreview;
  } else {
    const contentTop = Math.max(0, scroller.scrollTop - docPadTop);
    const block = editorView.lineBlockAtHeight(contentTop);
    const line = editorView.state.doc.lineAt(block.from);
    const frac = block.height > 0 ? Math.min(1, Math.max(0, (contentTop - block.top) / block.height)) : 0;
    // Avoid amplifying a subpixel line-boundary rounding error over a tall image.
    const sourceLine = frac * block.height < 0.5 ? line.number
      : (1 - frac) * block.height < 0.5 ? line.number + 1 : line.number + frac;
    const anchors = buildPreviewAnchors(target);
    targetTop = Math.min(maxPreview, Math.max(0, interpolateLineToTop(anchors, sourceLine)));
  }

  setSyncedTop(pane, targetTop);
}

function reverseSyncTarget() {
  const target = previewTarget();
  if (target?.scroller === dom.previewPane && markdownScrollOwner === "editor") return null;
  return target;
}

function syncEditorToPreview(target) {
  if (!state.displayPrefs.scrollSync || state.viewMode !== "split" || !editorView) {
    return;
  }

  const scroller = editorView.scrollDOM;
  const doc = editorView.state.doc;
  const docPadTop = editorView.documentPadding?.top ?? 0;
  const maxEditor = Math.max(0, scroller.scrollHeight - scroller.clientHeight);
  const pane = target.scroller;
  const maxPreview = Math.max(0, pane.scrollHeight - pane.clientHeight);
  if (maxEditor <= 0) return;

  let targetScrollTop;
  if (pane.scrollTop <= 1) {
    targetScrollTop = 0;
  } else if (maxPreview > 0 && pane.scrollTop >= maxPreview - 1) {
    targetScrollTop = maxEditor;
  } else {
    const anchors = buildPreviewAnchors(target);
    const rawLine = interpolateTopToLine(anchors, pane.scrollTop);
    const clampedLine = Math.min(doc.lines + 1, Math.max(1, rawLine));
    const lineNo = Math.min(doc.lines, Math.max(1, Math.floor(clampedLine)));
    const lineFrac = Math.min(1, Math.max(0, clampedLine - lineNo));
    const block = editorView.lineBlockAt(doc.line(lineNo).from);
    targetScrollTop = Math.min(maxEditor, Math.max(0, docPadTop + block.top + lineFrac * block.height));
  }

  setSyncedTop(scroller, targetScrollTop);
}

function scheduleScrollSync(direction) {
  pendingSync = { direction, seq: state.renderSeq, gen: userScrollGen };
  if (syncRafId !== null) return;
  syncRafId = requestAnimationFrame(() => {
    syncRafId = null;
    const { direction: dir, seq, gen } = pendingSync;
    pendingSync = null;
    if (seq !== state.renderSeq || gen !== userScrollGen) return;
    if (dir === "editor") {
      syncPreviewToEditor({ respectPreviewScroll: true });
    } else if (dir === "preview") {
      const target = reverseSyncTarget();
      if (target) syncEditorToPreview(target);
    }
  });
}

function onPreviewScroll(event) {
  const target = reverseSyncTarget();
  if (!target || event.currentTarget !== target.events) return;
  if (consumeSyncedScroll(target.scroller)) return;
  if (target.scroller === dom.previewPane && previewDrag) {
    if (target.scroller.scrollTop !== previewDrag.startTop) {
      previewDrag.scrolled = true;
    } else if (!previewDrag.scrolled) {
      return;
    }
  }
  userScrollGen++;
  if (target.scroller !== dom.previewPane) preservePreviewForSeq = state.renderSeq;
  if (!state.displayPrefs.scrollSync || state.viewMode !== "split") return;
  scheduleScrollSync("preview");
}

export function setupScrollSync() {
  scrollEvents?.abort();
  const scroller = editorView ? editorView.scrollDOM : null;
  const pane = dom.previewPane;
  if (!scroller || !pane) return;
  scrollEvents = new AbortController();
  const { signal } = scrollEvents;

  scroller.addEventListener("scroll", () => {
    if (consumeSyncedScroll(scroller)) return;
    takeEditorControl();
    userScrollGen++;
    if (!state.displayPrefs.scrollSync || state.viewMode !== "split") return;
    preservePreviewForSeq = -1;
    scheduleScrollSync("editor");
  }, { signal });

  bindPreviewGestures(pane, pane, signal);
  const endDrag = () => {
    if (!previewDrag) return;
    // The final scroll event can arrive after release.
    if (!previewDrag.scrolled && pane.scrollTop === previewDrag.startTop) {
      markdownScrollOwner = previewDrag.prevOwner;
    }
    previewDrag = null;
  };
  for (const type of ["pointerup", "mouseup", "pointercancel"]) {
    document.addEventListener(type, endDrag, { capture: true, signal });
  }
  pane.addEventListener("scroll", onPreviewScroll, { signal });
}


export function getEditorView() {
  return editorView;
}

export function isEditorReadOnly() {
  return state.editorReadOnly;
}

export function reconfigureWordWrap(enabled) {
  if (!editorView) return;
  const nextWordWrap = Boolean(enabled);
  reconfigureActiveTab(
    lineWrapCompartment.reconfigure(nextWordWrap ? EditorView.lineWrapping : []),
    { wordWrap: nextWordWrap }
  );
}

export function reconfigureSpellcheck(enabled) {
  if (!editorView) return;
  const next = Boolean(enabled);
  const cfg = tabCompartmentConfigs.get(currentTabId);
  if (cfg?.spellcheck === next) return;
  reconfigureActiveTab(spellcheckCompartment.reconfigure(spellcheckAttributes(next)), {
    spellcheck: next,
  });
}

export function reconfigurePlaceholder(text) {
  if (!editorView) return;
  reconfigureActiveTab(placeholderCompartment.reconfigure(placeholder(text)), { placeholder: text });
}

export function setupSplitter() {
  let dragging = false;

  dom.splitter.addEventListener("pointerdown", (e) => {
    if (state.viewMode !== "split") return;
    dragging = true;
    dom.splitter.classList.add("dragging");
    dom.splitter.setPointerCapture(e.pointerId);
    e.preventDefault();
  });

  dom.splitter.addEventListener("pointermove", (e) => {
    if (!dragging) return;
    const rect = dom.editorSplitWrap.getBoundingClientRect();
    if (rect.width <= 0) return;
    const ratio = (e.clientX - rect.left) / rect.width;
    hooks.applySplitRatio(ratio);
  });

  const endDrag = (e) => {
    if (!dragging) return;
    dragging = false;
    dom.splitter.classList.remove("dragging");
    try {
      dom.splitter.releasePointerCapture(e.pointerId);
    } catch {
      // ignore
    }
  };

  dom.splitter.addEventListener("pointerup", endDrag);
  dom.splitter.addEventListener("pointercancel", endDrag);
}

