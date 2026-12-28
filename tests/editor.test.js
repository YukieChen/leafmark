import { test, expect, mock } from "bun:test";
import { setLanguage, t } from "../frontend/i18n.js";
import { EditorState, history, undo } from "../frontend/vendor/codemirror-bundle.js";

// state.js resolves browser references at import time. The commands use real CM states.
const core = { async invoke(command) { throw new Error(`Unexpected command: ${command}`); } };
const events = new Map();
globalThis.window = { __TAURI__: { core, event: { listen: (name, fn) => events.set(name, fn) } } };
globalThis.document = { getElementById: () => null, querySelectorAll: () => [] };
const editor = await import("../frontend/modules/editor.js");
const { dom, state, editBuffer } = await import("../frontend/modules/state.js");
delete globalThis.document;
delete globalThis.window;
const { applyWorkspace, handleEditorInput, handleReloadTabFromDisk, handleNewTab, handleSaveAll, openFilePaths, setupTauriEvents } =
  await import("../frontend/app.js");
// Isolate the cross-tab scenario's workspace version and revision history.
const crossTabApp = await import("../frontend/app.js?cross-tab");
await setupTauriEvents();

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
let paste;
const view = {
  scrollDOM: {},
  focus() {},
  requestMeasure() {},
  setState(next) { this.state = next; },
  dispatch(spec) {
    const transaction = this.state.update(spec);
    this.state = transaction.state;
    if (transaction.docChanged) {
      for (const listener of this.state.facet(cm.EditorView.updateListener)) listener(transaction);
    }
  },
};
dom.editorHost = {};
dom.statusCursor = {};
dom.statusCounts = {};
mock.module("../frontend/vendor/codemirror-bundle.js", () => ({
  ...cm,
  EditorView: new Proxy(cm.EditorView, {
    get(target, key) {
      if (key !== "domEventHandlers") return target[key];
      return handlers => {
        if (handlers.paste) paste = handlers.paste;
        return target.domEventHandlers(handlers);
      };
    },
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

let rafId = 0;
async function withTab(run) {
  const callbacks = new Map();
  globalThis.requestAnimationFrame = fn => {
    callbacks.set(++rafId, fn);
    return rafId;
  };
  globalThis.cancelAnimationFrame = id => callbacks.delete(id);
  try {
    editor.switchEditorTab(0, "a", { resetState: true });
    await run(callbacks);
  } finally {
    editor.deleteEditorTabState(0);
    editor.deleteEditorTabState(1);
    editor.deleteEditorTabState(2);
    delete globalThis.requestAnimationFrame;
    delete globalThis.cancelAnimationFrame;
    state.displayPrefs.wordWrap = true;
    state.displayPrefs.spellcheck = false;
    state.workspace.activeTab = null;
    setLanguage("en");
  }
}

function bracketTab(doc, ranges, options = {}) {
  editor.switchEditorTab(0, doc, { resetState: true, ...options });
  const EditorSelection = view.state.selection.constructor;
  const selection = EditorSelection.create(ranges.map(([anchor, head = anchor]) =>
    EditorSelection.range(anchor, head)));
  view.dispatch({ selection });
  return selection;
}

function typeBracket(text) {
  const { from, to } = view.state.selection.main;
  return view.state.facet(cm.EditorView.inputHandler).some(run => run(view, from, to, text));
}

function expectBracketEdit(doc, ranges) {
  expect(editor.getEditorText()).toBe(doc);
  expect(view.state.selection.ranges.map(r => [r.anchor, r.head])).toEqual(ranges);
}

for (const [open, close] of ["()", "[]", "{}", "``", '""']) {
  test(`${open} completes at EOF and ${close} skips the existing closer`, () => withTab(() => {
    bracketTab("", [[0]]);
    expect(typeBracket(open)).toBe(true);
    expectBracketEdit(open + close, [[1, 1]]);
    expect(typeBracket(close)).toBe(true);
    expectBracketEdit(open + close, [[2, 2]]);
  }));

  test(`Backspace removes both halves of ${open}${close}`, () => withTab(() => {
    bracketTab(open + close, [[1]]);
    const binding = view.state.facet(cm.keymap).flat().find(b => b.key === "Backspace");
    expect(binding.run(view)).toBe(true);
    expectBracketEdit("", [[0, 0]]);
  }));
}

for (const [open, close] of ["{}", "``", '""']) {
  test(`${open} wraps a selection and keeps its contents selected`, () => withTab(() => {
    bracketTab("中文", [[0, 2]]);
    expect(typeBracket(open)).toBe(true);
    expectBracketEdit(open + "中文" + close, [[1, 3]]);
  }));
}

test("three backticks form a fence without a fourth backtick", () => withTab(() => {
  bracketTab("", [[0]]);
  for (const tick of "```") expect(typeBracket(tick)).toBe(true);
  expectBracketEdit("```", [[3, 3]]);
  bracketTab("```", [[2]]);
  expect(editor.handleAutoCloseBracketBackspace(view)).toBe(false);
}));

for (const quote of ['"', "`"]) {
  test(`${quote} inserts literally before an escaped closer`, () => withTab(() => {
    bracketTab(`${quote}a\\${quote}`, [[3]]);
    expect(typeBracket(quote)).toBe(true);
    expectBracketEdit(`${quote}a\\${quote}${quote}`, [[4, 4]]);
  }));

  test(`${quote} skips the closer after two backslashes`, () => withTab(() => {
    const doc = `${quote}a\\\\${quote}`;
    bracketTab(doc, [[4]]);
    expect(typeBracket(quote)).toBe(true);
    expectBracketEdit(doc, [[5, 5]]);
  }));

  test(`${quote} inserts, skips, wraps backwards and pairs in one undo step`, () => withTab(() => {
    const original = `a ${quote} bc `;
    const selection = bracketTab(original, [[0], [2], [6, 4], [7]]);
    expect(typeBracket(quote)).toBe(true);
    expectBracketEdit(`${quote}a ${quote} ${quote}bc${quote} ${quote}${quote}`,
      [[1, 1], [4, 4], [8, 6], [11, 11]]);
    expect(editor.undoEditor()).toBe(true);
    expectBracketEdit(original, selection.ranges.map(r => [r.anchor, r.head]));
  }));

  test(`${quote} input and paired deletion respect read-only and composition`, () => withTab(() => {
    for (const readOnly of [true, false]) {
      bracketTab(quote + quote, [[1]], { readOnly });
      const target = readOnly ? view : { ...view, composing: true };
      const before = target.state;
      expect(editor.handleAutoCloseBracketInput(target, 1, 1, quote)).toBe(false);
      expect(editor.handleAutoCloseBracketBackspace(target)).toBe(false);
      expect(target.state).toBe(before);
    }
  }));

  test(`${quote} respects escape parity and ASCII word boundaries`, () => withTab(() => {
    for (const prefix of ["\\", "\\\\", "\\\\\\", "foo"]) {
      bracketTab(prefix, [[prefix.length]]);
      expect(typeBracket(quote)).toBe(true);
      const pair = prefix === "\\\\" || (prefix === "foo" && quote === "`");
      expectBracketEdit(prefix + quote.repeat(pair ? 2 : 1), [[prefix.length + 1, prefix.length + 1]]);
    }
    for (const suffix of ["a", "Z", "0", "_"]) {
      bracketTab(suffix, [[0]]);
      expect(typeBracket(quote)).toBe(true);
      expectBracketEdit(quote + suffix, [[1, 1]]);
    }
  }));
}

test("mixed opening inserts, wraps backwards and pairs in one undo step", () => withTab(() => {
  const original = "a bc ";
  const selection = bracketTab(original, [[0], [4, 2], [5]]);
  expect(typeBracket("(")).toBe(true);
  expectBracketEdit("(a (bc) ()", [[1, 1], [6, 4], [9, 9]]);
  expect(editor.undoEditor()).toBe(true);
  expect(editor.getEditorText()).toBe(original);
  expect(view.state.selection.eq(selection)).toBe(true);
}));

test("only matching empty cursors skip a closer; others insert or replace", () => withTab(() => {
  bracketTab("a ] xy", [[0], [2], [4, 6]]);
  expect(typeBracket("]")).toBe(true);
  expectBracketEdit("]a ] ]", [[1, 1], [4, 4], [6, 6]]);
}));

test("mixed Backspace handles start, pair, emoji, selection and ordinary character together", () => withTab(() => {
  const original = "a() 🚀 xy z";
  const selection = bracketTab(original, [[0], [2], [6], [7, 9], [11]]);
  expect(editor.handleAutoCloseBracketBackspace(view)).toBe(true);
  expectBracketEdit("a   ", [[0, 0], [1, 1], [2, 2], [3, 3], [4, 4]]);
  expect(editor.undoEditor()).toBe(true);
  expect(editor.getEditorText()).toBe(original);
  expect(view.state.selection.eq(selection)).toBe(true);
}));

test("paired Backspace leaves an active IME composition untouched", () => withTab(() => {
  bracketTab("()", [[1]]);
  const composing = { ...view, composing: true };
  expect(editor.handleAutoCloseBracketBackspace(composing)).toBe(false);
  expect(composing.state).toBe(view.state);
}));

test("mixed Backspace removes the entire joined emoji beside a pair", () => withTab(() => {
  bracketTab("() 👩‍💻", [[1], [8]]);
  expect(editor.handleAutoCloseBracketBackspace(view)).toBe(true);
  expectBracketEdit(" ", [[0, 0], [1, 1]]);
}));

test("alphanumeric suffixes, unmatched closers and ordinary Backspace fall through", () => withTab(() => {
  bracketTab("aZ9", [[0], [1], [2]]);
  const before = view.state;
  expect(typeBracket("[")).toBe(false);
  expect(typeBracket(")")).toBe(false);
  expect(editor.handleAutoCloseBracketBackspace(view)).toBe(false);
  expect(view.state).toBe(before);
}));

test("read-only tabs reject bracket input and paired deletion", () => withTab(() => {
  bracketTab("()", [[1]], { readOnly: true });
  const before = view.state;
  expect(typeBracket("(")).toBe(false);
  expect(typeBracket(")")).toBe(false);
  expect(editor.handleAutoCloseBracketBackspace(view)).toBe(false);
  expect(view.state).toBe(before);
}));

test("composition and multi-character input bypass bracket completion", () => withTab(() => {
  bracketTab("()", [[1]]);
  const before = view.state;
  expect(editor.handleAutoCloseBracketInput({ ...view, composing: true }, 1, 1, "[")).toBe(false);
  expect(typeBracket("[]")).toBe(false);
  expect(view.state).toBe(before);
}));

test("Replace All undoes to the live edit, not the cached tab", () => withTab(() => {
  editor.switchEditorTab(0, "A", { resetState: true });
  view.dispatch({ changes: { from: 0, to: 1, insert: "B" }, userEvent: "input.type" });
  expect(editor.getEditorText()).toBe("B");
  editor.switchEditorTab(0, "C");
  expect(editor.getEditorText()).toBe("C");
  expect(editor.undoEditor()).toBe(true);
  expect(editor.getEditorText()).toBe("B");
}));

function withImageTab(run) {
  return withTab(async () => {
    const { workspace } = state;
    const { statusMessage } = dom;
    const { invoke } = core;
    state.workspace = { activeTabId: 0, activeTab: { id: 0, path: "a.md" }, tabs: [] };
    dom.statusMessage = { classList: { toggle() {} } };
    try {
      await run();
    } finally {
      clearTimeout(state.statusClearTimer);
      state.statusClearTimer = null;
      state.workspace = workspace;
      dom.statusMessage = statusMessage;
      core.invoke = invoke;
    }
  });
}

async function pasteImage() {
  const { FileReader } = globalThis;
  globalThis.FileReader = class {
    readAsDataURL() { this.result = "data:image/png;base64,AA=="; this.onload(); }
  };
  const finished = new Promise(resolve => {
    Object.defineProperty(dom.statusMessage, "textContent", { set: resolve });
  });
  try {
    const item = { kind: "file", type: "image/png", getAsFile: () => ({ size: 1 }) };
    expect(paste({ clipboardData: { items: [item] }, preventDefault() {} }, view)).toBe(true);
    return await finished;
  } finally {
    if (FileReader === undefined) delete globalThis.FileReader;
    else globalThis.FileReader = FileReader;
  }
}

test("clipboard image cannot modify a tab that became read-only while saving", () => withImageTab(async () => {
  core.invoke = async () => {
    editor.applyEditorPerformanceMode({ readOnly: true });
    return "pic.png";
  };
  const status = await pasteImage();
  expect(view.state.readOnly).toBe(true);
  expect(editor.getEditorText()).toBe("a");
  expect(status).toBe(t("image.readOnlyPaste"));
}));

test("clipboard image follows the selected text through edits while saving", () => withImageTab(async () => {
  editor.switchEditorTab(0, "abc", { resetState: true });
  view.dispatch({ selection: { anchor: 1, head: 2 } });
  core.invoke = async () => {
    view.dispatch({ changes: { from: 0, insert: "X" }, selection: { anchor: 0 } });
    return "pic.png";
  };
  await pasteImage();
  expect(editor.getEditorText()).toBe("Xa![](pic.png)c");
}));

test("mixed drop aborts image import after open failure; image-only drop still inserts", () => withImageTab(async () => {
  const calls = [];
  core.invoke = async cmd => {
    calls.push(cmd);
    if (cmd === "open_files") throw new Error("missing");
    return "pic.png";
  };
  const overlay = dom.dropOverlay;
  dom.dropOverlay = { classList: { add() {} } };
  try {
    const drop = paths => events.get("tauri://drag-drop")({ payload: { paths } });
    await drop(["missing.md", "pic.png"]);
    expect(calls).toEqual(["open_files"]);
    expect(editor.getEditorText()).toBe("a");
    await drop(["pic.png"]);
    expect(editor.getEditorText()).toBe("![](pic.png)a");
  } finally {
    dom.dropOverlay = overlay;
  }
}));

for (const openedTabIds of [[0], []]) {
  test(`#100: resolved open errors with ${openedTabIds.length} opened tabs stop mixed drop`, () =>
    withImageTab(() => withWorkspace(async () => {
      const tab = { id: 0, path: "a.txt", content: "a", revision: 0 };
      state.workspace = { activeTabId: 0, activeTab: tab, tabs: [tab] };
      dom.dropOverlay = { classList: { add() {} } };
      const imports = [];
      core.invoke = async (cmd, args) => {
        if (cmd === "open_files") return {
          workspace: state.workspace, openedTabIds, errors: [{ path: "missing.md", message: "missing" }],
        };
        if (cmd === "import_dropped_image") imports.push(args.tabId);
        return "pic.png";
      };
      const drop = paths => events.get("tauri://drag-drop")({ payload: { paths } });
      try {
        await drop([...(openedTabIds.length ? ["a.txt"] : []), "missing.md", "pic.png"]);
        expect(imports).toEqual([]);
        expect(editor.getEditorText()).toBe("a");
        expect(dom.statusMessage.textContent).toBe(t("status.openFilesFailedCount", { count: 1, msg: "missing" }));
        await drop(["pic.png"]);
        expect(imports).toEqual([0]);
        expect(editor.getEditorText()).toBe("![](pic.png)a");
      } finally {
        clearTimeout(state.statusClearTimer);
      }
    })));
}

test("#100: mixed drop reports open errors despite pending local input", () => withImageTab(() =>
  withWorkspace(async () => {
    const tab = { id: 0, path: "a.txt", content: "a", revision: 0, dirty: false };
    const workspace = { activeTabId: 0, activeTab: tab, tabs: [tab] };
    state.workspace = workspace;
    dom.dropOverlay = { classList: { add() {} } };
    const opening = Promise.withResolvers();
    const reply = Promise.withResolvers();
    const imports = [];
    core.invoke = async (cmd, args) => {
      if (cmd === "open_files") {
        opening.resolve(args.paths);
        return reply.promise;
      }
      if (cmd === "import_dropped_image") imports.push(args.tabId);
      return "pic.png";
    };
    const paths = ["a.txt", "missing.md", "pic.png"];
    const drop = events.get("tauri://drag-drop")({ payload: { paths } });
    expect(await opening.promise).toEqual(["a.txt", "missing.md"]);
    view.dispatch({ changes: { from: 1, insert: "!" } });
    state.editDebounceTimer = setTimeout(() => {}, 1000);
    try {
      reply.resolve({ workspace, openedTabIds: [0], errors: [{ path: "missing.md", message: "missing" }] });
      await drop;
      expect(imports).toEqual([]);
      expect(editor.getEditorText()).toBe("a!");
      expect(dom.statusMessage.textContent).toBe(t("status.openFilesFailedCount", { count: 1, msg: "missing" }));
    } finally {
      clearTimeout(state.editDebounceTimer);
      clearTimeout(state.statusClearTimer);
    }
  })
));

test("image drop uses the original range even after selection moves", () => withImageTab(async () => {
  core.invoke = async () => "pic.png";
  const pending = editor.handleDroppedImages(["pic.png"]);
  view.dispatch({ selection: { anchor: 0, head: 1 } });
  await pending;
  expect(editor.getEditorText()).toBe("![](pic.png)a");
}));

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

async function withWorkspace(run) {
  const before = { ...state };
  const previousDom = { ...dom };
  const element = () => ({
    dataset: {}, classList: {
      add(name) { this[name] = true; },
      remove(name) { this[name] = false; },
      toggle(name, on) { this[name] = on; },
    },
    setAttribute() {}, addEventListener(name, fn) { this[name] = fn; },
    children: [], appendChild(child) { this.children.push(child); }, querySelectorAll: () => [],
  });
  globalThis.document = Object.assign(new EventTarget(), { createElement: element });
  try {
    for (const key of ["tabList", "folderTree", "quickOpen", "emptyState", "workspace",
      "statusPath", "statusEol", "preview", "previewPane", "outlineList", "outlinePane",
      "btnOutline", "miOutline", "searchResults", "searchSummary", "searchTruncated"]) dom[key] = element();
    state.displayPrefs = { ...state.displayPrefs, outlineOpen: true };
    const pending = run();
    if (pending) await pending;
  } finally {
    for (const tab of state.workspace.tabs) editBuffer.clearTab(tab.id);
    Object.assign(dom, previousDom);
    Object.assign(state, before);
    delete globalThis.document;
  }
}

function withCheckpoint(app, run) {
  return withTab(() => withWorkspace(async () => {
    const timers = { setTimeout, clearTimeout };
    const { invoke } = core;
    const a = { id: 0, path: "a.txt", content: "old", revision: 0, dirty: false };
    const b = { id: 1, path: "b.txt", content: "other", revision: 0, dirty: false };
    const select = (tab, stateVersion) => app.applyWorkspace({
      stateVersion, activeTabId: tab.id, activeTab: { ...tab }, tabs: [{ ...a }, { ...b }],
    });
    function type(text) {
      view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: text } });
      app.handleEditorInput();
    }
    try {
      globalThis.setTimeout = fn => () => fn();
      globalThis.clearTimeout = () => {};
      dom.statusMessage = { textContent: "", classList: { toggle() {} } };
      select(a, 1);
      await run({ a, b, select, type });
    } finally {
      state.recoveryScheduler.cancel();
      editBuffer.resetForTab();
      Object.assign(globalThis, timers);
      core.invoke = invoke;
    }
  }));
}

function closeFirstTab() {
  const button = dom.tabList.children[0].children.find(child => child.className === "tab-close");
  return button.click({ stopPropagation() {} });
}

const removedApp = await import("../frontend/app.js?removed-tab");
test("#111 only an accepted workspace removal discards a failed background tab", () =>
  withCheckpoint(removedApp, async ({ b }) => {
    await editBuffer.trackFlush(1, Promise.resolve(false), "unsynced B");
    const a = state.workspace.activeTab;
    const remaining = { activeTabId: a.id, activeTab: a, tabs: [a] };
    removedApp.applyWorkspace({ ...remaining, stateVersion: 0 });
    expect(editBuffer.getFailedTabs()).toEqual([[b.id, "unsynced B"]]);
    removedApp.applyWorkspace({ ...remaining, stateVersion: 2 });
    expect(editBuffer.hasAnyPending()).toBe(false);
    expect(editBuffer.getPendingContent(b.id)).toBeUndefined();
  }));

const closeFailedApp = await import("../frontend/app.js?close-failed");
test("#111 closing A after its write fails preserves B's failed edit", () =>
  withCheckpoint(closeFailedApp, async ({ b, select, type }) => {
    const started = Promise.withResolvers();
    const reply = Promise.withResolvers();
    core.invoke = async (cmd, args) => {
      if (cmd === "close_tab") {
        started.resolve(args.tabId);
        return reply.promise;
      }
      if (cmd === "update_tab_content") throw new Error("offline");
      throw new Error(cmd);
    };
    const closing = closeFirstTab();
    expect(await started.promise).toBe(0);
    type("A");
    select(b, 2);
    await state.editFlushPromise;
    type("B");
    await state.editDebounceTimer();
    expect(editBuffer.getFailedTabs()).toEqual([[0, "A"], [1, "B"]]);
    reply.resolve({ closed: true, workspace: {
      stateVersion: 3, activeTabId: 1, activeTab: b, tabs: [b],
    } });
    expect(await closing).toBe(true);
    expect(editBuffer.getFailedTabs()).toEqual([[1, "B"]]);
    expect(editBuffer.getPendingContent(0)).toBeUndefined();
  }));

const closeLateApp = await import("../frontend/app.js?close-late");
test("#111 closing A before its write fails recovers late input without retrying A on save or quit", () =>
  withCheckpoint(closeLateApp, async ({ b, type }) => {
    state.preferredViewMode = "edit";
    const closeStarted = Promise.withResolvers();
    const closeReply = Promise.withResolvers();
    const writeStarted = Promise.withResolvers();
    const writeReply = Promise.withResolvers();
    const draft = { id: 2, content: "", revision: 0, dirty: false, title: "Draft" };
    const snapshot = stateVersion => ({
      stateVersion, activeTabId: 2, activeTab: { ...draft }, tabs: [b, { ...draft }],
    });
    const updates = [];
    const commands = [];
    core.invoke = async (cmd, args) => {
      commands.push(cmd);
      switch (cmd) {
        case "close_tab": closeStarted.resolve(args.tabId); return closeReply.promise;
        case "new_tab": return snapshot(3);
        case "render_markdown": return "";
        case "update_tab_content":
          updates.push(args);
          if (args.tabId === 0) {
            writeStarted.resolve();
            return writeReply.promise;
          }
          Object.assign(draft, { content: args.content, revision: 1, dirty: true });
          return { tabId: args.tabId, revision: 1, dirty: true };
        case "save_all_tabs":
          draft.dirty = false;
          return { workspace: snapshot(4), saved: [{ tabId: 2 }], failed: [], needsSaveAs: [] };
        case "get_workspace": return snapshot(4);
        case "confirm_close_window": return;
        default: throw new Error(cmd);
      }
    };
    const closing = closeFirstTab();
    expect(await closeStarted.promise).toBe(0);
    type("late");
    const flush = state.editDebounceTimer();
    await writeStarted.promise;
    closeReply.resolve({ closed: true, workspace: {
      stateVersion: 2, activeTabId: 1, activeTab: b, tabs: [b],
    } });
    expect(await closing).toBe(true);
    writeReply.reject(new Error("tab closed"));
    await Promise.all([flush, state.editFlushPromise]);
    expect(state.workspace.activeTab).toMatchObject({ id: 2, content: "late", dirty: true });
    expect(editor.getEditorText()).toBe("late");
    expect(editBuffer.getFailedTabs()).toEqual([]);
    expect(editBuffer.hasAnyPending()).toBe(false);
    await closeLateApp.handleSaveAll();
    await events.get("leafmark://close-requested")();
    expect(commands).toContain("save_all_tabs");
    expect(commands).toContain("confirm_close_window");
    expect(updates).toEqual([{ tabId: 0, content: "late" }, { tabId: 2, content: "late" }]);
  }));

const failedApp = await import("../frontend/app.js?failed-flush");
test("#111 failed outgoing edit survives tab selection and blocks closing until retry succeeds", () =>
  withCheckpoint(failedApp, async ({ a, b, type }) => {
    const opening = Promise.withResolvers();
    const reply = Promise.withResolvers();
    const snapshot = (tab, stateVersion) => ({
      stateVersion, activeTabId: tab.id, activeTab: { ...tab }, tabs: [{ ...a }, { ...b }],
    });
    let tabA;
    dom.tabList.appendChild = item => { if (item.dataset.tabId === "0") tabA = item; };
    const updates = [];
    const commands = [];
    let offline = true;
    core.invoke = async (cmd, args) => {
      commands.push(cmd);
      switch (cmd) {
        case "new_tab": opening.resolve(); return reply.promise;
        case "set_active_tab": return snapshot(a, 3);
        case "get_workspace": return snapshot(b, 2);
        case "confirm_close_window": return;
        case "update_tab_content":
          updates.push(args);
          if (offline) throw new Error("offline");
          Object.assign([a, b][args.tabId], { content: args.content, dirty: true, revision: 1 });
          return { tabId: args.tabId, dirty: true, revision: 1 };
        case "save_all_tabs":
          return { workspace: snapshot(a, 4), failed: [], saved: [], needsSaveAs: [] };
        default: throw new Error(cmd);
      }
    };
    const creating = failedApp.handleNewTab();
    await opening.promise;
    type("unsynced A");
    reply.resolve(snapshot(b, 2));
    await creating;
    await Promise.allSettled([state.editFlushPromise]);
    expect(state.workspace.activeTabId).toBe(1);
    const pending = [editBuffer.getPendingContent(0), editBuffer.hasAnyPending()];
    const close = events.get("leafmark://close-requested");
    await close();
    expect(commands).not.toContain("confirm_close_window");
    expect(pending).toEqual(["unsynced A", true]);
    expect(updates).toHaveLength(2);
    await failedApp.handleReloadTabFromDisk(1);
    await failedApp.handleSaveAll();
    expect(commands).not.toContain("reload_tab_from_disk");
    expect(commands).not.toContain("save_all_tabs");
    expect(await tabA.click()).toBe(true);
    expect(editor.getEditorText()).toBe("unsynced A");
    expect(state.workspace.activeTab).toMatchObject({ id: 0, dirty: true });
    const attempts = updates.length;
    await close();
    expect(updates).toHaveLength(attempts + 1);
    expect(commands).not.toContain("confirm_close_window");
    offline = false;
    await failedApp.handleSaveAll();
    expect(commands).toContain("save_all_tabs");
    expect(a).toMatchObject({ content: "unsynced A", dirty: true });
    expect(state.workspace.activeTab.dirty).toBe(true);
    expect(editBuffer.getPendingContent(0)).toBeUndefined();
    expect(editBuffer.hasAnyPending()).toBe(false);
  }));

const batchApp = await import("../frontend/app.js?failed-batch");
test("#111 a failing live edit does not starve another tab's retry", () =>
  withCheckpoint(batchApp, async ({ b, select, type }) => {
    const writes = [];
    core.invoke = async (cmd, args) => {
      if (cmd !== "update_tab_content") throw new Error(cmd);
      writes.push(args);
      if (writes.length === 1 || args.tabId === b.id) throw new Error("offline");
      return { tabId: args.tabId, revision: 1, dirty: true };
    };
    type("A");
    select(b, 2);
    await state.editFlushPromise;
    type("B");
    await batchApp.handleSaveAll();
    expect(editBuffer.getFailedTabs()).toEqual([[1, "B"]]);
    expect(state.workspace.tabs[0].dirty).toBe(true);
    expect(editor.getEditorText()).toBe("B");
  }));

const checkpointApp = await import("../frontend/app.js?checkpoint");
test("#106 recovery waits for the outgoing tab's queued final edit", () =>
  withCheckpoint(checkpointApp, async ({ b, select, type }) => {
    const started = Promise.withResolvers();
    const release = Promise.withResolvers();
    const events = [];
    core.invoke = async (cmd, args) => {
      if (cmd === "save_recovery_snapshot") return events.push("snapshot");
      if (cmd !== "update_tab_content") throw new Error(cmd);
      started.resolve();
      await release.promise;
      events.push(args.content);
      return { tabId: args.tabId, revision: events.length, dirty: true };
    };
    type("first");
    const first = state.editDebounceTimer();
    await started.promise;
    type("local");
    select(b, 2);
    const last = state.editFlushPromise;
    const checkpoint = state.recoveryDebounceTimer();
    release.resolve();
    await Promise.all([first, last, checkpoint]);
    expect(events).toEqual(["first", "local", "snapshot"]);
    expect(state.recoveryScheduler.phase).toBe("idle");
    expect(editBuffer.hasAnyPending()).toBe(false);
  }));

const returnApp = await import("../frontend/app.js?return-pending");
test("#106 returning to A uses its pending text before and after ACK", () =>
  withCheckpoint(returnApp, async ({ a, b, select, type }) => {
    const started = Promise.withResolvers();
    const release = Promise.withResolvers();
    const updates = [];
    core.invoke = async (cmd, args) => {
      if (cmd !== "update_tab_content") throw new Error(cmd);
      updates.push(args);
      started.resolve();
      await release.promise;
      return { tabId: args.tabId, revision: updates.length, dirty: true };
    };
    type("local");
    select(b, 2);
    await started.promise;
    select(a, 3);
    const beforeAck = [editor.getEditorText(), state.workspace.activeTab.content,
      state.workspace.activeTab.dirty, state.workspace.tabs[0].dirty];
    release.resolve();
    await state.editFlushPromise;
    expect(beforeAck).toEqual(["local", "local", true, true]);
    expect(editor.getEditorText()).toBe("local");
    expect(state.workspace.activeTab).toMatchObject({ content: "local", revision: 1 });
    view.dispatch({ changes: { from: view.state.doc.length, insert: "!" } });
    returnApp.handleEditorInput();
    await state.editDebounceTimer();
    expect(updates).toEqual([{ tabId: 0, content: "local" }, { tabId: 0, content: "local!" }]);
  }));

const queuedApp = await import("../frontend/app.js?queued-ack");
test("#106 an earlier clean ACK preserves A's queued text and dirty flags after returning", () =>
  withCheckpoint(queuedApp, async ({ a, b, select, type }) => {
    const started = [Promise.withResolvers(), Promise.withResolvers()];
    const replies = [Promise.withResolvers(), Promise.withResolvers()];
    const updates = [];
    core.invoke = async (cmd, args) => {
      if (cmd !== "update_tab_content") throw new Error(cmd);
      const index = updates.push(args) - 1;
      if (index < 2) {
        started[index].resolve();
        await replies[index].promise;
      }
      return { tabId: args.tabId, revision: index + 1, dirty: args.content !== a.content };
    };
    type("old");
    const first = state.editDebounceTimer();
    await started[0].promise;
    type("local");
    select(b, 2);
    const second = state.editFlushPromise;
    select(a, 3);
    replies[0].resolve();
    await started[1].promise;
    try {
      expect(editor.getEditorText()).toBe("local");
      expect(state.workspace.activeTab.content).toBe("local");
      expect(state.workspace.activeTab.dirty).toBe(true);
      expect(state.workspace.tabs[0].dirty).toBe(true);
      expect(editBuffer.getPendingContent(0)).toBe("local");
    } finally {
      replies[1].resolve();
      await Promise.all([first, second]);
    }
    view.dispatch({ changes: { from: view.state.doc.length, insert: "!" } });
    queuedApp.handleEditorInput();
    await state.editDebounceTimer();
    expect(updates).toEqual(["old", "local", "local!"].map(content => ({ tabId: 0, content })));
    expect(state.workspace.activeTab.content).toBe("local!");
  }));

const cancelApp = await import("../frontend/app.js?cancel-checkpoint");
test("#106 cancelled recovery cannot announce or deduplicate the next skipped count", () =>
  withCheckpoint(cancelApp, async () => {
    const started = Promise.withResolvers();
    const reply = Promise.withResolvers();
    core.invoke = cmd => {
      if (cmd !== "save_recovery_snapshot") throw new Error(cmd);
      started.resolve();
      return reply.promise;
    };
    state.workspace.tabs[0].dirty = true;
    const scheduler = state.recoveryScheduler;
    scheduler.schedule();
    const old = scheduler.timer();
    await started.promise;
    scheduler.cancel();
    scheduler.resumeAfterFailedClose();
    reply.resolve({ skippedCount: 4 });
    await old;
    expect(dom.statusMessage.textContent).toBe("");
    await scheduler.timer();
    expect(dom.statusMessage.textContent).toBe(t("status.recoverySkipped", { count: 4 }));
    expect(scheduler.phase).toBe("idle");
  }));

test("#101: later Rust commit wins despite earlier Replace All request", () => withTab(() =>
  withWorkspace(async () => {
    const { initSearch, handleReplaceAll } = await import("../frontend/modules/search.js");
    const { invoke } = core;
    const started = Promise.withResolvers();
    const reply = Promise.withResolvers();
    const tab = { id: 0, path: "a.txt", content: "a", revision: 0, dirty: false };
    const first = { stateVersion: 1, tabs: [tab], activeTabId: 0, activeTab: tab };
    const changed = { ...tab, content: "b", revision: 1, dirty: true };
    const second = { ...first, stateVersion: 2, tabs: [changed], activeTab: changed };
    state.workspace = first;
    state.searchOptions = { scope: "allOpenTabs" };
    dom.searchInput = { value: "a" };
    dom.replaceInput = { value: "b" };
    dom.searchError = { classList: { add() {}, remove() {} } };
    dom.statusMessage = { classList: { toggle() {} } };
    const recovery = [];
    initSearch({ beginWorkspaceMutation: () => 1, applyWorkspace,
      flushPendingEdit: async () => true,
      scheduleRecoverySnapshot: ms => recovery.push([ms, state.workspace.tabs[0].dirty]) });
    core.invoke = async cmd => {
      if (cmd === "search_documents") return { matches: [] };
      if (cmd !== "replace_all_documents") throw new Error(cmd);
      started.resolve();
      return reply.promise;
    };
    try {
      const pending = handleReplaceAll();
      await started.promise;
      expect(applyWorkspace(first, { seq: 2 })).toBe(true);
      reply.resolve({ workspace: second, totalReplacements: 1, affectedTabs: 1 });
      await pending;
      expect(editor.getEditorText()).toBe("b");
      expect(state.workspace.tabs[0].dirty).toBe(true);
      expect(state.workspace.activeTab.dirty).toBe(true);
      expect(recovery).toEqual([[300, true]]);
      expect(applyWorkspace({ ...first, activeTab: null, activeTabId: null }, { seq: 3 })).toBe(false);
      expect(applyWorkspace(second, { seq: 1 })).toBe(true);
      view.dispatch({ changes: { from: 1, insert: "!" } });
      state.editFlushPromise = new Promise(() => {});
      state.editFlushByTab = new Map([[0, state.editFlushPromise]]);
      expect(applyWorkspace({ ...second, stateVersion: 3 }, { seq: 1 })).toBe(false);
      expect(editor.getEditorText()).toBe("b!");
    } finally {
      clearTimeout(state.statusClearTimer);
      core.invoke = invoke;
    }
  })
));

test("#101: Replace All updates B while A is still flushing", () => withImageTab(() =>
  withWorkspace(async () => {
    const { initSearch, handleReplaceAll } = await import("../frontend/modules/search.js");
    const a = { id: 0, path: "a.txt", content: "a", revision: 0, dirty: false };
    const b = { id: 1, path: "b.txt", content: "leaf", revision: 0, dirty: false };
    state.workspace = { stateVersion: 1, tabs: [a, b], activeTabId: 0, activeTab: a };
    state.searchOptions = { scope: "allOpenTabs" };
    dom.searchInput = { value: "leaf" };
    dom.replaceInput = { value: "tree" };
    dom.searchError = { classList: { add() {}, remove() {} } };
    const recovery = [];
    initSearch({ beginWorkspaceMutation: () => 0, applyWorkspace: crossTabApp.applyWorkspace,
      flushPendingEdit: async () => true, scheduleRecoverySnapshot: ms => recovery.push(ms) });
    const replacing = Promise.withResolvers();
    const replaceReply = Promise.withResolvers();
    const opening = Promise.withResolvers();
    const openReply = Promise.withResolvers();
    const flushing = Promise.withResolvers();
    const flushReply = Promise.withResolvers();
    core.invoke = async (cmd, args) => {
      switch (cmd) {
        case "replace_all_documents": replacing.resolve(); return replaceReply.promise;
        case "open_files": opening.resolve(); return openReply.promise;
        case "update_tab_content": flushing.resolve(args); return flushReply.promise;
        case "search_documents": return { matches: [] };
        default: throw new Error(cmd);
      }
    };
    try {
      const replace = handleReplaceAll();
      await replacing.promise;
      const open = crossTabApp.openFilePaths(["b.txt"]);
      await opening.promise;
      view.dispatch({ changes: { from: 1, insert: "!" } });
      crossTabApp.handleEditorInput();
      const workspace = { stateVersion: 2, tabs: [a, b], activeTabId: 1, activeTab: b };
      openReply.resolve({ workspace, openedTabIds: [1], errors: [] });
      await open;
      expect(editor.getEditorText()).toBe("leaf");
      expect(await flushing.promise).toEqual({ tabId: 0, content: "a!" });
      const changed = { ...b, content: "tree", revision: 1, dirty: true };
      replaceReply.resolve({ totalReplacements: 1, affectedTabs: 1,
        workspace: { ...workspace, stateVersion: 3, tabs: [a, changed], activeTab: changed } });
      await replace;
      expect(editor.getEditorText()).toBe("tree");
      expect(state.workspace.activeTab).toMatchObject(changed);
      expect(state.workspace.tabs[1]).toMatchObject({ revision: 1, dirty: true });
      expect(recovery).toEqual([300]);
    } finally {
      flushReply.resolve({ tabId: 0, revision: 1, dirty: true });
      await state.editFlushPromise;
      clearTimeout(state.editDebounceTimer);
      clearTimeout(state.statusClearTimer);
      clearTimeout(state.recoveryDebounceTimer);
      clearInterval(state.recoveryMaxTimer);
    }
    expect(editor.getEditorText()).toBe("tree");
    expect(state.workspace.tabs[0].dirty).toBe(true);
  })
));

test("reload_preserves_edits_made_after_request", () => withTab(() =>
  withWorkspace(async () => {
    const tab = { id: 0, path: "a.txt", revision: 0, content: "a" };
    state.workspace = { activeTabId: 0, activeTab: tab, tabs: [tab] };
    dom.statusMessage = { classList: { toggle() {} } };
    const { invoke } = core;
    const started = Promise.withResolvers();
    const reply = Promise.withResolvers();
    core.invoke = async (cmd, args) => {
      if (cmd === "update_tab_content") return { tabId: 0, revision: 1, dirty: true };
      if (cmd !== "reload_tab_from_disk") throw new Error(cmd);
      started.resolve(args);
      return reply.promise;
    };
    try {
      const pending = handleReloadTabFromDisk(0);
      const args = await started.promise;
      view.dispatch({ changes: { from: 1, insert: "!" } });
      handleEditorInput();
      const disk = { ...tab, revision: 1, content: "disk" };
      reply.resolve({ activeTabId: 0, activeTab: disk, tabs: [disk] });
      await pending;
      expect(editor.getEditorText()).toBe("a!");
      expect(state.editDebounceTimer).not.toBeNull();
      expect(applyWorkspace({ activeTabId: 0, activeTab: disk, tabs: [disk] },
        { resetHistory: true })).toBe(false);
      expect(editor.getEditorText()).toBe("a!");
      expect(undo(view)).toBe(true);
      expect(editor.getEditorText()).toBe("a");
      expect(args).toMatchObject({ tabId: 0, expectedRevision: 0, expectedPath: "a.txt" });
      expect(dom.statusMessage.textContent).toBe(t("status.reloadInterrupted"));
      await handleReloadTabFromDisk(0);
      expect(editor.getEditorText()).toBe("disk");
      const stale = { ...tab, revision: 0, content: "stale" };
      expect(applyWorkspace({ activeTabId: 0, activeTab: stale, tabs: [stale] },
        { resetHistory: true })).toBe(false);
      expect(editor.getEditorText()).toBe("disk");
    } finally {
      clearTimeout(state.editDebounceTimer);
      clearTimeout(state.statusClearTimer);
      clearTimeout(state.recoveryDebounceTimer);
      clearInterval(state.recoveryMaxTimer);
      core.invoke = invoke;
    }
  })
));

test("reload_preserves_input_during_initial_flush", () => withTab(() =>
  withWorkspace(async () => {
    const tab = { id: 0, path: "a.txt", revision: 0, content: "a", dirty: true };
    state.workspace = { activeTabId: 0, activeTab: tab, tabs: [tab] };
    dom.statusMessage = { classList: { toggle() {} } };
    const { invoke } = core;
    const started = Promise.withResolvers();
    const reply = Promise.withResolvers();
    const calls = [];
    core.invoke = async (cmd, args) => {
      calls.push(cmd);
      if (cmd === "update_tab_content") {
        started.resolve(args.content);
        await reply.promise;
        return { tabId: 0, revision: 1, dirty: true };
      }
      const disk = { ...tab, revision: 1, content: "disk" };
      return { activeTabId: 0, activeTab: disk, tabs: [disk] };
    };
    try {
      view.dispatch({ changes: { from: 0, insert: "b" } });
      handleEditorInput();
      const pending = handleReloadTabFromDisk(0);
      expect(await started.promise).toBe("ba");
      view.dispatch({ changes: { from: 2, insert: "!" } });
      handleEditorInput();
      reply.resolve();
      await pending;
      expect(calls).toEqual(["update_tab_content"]);
      expect(dom.statusMessage.textContent).toBe(t("status.reloadInterrupted"));
      expect(editor.getEditorText()).toBe("ba!");
      expect(undo(view)).toBe(true);
      expect(editor.getEditorText()).toBe("ba");
      await handleReloadTabFromDisk(0);
      expect(editor.getEditorText()).toBe("disk");
    } finally {
      clearTimeout(state.editDebounceTimer);
      clearTimeout(state.statusClearTimer);
      clearTimeout(state.recoveryDebounceTimer);
      clearInterval(state.recoveryMaxTimer);
      core.invoke = invoke;
    }
  })
));

for (const action of [handleSaveAll, handleNewTab, openFilePaths]) {
  test(`${action.name} stops when the pending edit fails to sync`, () => withTab(() =>
    withWorkspace(async () => {
      const tab = { id: 0, content: "old" };
      state.workspace = { activeTabId: 0, activeTab: tab, tabs: [tab] };
      state.editDebounceTimer = setTimeout(() => {}, 1000);
      dom.statusMessage = { classList: { toggle() {} } };
      const { invoke } = core;
      const commands = [];
      core.invoke = async command => {
        commands.push(command);
        throw new Error("sync failed");
      };
      try {
        await action(["another.md"]);
        expect(commands).toEqual(["update_tab_content"]);
        expect(editor.getEditorText()).toBe("a");
      } finally {
        clearTimeout(state.statusClearTimer);
        clearTimeout(state.editDebounceTimer);
        core.invoke = invoke;
      }
    })
  ));
}

test("switching tabs flushes the outgoing live text and updates only its summary", () => withTab(() =>
  withWorkspace(async () => {
    const old = { id: 0, path: "a.txt", dirty: false, revision: 0 };
    const next = { id: 1, path: "b.txt", content: "next", dirty: false };
    state.workspace = { activeTabId: 0, activeTab: { ...old, content: "a" }, tabs: [old] };
    view.dispatch({ changes: { from: 1, insert: "!" } });
    const timer = state.editDebounceTimer = setTimeout(() => {}, 1000);
    const invoke = core.invoke;
    const calls = [];
    core.invoke = async (command, args) => {
      calls.push([command, args]);
      return { tabId: args.tabId, dirty: true, revision: 1 };
    };
    try {
      applyWorkspace({ activeTabId: 1, activeTab: next, tabs: [{ ...old }, next] });
      await state.editFlushPromise;
      expect(calls).toEqual([["update_tab_content", { tabId: 0, content: "a!" }]]);
      expect(state.editDebounceTimer).toBeNull();
      expect(state.workspace.tabs[0]).toEqual({ ...old, dirty: true, revision: 1 });
      expect(state.workspace.activeTab.dirty).toBe(false);
      expect(editor.getEditorText()).toBe("next");
    } finally {
      clearTimeout(timer);
      core.invoke = invoke;
    }
  })
));

test("opening a file restores typing from a replaced blank tab into a fresh draft", () => withTab(() =>
  withWorkspace(async () => {
    state.preferredViewMode = "edit";
    const old = { id: 0, path: null, content: "", dirty: false };
    const file = { id: 1, path: "file.txt", content: "disk", dirty: false };
    const draft = { ...old, id: 2, revision: 0 };
    state.workspace = { activeTabId: 0, activeTab: old, tabs: [old] };
    editor.switchEditorTab(0, "", { resetState: true });
    view.dispatch({ changes: { from: 0, insert: "途中輸入" } });
    const timer = state.editDebounceTimer = setTimeout(() => {}, 1000);
    const invoke = core.invoke;
    const writes = [];
    core.invoke = async (command, args) => {
      if (command === "new_tab") return { activeTabId: 2, activeTab: draft, tabs: [file, { ...draft }] };
      if (command === "render_markdown") return "";
      if (command !== "update_tab_content") throw new Error(command);
      writes.push(args);
      return { tabId: args.tabId, dirty: true, revision: 1 };
    };
    try {
      applyWorkspace({ activeTabId: 1, activeTab: file, tabs: [file] });
      await state.editFlushPromise;
      expect(writes).toEqual([{ tabId: 2, content: "途中輸入" }]);
      expect(editor.getEditorText()).toBe("途中輸入");
      expect(state.workspace.tabs[1].dirty).toBe(true);
      expect(file.content).toBe("disk");
    } finally {
      clearTimeout(timer);
      core.invoke = invoke;
      editor.deleteEditorTabState(2);
    }
  })
));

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
    state.editFlushByTab = new Map([[0, state.editFlushPromise]]);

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

test("HTML is previewable but not Markdown", () => {
  for (const path of ["index.HTM", "a.HtMl"]) {
    expect(editor.isHtmlFilePath(path)).toBe(true);
    expect(editor.isPreviewableFilePath(path)).toBe(true);
    expect(editor.isMarkdownFilePath(path)).toBe(false);
  }
  expect(editor.isPreviewableFilePath("test.html.js")).toBe(false);
  expect(editor.isPreviewableFilePath(null)).toBe(true);
});

const htmlApp = await import("../frontend/app.js?html");
test("HTML modes and outline work without enabling Markdown actions; read-only stays edit-only", () =>
  withTab(() => withWorkspace(async () => {
    const actions = ["miFmtBold", "miFmtItalic", "miFmtCode", "miFmtLink",
      "miPrint", "miExportHtml", "miExportPdf", "miExportDocx"];
    for (const key of actions) dom[key] = document.createElement();
    dom.htmlPreviewFrame = document.createElement();
    dom.modeButtons = ["edit", "split", "preview"].map(mode =>
      Object.assign(document.createElement(), { dataset: { mode } }));
    state.preferredViewMode = "edit";
    const select = activeTab => htmlApp.applyWorkspace({ activeTab, activeTabId: activeTab.id, tabs: [activeTab] });
    const tab = { id: 1, content: "<p>test", path: "test.HTM" };
    const original = core.invoke;
    try {
      core.invoke = async () => ({ html: "<html></html>", outline: [] });
      select(tab);
      await Promise.resolve();
      expect(dom.modeButtons.map(b => b.disabled)).toEqual([false, false, false]);
      expect(dom.btnOutline.disabled).toBe(false);
      for (const key of actions) expect(dom[key].disabled).toBe(true);
      expect(editor.applyMarkdownFormat("bold")).toBe(false);
      select({ ...tab, id: 2, readOnly: true });
      expect(dom.modeButtons.map(b => b.disabled)).toEqual([false, true, true]);
      expect(dom.htmlPreviewFrame.srcdoc).toBe("");
    } finally {
      core.invoke = original;
    }
  })));

function withHtmlFrame(run) {
  return withTab(callbacks => withWorkspace(async () => {
    const original = core.invoke;
    const oldScroller = view.scrollDOM;
    const frame = dom.htmlPreviewFrame = document.createElement();
    const win = frame.contentWindow = new EventTarget();
    const pane = { scrollHeight: 1800, clientHeight: 100, scrollTop: 0 };
    const image = new EventTarget();
    let imageHeight = 0;
    const anchors = [[1, 0], [11, 600], [31, 1000]].map(([line, top]) => ({
      getAttribute: () => String(line),
      getBoundingClientRect: () => ({ top: top + (line > 1 ? imageHeight : 0) - pane.scrollTop }),
    }));
    frame.contentDocument = {
      scrollingElement: pane, documentElement: { dataset: {}, style: {} },
      querySelectorAll: selector => selector === "[data-source-line]" ? anchors : [image],
    };
    const scroller = view.scrollDOM = Object.assign(new EventTarget(), {
      scrollHeight: 1000, clientHeight: 100, scrollTop: 0,
    });
    const block = n => ({ from: view.state.doc.line(n + 1).from, top: n * 10, height: 10 });
    view.lineBlockAtHeight = height => block(Math.floor(height / 10));
    view.lineBlockAt = from => block(view.state.doc.lineAt(from).number - 1);
    const paint = () => {
      for (const [id, callback] of [...callbacks]) {
        if (callbacks.delete(id)) callback();
      }
    };
    const tab = { id: 1, path: "test.html", content: "a\n".repeat(99) };
    const select = activeTab => htmlApp.applyWorkspace({ activeTab, activeTabId: activeTab.id, tabs: [activeTab] });
    try {
      state.viewMode = state.preferredViewMode = "split";
      state.displayPrefs.scrollSync = true;
      core.invoke = async cmd => ({ html: cmd === "render_html_preview" ? "<html><body>safe</body></html>" : "" });
      editor.setupScrollSync();
      select(tab);
      await Promise.resolve();
      await run({ frame, pane, win, image, scroller, paint, select, tab, callbacks,
        resize: height => { imageHeight = height; } });
    } finally {
      editor.clearHtmlPreview();
      core.invoke = original;
      view.scrollDOM = oldScroller;
      delete view.lineBlockAtHeight;
      delete view.lineBlockAt;
    }
  }));
}

function withMarkdownPreview(run) {
  return withHtmlFrame(async ({ select, tab, scroller, paint, callbacks }) => {
    dom.editorPane = { style: {} };
    const pane = Object.assign(dom.previewPane, {
      scrollHeight: 2000, clientHeight: 100, getBoundingClientRect: () => ({ top: 0 }),
    });
    const scroll = () => pane.scroll({ currentTarget: pane });
    const md = { ...tab, path: "test.md" };
    const result = { html: "<p>a</p>", outline: [] };
    core.invoke = async cmd => cmd === "render_markdown" ? result : { html: "<html></html>" };
    const render = async (changes = {}) => {
      select({ ...md, ...changes });
      await Promise.resolve();
    };
    const preview = dom.preview;
    Object.defineProperty(preview, "innerHTML", {
      set(html) {
        this.firstChild = html ? { html } : null;
        this.onWrite?.();
      },
      get() { return this.firstChild?.html ?? ""; },
    });
    await render();
    paint();
    expect(preview.innerHTML).toBe("<p>a</p>");
    await run({ render, result, preview, md, pane, scroll, scroller, paint, callbacks });
  });
}

for (const kind of ["KaTeX", "Mermaid"]) {
  test(`#125 ${kind} shares pending enhancement and retries failed assets in place`, () =>
    withMarkdownPreview(async ({ render, result, preview }) => {
      const math = kind === "KaTeX";
      const node = {
        textContent: math ? "x" : "pie",
        classList: { contains: () => false },
        replaceChildren(child) { this.textContent = child.textContent; },
      };
      let scans = 0;
      preview.querySelectorAll = selector => {
        if (!selector.startsWith(math ? ".md-math" : ".md-mermaid")) return [];
        scans++;
        return [node];
      };
      const scripts = [];
      document.head = { appendChild(asset) {
        asset.remove = () => {};
        if (asset.src) scripts.push(asset);
        else asset.onload();
      } };
      dom.statusMessage = document.createElement();
      globalThis.window = {
        katex: { render(source, el) { el.innerHTML = source; } },
        mermaid: { initialize() {}, async render(id, source) { return { svg: `<svg>${source}</svg>` }; } },
      };
      const settle = () => new Promise(resolve => setImmediate(resolve));
      try {
        if (math) {
          result.html = "<div>old math</div>";
          await render();
          result.html = "<p>new preview</p>";
          const query = preview.querySelectorAll;
          preview.querySelectorAll = () => [];
          await render();
          scripts.shift().onerror();
          await settle();
          expect(dom.statusMessage.classList.error).not.toBe(true);
          preview.querySelectorAll = query;
          scans = 0;
        }
        result.html = `<div>${kind}</div>`;
        await render();
        const first = preview.firstChild;
        await render();
        expect(scans).toBe(1);
        expect(scripts).toHaveLength(1);
        scripts[0].onerror();
        await settle();
        await render();
        expect(scripts).toHaveLength(2);
        await render();
        expect(scans).toBe(2);
        scripts[1].onload();
        await settle();
        expect(node.innerHTML).toBe(math ? "x" : "<svg>pie</svg>");
        await render();
        expect(scans).toBe(2);
        expect(preview.firstChild).toBe(first);
      } finally {
        clearTimeout(state.statusClearTimer);
        delete globalThis.window;
      }
    }));
}

for (const change of ["mode", "theme", "replacement"]) {
  test(`#125 pending enhancements survive only their mounted DOM: ${change}`, () =>
    withMarkdownPreview(async ({ render, result, preview }) => {
      const { setViewMode } = await import("../frontend/modules/modals.js");
      const { applyTheme } = await import("../frontend/modules/themes.js");
      document.documentElement = { dataset: {}, style: { removeProperty() {} } };
      const assets = [];
      document.head = { appendChild(asset) { assets.push(asset); } };
      const math = { textContent: "x", classList: { contains: () => false } };
      const diagram = { textContent: "pie", replaceChildren(child) { this.error = child.textContent; } };
      const old = Promise.withResolvers();
      let calls = 0;
      globalThis.window = {
        katex: { render(source, el) { el.innerHTML = source; } },
        mermaid: { initialize() {}, render() {
          calls++;
          if (change === "replacement" && calls === 1) return old.promise;
          return { svg: "<svg>pie</svg>" };
        } },
      };
      preview.querySelectorAll = selector => {
        if (selector.startsWith(".md-math") && change !== "replacement") return [math];
        if (selector === ".md-mermaid" && change !== "theme") return [diagram];
        return [];
      };
      const settle = () => new Promise(resolve => setImmediate(resolve));
      try {
        result.html = "<div>pending</div>";
        const mounting = render();
        await Promise.resolve();
        const first = preview.firstChild;
        expect(first.html).toBe(result.html);
        expect(math.innerHTML).toBeUndefined();
        expect(diagram.innerHTML).toBeUndefined();
        if (change === "mode") setViewMode("preview");
        if (change === "theme") applyTheme(state.theme === "dark" ? "light" : "dark");
        for (const asset of assets) asset.onload();
        await mounting;
        await settle();
        if (change === "replacement") {
          expect(calls).toBe(1);
          result.html = "<div>new</div>";
          await render();
          await settle();
          old.reject(new Error("obsolete diagram"));
          await settle();
          expect(diagram.error).toBeUndefined();
          expect(diagram.innerHTML).toBe("<svg>pie</svg>");
          await render();
          await settle();
          expect(calls).toBe(2);
        } else {
          expect(preview.firstChild).toBe(first);
          expect(math.innerHTML).toBe("x");
          if (change === "mode") expect(diagram.innerHTML).toBe("<svg>pie</svg>");
        }
      } finally {
        delete globalThis.window;
      }
    }));
}

test("#125 a late Mermaid write starts its own layout after the mount has settled", () =>
  withMarkdownPreview(async ({ render, result, preview, pane, scroller, scroll, paint }) => {
    const pending = Promise.withResolvers();
    const diagram = {
      textContent: "pie",
      set innerHTML(svg) {
        this.svg = svg;
        pane.scrollHeight = 600;
        pane.scrollTop = 500;
        pane.scrollHeight = 2000;
      },
    };
    document.head = { appendChild(asset) { asset.onload(); } };
    globalThis.window = { mermaid: { initialize() {}, render: () => pending.promise } };
    try {
      preview.querySelectorAll = selector => selector === ".md-mermaid" ? [diagram] : [];
      result.html = "<div>pie</div>";
      scroller.scrollTop = 400;
      await render();
      paint();
      paint();
      paint();
      expect(pane.scrollTop).toBe(800);
      pending.resolve({ svg: "<svg>pie</svg>" });
      await new Promise(resolve => setImmediate(resolve));
      expect(diagram.svg).toBe("<svg>pie</svg>");
      scroll();
      paint();
      expect(scroller.scrollTop).toBe(400);
    } finally {
      delete globalThis.window;
    }
  }));

test("#125 trailing blank lines retain enhanced DOM but refresh the outline", () =>
  withMarkdownPreview(async ({ render, result, preview, md }) => {
    const node = preview.firstChild;
    node.html = "<svg></svg>";
    state.outlineHeadings = [{ line: 1 }];
    await render({ content: md.content + "\n\n\n" });
    expect(state.outlineHeadings).toEqual([]);
    expect(preview.firstChild).toBe(node);
    result.html = "<p>changed</p>";
    await render();
    expect(preview.innerHTML).toBe(result.html);
  }));

test("#125 a late image still follows the editor after Markdown DOM reuse", () =>
  withMarkdownPreview(async ({ render, preview, result, pane, scroller, paint }) => {
    const image = new EventTarget();
    preview.querySelectorAll = selector => selector === "img" ? [image] : [];
    result.html = '<img src="slow.png">';
    scroller.scrollTop = 400;
    await render();
    await render();
    paint();
    expect(pane.scrollTop).toBe(800);
    pane.scrollHeight = 2500;
    image.dispatchEvent(new Event("load"));
    expect(pane.scrollTop).toBe(1000);
  }));

for (const change of ["tab", "clear", "HTML", "theme", "custom theme", "mode", "empty DOM"]) {
  test(`#125 identical Markdown remounts after ${change}`, () =>
    withMarkdownPreview(async ({ render, preview }) => {
      const node = preview.firstChild;
      if (change === "clear") await render({ path: "test.txt" });
      if (change === "HTML") await render({ path: "test.html" });
      if (change === "empty DOM") preview.innerHTML = "";
      if (change === "theme" || change === "custom theme") {
        document.documentElement = { dataset: {}, style: { removeProperty() {}, setProperty() {} } };
        const { applyTheme, applyLeafmarkTheme } = await import("../frontend/modules/themes.js");
        if (change === "theme") applyTheme(state.theme === "dark" ? "light" : "dark");
        else applyLeafmarkTheme({ isDark: state.theme === "dark", ui: {}, syntax: {} });
      }
      if (change === "mode") {
        const { setViewMode } = await import("../frontend/modules/modals.js");
        setViewMode("edit");
        setViewMode("split");
      }
      await render(change === "tab" ? { id: 2 } : {});
      expect(preview.firstChild).not.toBe(node);
      expect(preview.innerHTML).toBe("<p>a</p>");
    }));
}

function clampAndRegrow({ pane, scroll, paint }) {
  pane.scrollHeight = 600;
  pane.scrollTop = 500;
  pane.scrollHeight = 2000;
  scroll();
  paint();
}

for (const timing of ["after DOM reuse", "during IPC"]) {
  test(`#125 R5 editor retains control ${timing}`, () =>
    withMarkdownPreview(async fixture => {
      const { preview, render, pane, scroller, paint } = fixture;
      const node = preview.firstChild;
      scroller.scrollTop = 400;
      pane.scrollTop = 800;
      const pending = render();
      if (timing === "after DOM reuse") {
        await pending;
        for (let i = 0; i < 5; i++) paint();
      }
      expect(preview.firstChild).toBe(node);
      clampAndRegrow(fixture);
      await pending;
      expect(scroller.scrollTop).toBe(400);
    }));
}

test("#125 R5 A → B → A reset scroll before IPC preserves restored A", () =>
  withMarkdownPreview(async ({ render, scroller, pane, scroll, paint }) => {
    scroller.scrollTop = 300;
    await render({ id: 2 });
    paint();
    pane.wheel(new Event("wheel"));
    pane.scrollTop = 500;
    const pending = render();
    expect(pane.scrollTop).toBe(0);
    expect(scroller.scrollTop).toBe(300);
    scroll();
    paint();
    await pending;
    expect(scroller.scrollTop).toBe(300);
  }));

for (const html of ["", "<p>replacement</p>"]) {
  test(`#125 R5 ${html ? "remount" : "clear"} invalidates reverse RAF queued during the same request`, () =>
    withMarkdownPreview(async ({ render, result, scroller, pane, scroll, paint }) => {
      scroller.scrollTop = 400;
      result.html = html;
      const pending = render();
      pane.wheel(new Event("wheel"));
      pane.scrollTop = 500;
      scroll();
      await pending;
      pane.scrollTop = 0;
      paint();
      expect(scroller.scrollTop).toBe(400);
      if (html) {
        pane.scrollTop = 600;
        scroll();
        paint();
        expect(scroller.scrollTop).toBe(300);
      }
    }));
}

function pressPreviewScrollbar(pane, type = "pointerdown") {
  pane.clientWidth = 300;
  pane[type]({ type, clientX: pane.clientWidth });
}

test("#125 R6 delayed A restore scroll cannot interrupt a preview drag during IPC", () =>
  withMarkdownPreview(async ({ render, result, preview, scroller, pane, scroll, paint }) => {
    scroller.scrollTop = 400;
    await render({ id: 2 });
    paint();
    expect(scroller.scrollTop).toBe(0);
    result.html = "<p>restored A</p>";
    const pending = render();
    expect(scroller.scrollTop).toBe(400);
    pressPreviewScrollbar(pane);
    pane.scrollTop = 500;
    scroller.dispatchEvent(new Event("scroll"));
    await pending;
    paint();
    expect(preview.innerHTML).toBe(result.html);
    expect(pane.scrollTop).toBe(500);
    pane.scrollTop = 600;
    scroll();
    paint();
    expect(scroller.scrollTop).toBe(300);
    document.dispatchEvent(new Event("pointerup"));
  }));

for (const end of ["pointerup", "mouseup", "pointercancel"]) {
  test(`#125 R6 stationary ${end} leaves layout clamps under editor control`, () =>
    withMarkdownPreview(fixture => {
      const { pane, scroller } = fixture;
      scroller.scrollTop = 400;
      pane.scrollTop = 800;
      if (end !== "mouseup") pressPreviewScrollbar(pane);
      if (end !== "pointercancel") pressPreviewScrollbar(pane, "mousedown");
      document.dispatchEvent(new Event(end));
      clampAndRegrow(fixture);
      expect(scroller.scrollTop).toBe(400);
    }));

  test(`#125 R7 delayed forward scroll during a stationary press preserves editor control after ${end}`, () =>
    withMarkdownPreview(fixture => {
      const { pane, scroller, scroll, paint } = fixture;
      scroller.scrollTop = 400;
      scroller.dispatchEvent(new Event("scroll"));
      paint();
      expect(pane.scrollTop).toBe(800);
      pressPreviewScrollbar(pane);
      pressPreviewScrollbar(pane, "mousedown");
      scroll();
      document.dispatchEvent(new Event(end));
      clampAndRegrow(fixture);
      expect(scroller.scrollTop).toBe(400);
    }));

  test(`#125 R8 delayed scroll at the preview bottom cannot move the editor before ${end}`, () =>
    withMarkdownPreview(({ pane, scroller, scroll, paint }) => {
      pane.scrollHeight = 160;
      scroller.scrollTop = 400;
      scroller.dispatchEvent(new Event("scroll"));
      paint();
      expect(pane.scrollTop).toBe(60);
      pressPreviewScrollbar(pane);
      pressPreviewScrollbar(pane, "mousedown");
      scroll();
      paint();
      expect(scroller.scrollTop).toBe(400);
      document.dispatchEvent(new Event(end));
      paint();
      expect(scroller.scrollTop).toBe(400);
    }));
}

test("#125 R7 a -0.8px drag keeps preview control when scroll arrives after pointerup", () =>
  withMarkdownPreview(({ pane, scroller, scroll, paint }) => {
    scroller.scrollTop = 400;
    pane.scrollTop = 1900;
    pressPreviewScrollbar(pane);
    pane.scrollTop -= 0.8;
    document.dispatchEvent(new Event("pointerup"));
    scroll();
    paint();
    expect(scroller.scrollTop).toBe(900);
  }));

for (const reset of ["tab switch", "explicit reset"]) {
  test(`#125 R6 ${reset} cancels the old drag before a late pointerup`, () =>
    withMarkdownPreview(async ({ render, pane, scroller, paint, scroll }) => {
      pane.wheel(new Event("wheel"));
      pressPreviewScrollbar(pane);
      if (reset === "tab switch") await render({ id: 2 });
      else editor.resetPreviewScroll();
      document.dispatchEvent(new Event("pointerup"));
      pane.scrollTop = 500;
      scroll();
      paint();
      expect(scroller.scrollTop).toBe(0);
    }));
}

for (const returned of [false, true]) {
  test(`#125 R6 scroll after pointerup syncs a drag ${returned ? "back to its start" : "to a new top"}`, () =>
    withMarkdownPreview(({ pane, scroller, scroll, paint }) => {
      scroller.scrollTop = 400;
      pane.scrollTop = 800;
      pressPreviewScrollbar(pane);
      pane.scrollTop = 600;
      if (returned) {
        scroll();
        paint();
        expect(scroller.scrollTop).toBe(300);
        pane.scrollTop = 800;
      }
      document.dispatchEvent(new Event("pointerup"));
      scroll();
      paint();
      expect(scroller.scrollTop).toBe(returned ? 400 : 300);
    }));
}

for (const [down, timing] of [["pointerdown", "before request"], ["mousedown", "during IPC"]]) {
  test(`#125 R5 scrollbar drag started ${timing} survives remount`, () =>
    withMarkdownPreview(async ({ render, result, preview, scroller, pane, scroll, paint }) => {
      scroller.scrollTop = 400;
      pane.clientWidth = 300;
      result.html = "<p>new layout</p>";
      const pending = timing === "during IPC" ? render() : null;
      pane[down]({ type: down, clientX: 300 });
      pane.scrollTop = 500;
      await (pending ?? render());
      expect(preview.innerHTML).toBe(result.html);
      paint();
      expect(pane.scrollTop).toBe(500);
      pane.scrollTop = 600;
      scroll();
      paint();
      expect(scroller.scrollTop).toBe(300);
      document.dispatchEvent(new Event(down === "mousedown" ? "mouseup" : "pointerup"));
      scroller.scrollTop = 400;
      scroller.dispatchEvent(new Event("scroll"));
      paint();
      expect(pane.scrollTop).toBe(800);
      clampAndRegrow({ pane, scroll, paint });
      expect(scroller.scrollTop).toBe(400);
    }));
}

for (const input of ["ctrlKey", "metaKey", "touchstart"]) {
  test(`#125 R5 ${input} does not release editor control`, () =>
    withMarkdownPreview(fixture => {
      const { pane, scroller } = fixture;
      scroller.scrollTop = 400;
      pane.scrollTop = 800;
      if (input === "touchstart") pane.touchstart?.(new Event("touchstart"));
      else pane.wheel({ type: "wheel", [input]: true });
      clampAndRegrow(fixture);
      expect(scroller.scrollTop).toBe(400);
    }));
}

test("#125 R5 touchmove transfers control to the preview", () =>
  withMarkdownPreview(({ pane, scroller, scroll, paint }) => {
    scroller.scrollTop = 400;
    pane.touchmove?.(new Event("touchmove"));
    pane.scrollTop = 500;
    scroll();
    paint();
    expect(scroller.scrollTop).toBe(250);
  }));

for (const timing of ["during write", "queued event", "late layout"]) {
  test(`#125 clamp ${timing} never drives the editor, manual scroll still does`, () =>
    withMarkdownPreview(async ({ render, result, preview, pane, scroll, scroller, paint }) => {
      scroller.scrollTop = 400;
      pane.scrollTop = 800;
      result.html = "<p>shorter</p>";
      const clamp = () => {
        pane.scrollHeight = 600;
        pane.scrollTop = 500;
      };
      preview.onWrite = () => {
        if (timing !== "late layout") clamp();
        if (timing === "during write") scroll();
      };
      await render();
      if (timing === "late layout") clamp();
      if (timing !== "during write") scroll();
      paint();
      expect(scroller.scrollTop).toBe(400);
      // A false user-scroll mark would prevent the render's forward sync.
      expect(pane.scrollTop).toBe(240);
      pane.wheel(new Event("wheel"));
      pane.scrollTop = 120;
      scroll();
      paint();
      expect(scroller.scrollTop).toBe(200);
    }));
}

for (const timing of ["regrown", "regrown during write", "after paint", "twice", "across renders"]) {
  test(`#125 bottom clamp ${timing} does not pull the editor up`, () =>
    withMarkdownPreview(async ({ render, result, preview, pane, scroll, scroller, paint }) => {
      // At the new bottom reverse sync would also yield 900, masking a bad event.
      const regrown = timing.startsWith("regrown");
      const initial = regrown ? 900 : 400;
      pane.scrollTop = initial === 900 ? 1900 : 800;
      scroller.scrollTop = initial;
      const clamp = top => {
        pane.scrollHeight = top + pane.clientHeight;
        pane.scrollTop = top;
      };
      result.html = "<p>replacement</p>";
      if (regrown) preview.onWrite = () => {
        clamp(500);
        if (timing === "regrown during write") pane.scrollHeight = 2000;
      };
      await render();
      if (timing === "after paint") paint();
      if (regrown) pane.scrollHeight = 2000;
      else clamp(500);
      if (timing === "twice") {
        scroll();
        clamp(300);
      }
      if (timing === "across renders") {
        result.html = "<p>another replacement</p>";
        await render();
      }
      scroll();
      paint();
      expect(scroller.scrollTop).toBe(initial);
      if (regrown) expect(pane.scrollTop).toBe(1900);
    }));
}

for (const timing of ["after write", "after first paint", "second clamp", "after correction", "across redraws"]) {
  test(`#125 asynchronous clamp regrows before scroll: ${timing}`, () =>
    withMarkdownPreview(async ({ render, result, pane, scroll, scroller, paint }) => {
      scroller.scrollTop = 400;
      pane.scrollTop = 800;
      result.html = "<p>replacement</p>";
      await render();
      if (timing === "after first paint") paint();
      pane.scrollHeight = 600;
      pane.scrollTop = 500;
      if (timing === "second clamp" || timing === "after correction") {
        if (timing === "after correction") pane.scrollHeight = 2000;
        scroll();
        if (timing === "after correction") {
          paint();
          expect(pane.scrollTop).toBe(800);
        }
        pane.scrollHeight = 400;
        pane.scrollTop = 300;
      }
      pane.scrollHeight = 2000;
      if (timing === "across redraws") {
        result.html = "<p>next</p>";
        await render();
      }
      scroll();
      paint();
      expect(scroller.scrollTop).toBe(400);
    }));
}

for (const [start, frames] of [[0, 1], [800, 5]]) {
  test(`#125 clamp and rebound from ${start} after ${frames} paints without resize notification`, () =>
    withMarkdownPreview(async ({ render, result, pane, scroll, scroller, paint }) => {
      scroller.scrollTop = 400;
      pane.scrollTop = start;
      result.html = "<p>replacement</p>";
      await render();
      for (let i = 0; i < frames; i++) paint();
      expect(pane.scrollTop).toBe(800);
      pane.scrollHeight = 600;
      pane.scrollTop = 500;
      pane.scrollHeight = 2000;
      scroll();
      paint();
      expect(scroller.scrollTop).toBe(400);
      pane.scrollTop = 700;
      scroll();
      paint();
      expect(scroller.scrollTop).toBe(400);
      pane.wheel(new Event("wheel"));
      pane.scrollHeight = 2500;
      pane.scrollTop = 500;
      scroll();
      paint();
      expect(scroller.scrollTop).toBe(200);
    }));
}

for (const input of ["Shift", "Escape", "a", "pointerdown", "mousedown"]) {
  test(`#125 ${input} in preview content does not release a layout clamp`, () =>
    withMarkdownPreview(({ pane, scroll, scroller, paint }) => {
      scroller.scrollTop = 400;
      pane.scrollTop = 800;
      pane.clientWidth = 300;
      pane.getBoundingClientRect = () => ({ left: 400, top: 0 });
      if (input.endsWith("down")) pane[input]({ type: input, clientX: 699 });
      else pane.keydown({ type: "keydown", key: input });
      pane.scrollHeight = 600;
      pane.scrollTop = 500;
      pane.scrollHeight = 2000;
      scroll();
      paint();
      expect(scroller.scrollTop).toBe(400);
    }));
}

for (const input of ["ArrowUp", "ArrowDown", "PageUp", "PageDown", "Home", "End", " ", "Space", "pointerdown", "mousedown"]) {
  test(`#125 ${JSON.stringify(input)} releases preview control even before a delayed scroll`, () =>
    withMarkdownPreview(({ pane, scroll, scroller, paint }) => {
      scroller.scrollTop = 400;
      pane.clientWidth = 300;
      pane.getBoundingClientRect = () => ({ left: 400, top: 0 });
      if (input.endsWith("down")) pane[input]({ type: input, clientX: 700 });
      else pane.keydown({ type: "keydown", key: input });
      paint();
      pane.scrollTop = 500;
      scroll();
      paint();
      expect(scroller.scrollTop).toBe(250);
    }));
}

for (const [html, zoom] of [[false], [true], [false, "ctrlKey"], [false, "metaKey"]]) {
  test(`#125 ${html ? "iframe" : "Markdown"} keeps a queued write across drift before a no-op${zoom ? ` and ${zoom} zoom` : ""}`, () =>
    (html ? withHtmlFrame : withMarkdownPreview)(({ frame, win, preview, pane, scroll, scroller, paint }) => {
      const root = html ? frame.contentDocument : preview;
      if (html) {
        root.documentElement.dataset.renderSeq = String(state.renderSeq);
        paint();
      } else {
        // Release mount protection before the write so only the queued marker can protect it.
        pane.wheel(new Event("wheel"));
        paint();
      }
      const bottom = pane.scrollHeight - pane.clientHeight;
      root.querySelector = () => ({ getBoundingClientRect: () => ({ top: bottom - pane.scrollTop }) });
      const jump = () => editor.syncPreviewToEditor({ heading: { outline_id: "lm-h-1" }, editorTop: 400 });
      jump();
      expect(pane.scrollTop).toBe(bottom);
      pane.scrollTop -= 0.8;
      jump();
      expect(pane.scrollTop).toBeCloseTo(bottom - 0.8);
      if (zoom) pane.wheel({ type: "wheel", [zoom]: true });
      if (html) win.dispatchEvent(new Event("scroll"));
      else scroll();
      paint();
      expect(scroller.scrollTop).toBe(400);
    }));
}

test("#125 consumed clamp cannot shadow a coalesced return to the same top", () =>
  withMarkdownPreview(async ({ render, result, pane, scroll, scroller, paint }) => {
    scroller.scrollTop = 400;
    pane.scrollTop = 800;
    result.html = "<p>replacement</p>";
    await render();
    paint();
    pane.scrollHeight = 600;
    pane.scrollTop = 500;
    scroll();
    pane.scrollHeight = 2000;
    for (let i = 0; i < 5; i++) paint();
    expect(scroller.scrollTop).toBe(400);
    pane.scrollTop = 800;
    pane.scrollHeight = 600;
    pane.scrollTop = 500;
    pane.scrollHeight = 2000;
    scroll();
    paint();
    expect(scroller.scrollTop).toBe(400);
    pane.wheel(new Event("wheel"));
    pane.scrollTop = 800;
    pane.scrollTop = 500;
    scroll();
    paint();
    expect(scroller.scrollTop).toBe(250);
  }));

test("#125 repeated setup leaves only one active listener per event on both nodes", () =>
  withMarkdownPreview(({ pane, scroller }) => {
    const active = new Map();
    for (const node of [pane, scroller]) {
      const add = node.addEventListener.bind(node);
      node.addEventListener = (type, fn, options) => {
        const key = `${node === pane ? "preview" : "editor"}:${type}`;
        active.set(key, (active.get(key) ?? 0) + 1);
        options?.signal?.addEventListener("abort", () => active.set(key, active.get(key) - 1));
        add(type, fn, options);
      };
    }
    editor.setupScrollSync();
    editor.setupScrollSync();
    expect(active.get("editor:scroll")).toBe(1);
    expect(active.get("preview:scroll")).toBe(1);
    for (const count of active.values()) expect(count).toBe(1);
  }));

function gestureEvent(type) {
  return Object.assign(new Event(type), type === "keydown" ? { key: "PageDown" } : {});
}

for (const gesture of [null, "wheel", "pointerdown", "mousedown", "touchstart", "touchmove", "keydown"]) {
  test(`#125 Markdown -0.8px after ${gesture ?? "pure no-op"}`, () =>
    withMarkdownPreview(({ preview, pane, scroll, scroller, paint }) => {
      preview.querySelector = () => ({ getBoundingClientRect: () => ({ top: 1900 - pane.scrollTop }) });
      const jump = () => editor.syncPreviewToEditor({ heading: { outline_id: "lm-h-1" }, editorTop: 400 });
      if (gesture) jump();
      else {
        pane.wheel(new Event("wheel"));
        paint();
        pane.scrollTop = 1900;
      }
      jump();
      expect(pane.scrollTop).toBe(1900);
      if (gesture === "touchstart") pane.touchstart?.(gestureEvent(gesture));
      else if (gesture) pane[gesture](gestureEvent(gesture));
      pane.scrollTop -= 0.8;
      scroll();
      paint();
      expect(scroller.scrollTop).toBe(gesture === "touchstart" ? 400 : 900);
    }));
  if (!gesture) continue;
  test(`#125 HTML -0.8px after queued write, no-op and ${gesture}`, () =>
    withHtmlFrame(({ frame, pane, win, scroller, paint }) => {
      const root = frame.contentDocument;
      root.documentElement.dataset.renderSeq = String(state.renderSeq);
      paint();
      root.querySelector = () => ({ getBoundingClientRect: () => ({ top: 1700 - pane.scrollTop }) });
      const jump = () => editor.syncPreviewToEditor({ heading: { outline_id: "lm-h-1" }, editorTop: 400 });
      jump();
      jump();
      expect(pane.scrollTop).toBe(1700);
      win.dispatchEvent(gestureEvent(gesture));
      pane.scrollTop -= 0.8;
      win.dispatchEvent(new Event("scroll"));
      paint();
      expect(scroller.scrollTop).toBe(gesture === "touchstart" ? 400 : 900);
    }));
}

test("#125 HTML outline clamped without movement leaves a -0.8px gesture intact", () =>
  withHtmlFrame(({ frame, pane, win, scroller, paint }) => {
    const root = frame.contentDocument;
    root.documentElement.dataset.renderSeq = String(state.renderSeq);
    paint();
    let top = 1700;
    Object.defineProperty(pane, "scrollTop", {
      get: () => top,
      set: value => { top = Math.min(1700, value); },
    });
    root.querySelector = () => ({ getBoundingClientRect: () => ({ top: 1750 - top }) });
    editor.syncPreviewToEditor({ heading: { outline_id: "lm-h-1" }, editorTop: 400 });
    expect(pane.scrollTop).toBe(1700);
    pane.scrollTop -= 0.8;
    win.dispatchEvent(new Event("scroll"));
    paint();
    expect(scroller.scrollTop).toBe(900);
    // A clamped repeat must not erase an earlier write's still queued event.
    pane.scrollTop = 1000;
    win.dispatchEvent(new Event("scroll"));
    paint();
    const jump = () => editor.syncPreviewToEditor({
      heading: { outline_id: "lm-h-1" }, editorTop: 400,
    });
    jump();
    jump();
    win.dispatchEvent(new Event("scroll"));
    paint();
    expect(scroller.scrollTop).toBe(400);
    pane.scrollTop -= 0.8;
    win.dispatchEvent(new Event("scroll"));
    paint();
    expect(scroller.scrollTop).toBe(900);
  }));

test("#125 manual scroll to bottom and back up wins during redraw", () =>
  withMarkdownPreview(async ({ render, result, pane, scroll, scroller, paint }) => {
    pane.scrollTop = 800;
    scroller.scrollTop = 400;
    for (const [top, expected] of [[1900, 900], [500, 250]]) {
      result.html = `<p>${top}</p>`;
      await render();
      pane.wheel(new Event("wheel"));
      pane.scrollTop = top;
      scroll();
      paint();
      expect(scroller.scrollTop).toBe(expected);
    }
  }));

test("#125 one RAF coalesces both directions and applies the latest scroll", () =>
  withMarkdownPreview(({ pane, scroll, scroller, callbacks, paint }) => {
    scroller.scrollTop = 300;
    scroller.dispatchEvent(new Event("scroll"));
    pane.wheel(new Event("wheel"));
    pane.scrollTop = 200;
    scroll();
    pane.scrollTop = 400;
    scroll();
    const scheduled = callbacks.size;
    paint();
    expect(scheduled).toBe(1);
    expect(scroller.scrollTop).toBe(200);
    expect(pane.scrollTop).toBe(400);
  }));

test("#125 a manual scroll before paint overrides the pending redraw", () =>
  withMarkdownPreview(async ({ render, result, pane, scroll, scroller, paint }) => {
    pane.scrollTop = 800;
    scroller.scrollTop = 400;
    result.html = "<p>new</p>";
    await render();
    pane.pointerdown(new Event("pointerdown"));
    pane.scrollTop = 200;
    scroll();
    paint();
    expect(scroller.scrollTop).toBe(100);
  }));

for (const [delta, expected] of [[0.8, 420], [-0.6, 420], [1, 400.5], [100, 450]]) {
  test(`#125 synced preview scroll with ${delta}px drift`, () =>
    withMarkdownPreview(({ pane, scroll, scroller, paint }) => {
      pane.wheel(new Event("wheel"));
      paint();
      scroller.scrollTop = 400;
      editor.syncPreviewToEditor();
      expect(pane.scrollTop).toBe(800);
      scroller.scrollTop = 420;
      pane.scrollTop += delta;
      scroll();
      paint();
      expect(scroller.scrollTop).toBeCloseTo(expected);
    }));
}

test("HTML load restores lines, interpolates in both directions and ignores stale documents", () =>
  withHtmlFrame(async ({ frame, pane, win, image, scroller, paint, select, tab, resize }) => {
      expect(frame.srcdoc).toContain("safe");
      expect(frame.classList.hidden).toBe(false);
      expect(dom.preview.innerHTML).toBe("");
      scroller.scrollTop = 50;
      const load = frame.onload;
      const dataset = frame.contentDocument.documentElement.dataset;
      dataset.renderSeq = String(state.renderSeq - 1);
      load();
      paint();
      expect(pane.scrollTop).toBe(0);
      dataset.renderSeq = String(state.renderSeq);
      load();
      paint();
      expect(pane.scrollTop).toBe(300);
      resize(40);
      image.dispatchEvent(new Event("load"));
      expect(pane.scrollTop).toBe(320);
      resize(0);
      scroller.scrollTop = 200;
      scroller.dispatchEvent(new Event("scroll"));
      paint();
      expect(pane.scrollTop).toBe(800);
      pane.scrollTop = 700;
      win.dispatchEvent(new Event("scroll"));
      paint();
      expect(scroller.scrollTop).toBe(150);
      select(tab);
      await Promise.resolve();
      dataset.renderSeq = String(state.renderSeq);
      pane.scrollTop = 0;
      frame.onload();
      paint();
      expect(pane.scrollTop).toBe(700);
      scroller.scrollTop = 100;
      scroller.dispatchEvent(new Event("scroll"));
      paint();
      expect(pane.scrollTop).toBe(600);
      select({ id: 2, path: "a.txt", content: "text" });
      expect(frame.srcdoc).toBe("");
      expect(frame.classList.hidden).toBe(true);
      pane.scrollTop = 123;
      load();
      paint();
      expect(pane.scrollTop).toBe(123);
  }));

test("#116 late image follows the editor after a preserved HTML redraw", () =>
  withHtmlFrame(async ({ frame, pane, win, image, scroller, paint, select, tab, resize }) => {
    const { dataset } = frame.contentDocument.documentElement;
    dataset.renderSeq = String(state.renderSeq);
    paint();
    pane.scrollTop = 700;
    win.dispatchEvent(new Event("scroll"));
    paint();
    select(tab);
    await Promise.resolve();
    dataset.renderSeq = String(state.renderSeq);
    pane.scrollTop = 0;
    paint();
    expect(pane.scrollTop).toBe(700);
    scroller.scrollTop = 50;
    scroller.dispatchEvent(new Event("scroll"));
    paint();
    expect(pane.scrollTop).toBe(300);
    win.dispatchEvent(new Event("scroll"));
    resize(40);
    image.dispatchEvent(new Event("load"));
    expect(pane.scrollTop).toBe(320);
  }));

for (const [mode, sync] of [["split", false], ["preview", true]]) {
  test(`#116 delayed HTML document preserves early manual scroll in ${mode}`, () =>
    withHtmlFrame(({ frame, pane, win, image, paint }) => {
      state.viewMode = mode;
      state.displayPrefs.scrollSync = sync;
      pane.scrollTop = 120;
      editor.loadHtmlPreview("<html></html>", ++state.renderSeq, () => {});
      paint();
      frame.contentDocument.documentElement.dataset.renderSeq = String(state.renderSeq);
      pane.scrollTop = 700;
      win.dispatchEvent(new Event("scroll"));
      paint();
      expect(pane.scrollTop).toBe(700);
      image.dispatchEvent(new Event("load"));
      frame.onload();
      expect(pane.scrollTop).toBe(700);
    }));
}

test("#116 retries until the HTML document is ready before load", () =>
  withHtmlFrame(({ frame, pane, win, paint }) => {
    state.displayPrefs.scrollSync = false;
    pane.scrollTop = 120;
    editor.loadHtmlPreview("<html></html>", ++state.renderSeq, () => {});
    paint();
    paint();
    frame.contentDocument.documentElement.dataset.renderSeq = String(state.renderSeq);
    pane.scrollTop = 0;
    paint();
    expect(pane.scrollTop).toBe(120);
    pane.scrollTop = 700;
    win.dispatchEvent(new Event("scroll"));
    frame.onload();
    expect(pane.scrollTop).toBe(700);
  }));

for (const [mode, sync] of [["split", false], ["preview", true], ["split", true]]) {
  test(`#116 late image respects manual HTML scroll in ${mode}, sync=${sync}`, () =>
    withHtmlFrame(({ frame, pane, win, image, paint }) => {
      state.viewMode = mode;
      state.displayPrefs.scrollSync = sync;
      frame.contentDocument.documentElement.dataset.renderSeq = String(state.renderSeq);
      paint();
      pane.scrollTop = 700;
      win.dispatchEvent(new Event("scroll"));
      image.dispatchEvent(new Event("load"));
      paint();
      expect(pane.scrollTop).toBe(700);
    }));
}

for (const [id, line] of [["", 11], ["duplicate", 11], ["", 1]]) {
  test(`#116 second HTML outline click uses its DOM node (id=${id}, line=${line})`, () =>
    withHtmlFrame(async ({ frame, pane, paint }) => {
      const outline = await import("../frontend/modules/outline.js?html-click");
      const source = `<h1 id="${id}">A</h1><h2 id="${id}">B</h2>`;
      editor.switchEditorTab(1, "\n".repeat(line - 1) + source, { resetState: true, path: "test.html" });
      const root = frame.contentDocument;
      root.documentElement.dataset.renderSeq = String(state.renderSeq);
      paint();
      const nodes = [300, 900].map((top, i) => ({
        dataset: { sourceLine: String(line), outlineId: `lm-h-${i}` },
        getAttribute: () => String(line),
        getBoundingClientRect: () => ({ top: top - pane.scrollTop }),
      }));
      root.querySelectorAll = () => nodes;
      root.querySelector = selector => nodes.find(n => selector === `[data-outline-id="${n.dataset.outlineId}"]`);
      root.getElementById = () => nodes[0];
      document.createDocumentFragment = document.createElement;
      const create = document.createElement;
      document.createElement = () => ({ ...create(), style: { setProperty() {} } });
      const { requestMeasure } = view;
      view.documentPadding = { top: 0 };
      view.requestMeasure = measure => measure.write(measure.read(view));
      try {
        outline.initOutline({ getEditorView: () => view, syncPreviewToEditor: editor.syncPreviewToEditor });
        outline.renderOutline(["A", "B"].map((text, i) => ({
          line, level: i + 1, text, id, outline_id: `lm-h-${i}`,
        })));
        dom.outlineList.children.at(-1).children[1].click();
        expect(view.state.selection.main.head).toBe(line - 1);
        expect(pane.scrollTop).toBe(900);
      } finally {
        view.requestMeasure = requestMeasure;
        delete view.documentPadding;
      }
    }));
}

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
