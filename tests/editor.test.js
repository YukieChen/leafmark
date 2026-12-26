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
