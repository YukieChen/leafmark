import { test, expect, mock } from "bun:test";
import { setLanguage, t } from "../frontend/i18n.js";
import { EditorState, history, undo } from "../frontend/vendor/codemirror-bundle.js";

// state.js resolves browser references at import time. The commands use real CM states.
globalThis.window = {};
globalThis.document = { getElementById: () => null, querySelectorAll: () => [] };
const editor = await import("../frontend/modules/editor.js");
const { dom, state } = await import("../frontend/modules/state.js");
delete globalThis.document;
delete globalThis.window;
const { applyWorkspace } = await import("../frontend/app.js");

test("mixed CJK and alphanumeric runs", () => {
  expect(editor.countWordsAndReadingMinutes("a12中文B 𠀀あア한 café! 🚀")).toEqual({
    words: 9, minutes: 1,
  });
});

test("reading minutes round up at 250 words", () => {
  for (const [words, minutes] of [[0, 0], [1, 1], [250, 1], [251, 2], [501, 3]]) {
    expect(editor.countWordsAndReadingMinutes("字".repeat(words))).toEqual({ words, minutes });
  }
});

function enter(doc, anchor = doc.split("\n")[0].length) {
  let state = EditorState.create({ doc, selection: { anchor }, extensions: [history()] });
  const view = {
    get state() { return state; },
    dispatch(spec) { state = state.update(spec).state; },
  };
  expect(editor.handleListEnterCommand(view)).toBe(true);
  return view;
}

test("ordered Enter renumbers siblings and undoes in one step", () => {
  const original = "1. a\n2. b\n3. c";
  const view = enter(original);
  expect(view.state.doc.toString()).toBe("1. a\n2. \n3. b\n4. c");
  expect(view.state.selection.main.head).toBe(8);
  expect(undo(view)).toBe(true);
  expect(view.state.doc.toString()).toBe(original);
});

test("quoted siblings skip children, continuations and one blank", () => {
  const view = enter("> >   9) a\n> >     1. sub\n> >     more\n> >\n> >   2) b\n> > 3) c");
  expect(view.state.doc.toString()).toBe(
    "> >   9) a\n> >   10) \n> >     1. sub\n> >     more\n> >\n> >   11) b\n> > 3) c"
  );
});

test("ordered Enter renumbers across differently spaced quote markers", () => {
  const view = enter("> > 1. a\n>>\n> > 2. b\n>> 3. c");
  expect(view.state.doc.toString()).toBe("> > 1. a\n> > 2. \n>>\n> > 3. b\n>> 4. c");
});

test("empty item exit preserves mixed quote prefixes when renumbering", () => {
  const view = enter("> > 1. a\n> > 2. \n>>\n> > 3. b\n>> 4. c", "> > 1. a\n> > 2. ".length);
  expect(view.state.doc.toString()).toBe("> > 1. a\n> > \n>>\n> > 2. b\n>> 3. c");
});

test("ordered Enter stops at list boundaries", () => {
  for (const boundary of ["text", "2) b", "> 2. b", "\n"]) {
    const tail = `\n${boundary}\n3. c`;
    expect(enter(`1. a${tail}`).state.doc.toString()).toBe(`1. a\n2. ${tail}`);
  }
});

test("empty item exits and mid-line split preserves the suffix", () => {
  expect(enter("2. \n3. c").state.doc.toString()).toBe("\n2. c");
  expect(enter("4) abc\n5) d", 4).state.doc.toString()).toBe("4) a\n5) bc\n6) d");
});

for (const prefix of ["", "> ", "> > "]) {
  test(`exit ordered item preserves '${prefix}' and renumbers in one undo`, () => {
    const start = `${prefix}1. a\n${prefix}`;
    const original = `${start}2. \n${prefix}3. b\n${prefix}4. c`;
    const view = enter(original, start.length + 3);
    expect(view.state.doc.toString()).toBe(`${start}\n${prefix}2. b\n${prefix}3. c`);
    expect(view.state.selection.main.head).toBe(start.length);
    expect(undo(view)).toBe(true);
    expect(view.state.doc.toString()).toBe(original);
  });
}

test("unquoted blanks separate independent quoted lists", () => {
  for (const blank of ["", " \t"]) {
    const tail = `\n${blank}\n> 1. b`;
    expect(enter(`> 1. a${tail}`).state.doc.toString()).toBe(`> 1. a\n> 2. ${tail}`);
    expect(enter(`> 2. ${tail}`).state.doc.toString()).toBe(`> ${tail}`);
  }
});

// Substitute only the DOM-backed view constructor, keeping real compartments and transactions.
const cm = { ...await import("../frontend/vendor/codemirror-bundle.js") };
const view = {
  scrollDOM: {},
  requestMeasure() {},
  setState(next) { this.state = next; },
  dispatch(spec) { this.state = this.state.update(spec).state; },
};
dom.editorHost = {};
dom.statusCursor = {};
dom.statusCounts = {};
mock.module("../frontend/vendor/codemirror-bundle.js", () => ({
  ...cm,
  EditorView: new Proxy(cm.EditorView, {
    construct(_, [config]) {
      view.setState(config.state);
      return view;
    },
  }),
}));
try {
  editor.initEditor();
} finally {
  mock.module("../frontend/vendor/codemirror-bundle.js", () => cm);
}

function withTab(run) {
  globalThis.requestAnimationFrame = () => null;
  try {
    editor.switchEditorTab(0, "a", { resetState: true });
    run();
  } finally {
    editor.deleteEditorTabState(0);
    editor.deleteEditorTabState(1);
    delete globalThis.requestAnimationFrame;
    state.displayPrefs.wordWrap = true;
    state.displayPrefs.spellcheck = false;
    state.workspace.activeTab = null;
    setLanguage("en");
  }
}

test("drafts and Markdown extensions use Markdown regardless of case", () => {
  for (const path of [null, undefined, "", "a.MD", "a.MarkDown", "a.mdown", "a.mkd", "a.MDX"]) {
    expect(editor.isMarkdownFilePath(path)).toBe(true);
    expect(editor.detectEditorLanguageKey(path)).toBe("markdown");
  }
});

for (const [key, extensions] of [
  ["python", ["py"]], ["rust", ["rs"]], ["javascript", ["js", "mjs", "cjs"]],
  ["json", ["json"]], ["html", ["html", "htm"]], ["css", ["css"]],
]) {
  test(`${key} paths activate the bundled language`, () => withTab(() => {
    const { support } = cm.codeLanguages.find(lang => lang.name.toLowerCase() === key);
    for (const ext of extensions) {
      const path = `C:\\dir.md\\file.${ext.toUpperCase()}`;
      expect(editor.isMarkdownFilePath(path)).toBe(false);
      expect(editor.detectEditorLanguageKey(path)).toBe(key);
      editor.switchEditorTab(1, "a", { path });
      expect(support.language.isActiveAt(view.state, 0)).toBe(true);
    }
  }));
}

test("plain files do not parse Markdown", () => withTab(() => {
  for (const path of ["README", "md", "a.md.txt", "a.cpp", "a.ts", "a.md/file"]) {
    expect(editor.isMarkdownFilePath(path)).toBe(false);
    expect(editor.detectEditorLanguageKey(path)).toBe("plain");
    editor.switchEditorTab(0, "#include *ptr", { path });
    expect(cm.markdownLanguage.isActiveAt(view.state, 0)).toBe(false);
  }
}));

test("Save As and large-file transitions update the cached language", () => withTab(() => {
  const rust = cm.codeLanguages.find(lang => lang.name === "Rust").support.language;
  editor.applyEditorPerformanceMode({ path: "a.rs" });
  expect(rust.isActiveAt(view.state, 0)).toBe(true);
  editor.applyEditorPerformanceMode({ path: "a.rs", isLargeFile: true });
  expect(rust.isActiveAt(view.state, 0)).toBe(false);
  editor.switchEditorTab(1, "b");
  editor.switchEditorTab(0, "a", { path: "a.rs" });
  expect(rust.isActiveAt(view.state, 0)).toBe(true);
  editor.applyEditorPerformanceMode({ path: "a.md" });
  expect(cm.markdownLanguage.isActiveAt(view.state, 0)).toBe(true);
}));

function withWorkspace(run) {
  const before = { ...state };
  const previousDom = { ...dom };
  const element = () => ({
    dataset: {}, classList: { add() {}, remove() {}, toggle(name, on) { this[name] = on; } },
    setAttribute() {}, addEventListener() {}, appendChild() {}, querySelectorAll: () => [],
  });
  globalThis.document = { createElement: element };
  try {
    for (const key of ["tabList", "folderTree", "quickOpen", "emptyState", "workspace",
      "statusPath", "statusEol", "preview", "previewPane", "outlineList", "outlinePane",
      "btnOutline", "miOutline"]) dom[key] = element();
    state.displayPrefs = { ...state.displayPrefs, outlineOpen: true };
    run();
  } finally {
    Object.assign(dom, previousDom);
    Object.assign(state, before);
    delete globalThis.document;
  }
}

test("Save As switches Markdown to Python without losing pending edits or continuing lists", () => withTab(() =>
  withWorkspace(() => {
    const local = { id: 0, title: "a.md", path: "a.md", dirty: true, revision: 3 };
    const saved = { id: 0, title: "a.py", path: "a.py", dirty: false, revision: 2 };
    state.workspace = { activeTabId: 0, activeTab: { ...local, content: "1. a" }, tabs: [local] };
    state.outlineHeadings = [{ text: "Old heading" }];
    dom.preview.innerHTML = "<h1>Old heading</h1>";
    editor.switchEditorTab(0, "1. a", { path: local.path });
    expect(cm.markdownLanguage.isActiveAt(view.state, 0)).toBe(true);
    view.dispatch({ changes: { from: 4, insert: "b" }, selection: { anchor: 5 } });
    state.editFlushPromise = new Promise(() => {});

    applyWorkspace({ activeTabId: 0, activeTab: { ...saved, content: "1. " }, tabs: [saved] });

    const python = cm.codeLanguages.find(lang => lang.name === "Python").support.language;
    expect(python.isActiveAt(view.state, 0)).toBe(true);
    expect(editor.handleListEnterCommand(view)).toBe(false);
    expect(editor.getEditorText()).toBe("1. ab");
    const merged = { ...saved, dirty: true, revision: 3 };
    expect(state.workspace.activeTab).toEqual({ ...merged, content: "1. a" });
    expect(state.workspace.tabs).toEqual([merged]);
    expect(state.viewMode).toBe("edit");
    expect(dom.preview.innerHTML).toBe("");
    expect(state.outlineHeadings).toEqual([]);
    expect(dom.outlinePane.classList.hidden).toBe(true);
  })
));

test("switching to Python hides the outline and returning to Markdown restores it", () => withTab(() =>
  withWorkspace(() => {
    state.preferredViewMode = "edit";
    const md = { id: 1, path: "a.md", content: "# Heading" };
    const py = { id: 0, path: "a.py", content: "pass" };
    const select = activeTab => applyWorkspace({ activeTabId: activeTab.id, activeTab, tabs: [md, py] });
    select(md);
    select(py);
    expect(dom.outlinePane.classList.hidden).toBe(true);
    expect(dom.btnOutline.disabled).toBe(true);
    expect(dom.miOutline.disabled).toBe(true);
    expect(state.displayPrefs.outlineOpen).toBe(true);
    select(md);
    expect(dom.outlinePane.classList.hidden).toBe(false);
    expect(dom.btnOutline.disabled).toBe(false);
    expect(dom.miOutline.disabled).toBe(false);
  })
));

test("non-Markdown Enter leaves lists and numbering to the default keymap", () => withTab(() => {
  for (const path of ["a.py", "a.json", "a.txt"]) {
    const doc = "1. a\n2. b";
    editor.switchEditorTab(0, doc, { path });
    view.dispatch({ selection: { anchor: 4 } });
    expect(editor.handleListEnterCommand(view)).toBe(false);
    expect(view.state.doc.toString()).toBe(doc);
  }
}));

for (const [name, change, options] of [
  ["spellcheck", () => {
    state.displayPrefs.spellcheck = true;
    editor.reconfigureSpellcheck(true);
  }],
  ["wrap", () => {
    state.displayPrefs.wordWrap = false;
    editor.reconfigureWordWrap(false);
  }],
  ["placeholder", () => {
    setLanguage("ja");
    editor.reconfigurePlaceholder(t("editor.placeholder"));
  }],
  ["performance", () => editor.applyEditorPerformanceMode({ readOnly: true }), { readOnly: true }],
]) {
  test(`${name} survives same-tab restore and switching away and back`, () => withTab(() => {
    const before = view.state;
    change();
    const configured = view.state;
    expect(configured === before).toBe(false);
    editor.switchEditorTab(0, "a", options);
    expect(view.state === configured).toBe(true);
    editor.switchEditorTab(1, "b");
    editor.switchEditorTab(0, "a", options);
    expect(view.state === configured).toBe(true);
  }));
}

for (const [isLargeFile, limit] of [[false, 500_000], [true, 200_000]]) {
  test(`selection above ${limit} shows only characters without slicing`, () => withTab(() => {
    state.workspace.activeTab = { isLargeFile };
    view.setState(EditorState.create({
      doc: "a".repeat(limit + 1), selection: { anchor: 0, head: limit },
    }));
    editor.updateCursorAndCounts();
    expect(dom.statusCounts.textContent.endsWith(`Selected: 1 words · ${limit} chars`)).toBe(true);
    view.dispatch({ selection: { anchor: 0, head: limit + 1 } });
    const doc = view.state.doc;
    doc.sliceString = () => { throw new Error("oversized selection read"); };
    try {
      editor.updateCursorAndCounts();
      expect(dom.statusCounts.textContent.endsWith(`Selected: ${limit + 1} chars`)).toBe(true);
    } finally {
      delete doc.sliceString;
    }
  }));
}
