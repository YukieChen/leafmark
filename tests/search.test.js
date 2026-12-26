import { expect, test } from "bun:test";
import { EditorState } from "../frontend/vendor/codemirror-bundle.js";

globalThis.window = { __TAURI__: { core: { async invoke(cmd) { throw new Error(cmd); } } } };
globalThis.document = { getElementById: () => null, querySelectorAll: () => [] };
const { dom, state, tauriApi } = await import("../frontend/modules/state.js");
const { closeSearchPanel, initSearch, jumpToMatch, runSearch, stepSearchMatch } =
  await import("../frontend/modules/search.js");
delete globalThis.document;
delete globalThis.window;

function element() {
  return {
    classList: { add() {}, remove() {}, toggle() {} }, dataset: {}, style: {},
    appendChild() {}, addEventListener() {}, querySelector: () => null,
  };
}

async function withSearch({ secondTab = 0, pathB = "B.md", replaceUntitled = false, fresh = false }, navigate) {
  const before = { ...state };
  const previousDom = { ...dom };
  const { core } = tauriApi;
  const { invoke } = core;
  const started = Promise.withResolvers();
  const release = Promise.withResolvers();
  const tabB = { id: secondTab, path: pathB };
  let tabs = secondTab === 0 ? [tabB] : [{ id: 0 }, tabB];
  const applied = [];
  const navigation = [];
  let backendActive = 0;
  const snapshot = () => ({ activeTabId: backendActive, tabs: tabs.map(tab => ({ ...tab })) });
  let delayedIndex = null;
  let searches = 0;
  let cancellations = 0;
  let dispatches = 0;
  let seq = 0;
  let appliedSeq = 0;
  function applyWorkspace(ws, { seq }) {
    if (seq < appliedSeq) return false;
    appliedSeq = seq;
    applied.push(ws.activeTabId);
    state.workspace = ws;
    return true;
  }
  const view = {
    state: EditorState.create({ doc: "abc" }),
    dispatch(spec) { dispatches++; this.state = this.state.update(spec).state; },
    focus() {},
  };
  try {
    globalThis.document = { createElement: element, createDocumentFragment: element };
    for (const key of ["searchDialog", "btnSearch", "searchResults", "searchTruncated",
      "searchSummary", "searchInput", "searchError"]) dom[key] = element();
    dom.searchInput.value = "b";
    state.searchOpen = true;
    state.searchOptions = { scope: "folder" };
    state.workspace = snapshot();
    core.invoke = async (cmd, args) => {
      if (cmd === "search_in_folder") {
        searches++;
        return { matches: [
          { filePath: "A.md", tabId: null, utf16Start: 0, utf16End: 1,
            docUtf16Len: 3, docHash: 0x1a47e90b },
          { filePath: pathB, tabId: secondTab, utf16Start: 1, utf16End: 2,
            docUtf16Len: 3, docHash: 0x1a47e90b },
          { filePath: pathB, tabId: secondTab, utf16Start: 2, utf16End: 3,
            docUtf16Len: 3, docHash: 0x1a47e90b },
        ] };
      }
      if (cmd === "cancel_folder_search") {
        cancellations++;
        return;
      }
      if (cmd === "open_folder_file") {
        navigation.push([cmd, args.targetPath]);
        if (delayedIndex === 0) {
          started.resolve(args.targetPath);
          await release.promise;
        }
        const opened = { id: 1, path: args.targetPath };
        tabs = replaceUntitled ? [opened] : [...tabs, opened];
        backendActive = 1;
      } else if (cmd === "set_active_tab") {
        navigation.push([cmd, args.tabId]);
        if (delayedIndex === 1 && args.tabId === secondTab) {
          started.resolve(args.tabId);
          await release.promise;
        }
        backendActive = args.tabId;
      } else {
        throw new Error(`Command ${cmd} not found`);
      }
      return snapshot();
    };
    initSearch({
      getEditorView: () => view,
      getEditorText: () => view.state.doc.toString(),
      beginWorkspaceMutation: () => ++seq,
      applyWorkspace,
      async handleSelectTab(tabId) {
        const mutation = ++seq;
        const ws = await core.invoke("set_active_tab", { tabId });
        return applyWorkspace(ws, { seq: mutation });
      },
    });
    if (fresh) {
      state.searchMatches = [];
      state.activeMatchIndex = -1;
    } else {
      await runSearch();
    }
    await navigate(async (interrupt, index = 0) => {
      delayedIndex = index;
      const pending = index === 0 && !fresh ? jumpToMatch(0) : stepSearchMatch(1);
      try {
        expect(await started.promise).toBe(index === 0 ? "A.md" : secondTab);
        await interrupt();
      } finally {
        release.resolve();
        await pending;
      }
      if (index === 0) expect(state.searchMatches[0].tabId).toBe(1);
      expect(dispatches).toBe(state.searchOpen ? 1 : 0);
    }, () => {
      tabs = tabs.filter(tab => tab.id !== secondTab);
      state.workspace = snapshot();
    }, path => {
      tabB.path = path;
      state.workspace = snapshot();
    }, navigation);
    expect(state.workspace).toEqual(snapshot());
    const { anchor, head } = view.state.selection.main;
    return { applied, navigation, workspace: state.workspace, selection: [anchor, head], searches, cancellations };
  } finally {
    core.invoke = invoke;
    Object.assign(state, before);
    Object.assign(dom, previousDom);
    delete globalThis.document;
  }
}

test("late open of A preserves active B and its selected match", async () => {
  const { applied, workspace, selection } = await withSearch({}, delay => delay(() => jumpToMatch(1)));
  expect(workspace).toEqual({ activeTabId: 0, tabs: [{ id: 0, path: "B.md" }, { id: 1, path: "A.md" }] });
  expect(applied).toEqual([1, 0]);
  expect(selection).toEqual([1, 2]);
});

test("closing search during open keeps B active with the registered set_active_tab IPC", async () => {
  const { applied, workspace, selection } = await withSearch({}, delay => delay(closeSearchPanel));
  expect(workspace).toEqual({ activeTabId: 0, tabs: [{ id: 0, path: "B.md" }, { id: 1, path: "A.md" }] });
  expect(applied).toEqual([0]);
  expect(selection).toEqual([0, 0]);
});

test("late open of A restores tab 2 selected after leaving tab 0", async () => {
  const { workspace, applied, selection } =
    await withSearch({ secondTab: 2 }, delay => delay(() => jumpToMatch(1)));
  expect(workspace).toEqual({ activeTabId: 2, tabs: [{ id: 0 }, { id: 2, path: "B.md" }, { id: 1, path: "A.md" }] });
  expect(applied).toEqual([1, 2]);
  expect(selection).toEqual([1, 2]);
});

test("A → B → A during one open skips B and reuses the opened tab", async () => {
  const { workspace, applied, selection } = await withSearch({ secondTab: 2 }, delay =>
    delay(async () => {
      await jumpToMatch(1);
      await jumpToMatch(0);
    }));
  expect(workspace).toEqual({ activeTabId: 1, tabs: [{ id: 0 }, { id: 2, path: "B.md" }, { id: 1, path: "A.md" }] });
  expect(applied).toEqual([1]);
  expect(selection).toEqual([0, 1]);
});

test("closing search syncs A when it replaces the pristine untitled tab", async () => {
  const { workspace, selection } =
    await withSearch({ replaceUntitled: true }, delay => delay(closeSearchPanel));
  expect(workspace).toEqual({ activeTabId: 1, tabs: [{ id: 1, path: "A.md" }] });
  expect(selection).toEqual([0, 0]);
});

for (const [delta, index] of [[1, 1], [-1, 2]]) {
  test(`${delta === 1 ? "F3" : "Shift+F3"} steps from 0 to ${index} after closing completed search`, async () => {
    const result = await withSearch({ secondTab: 2 }, async () => {
      closeSearchPanel();
      expect(state.activeMatchIndex).toBe(0);
      await stepSearchMatch(delta);
      expect(state.activeMatchIndex).toBe(index);
    });
    expect(result.searches).toBe(1);
    expect(result.cancellations).toBe(0);
    expect(result.workspace.activeTabId).toBe(2);
    expect(result.selection).toEqual([index, index + 1]);
  });
}

test("F3 retries match zero after closing during the first search jump", async () => {
  const { selection, searches } = await withSearch({ fresh: true }, async delay => {
    await delay(closeSearchPanel);
    expect(state.activeMatchIndex).toBe(-1);
    await stepSearchMatch(1);
    expect(state.activeMatchIndex).toBe(0);
  });
  expect(searches).toBe(1);
  expect(selection).toEqual([0, 1]);
});

test("F3 reopens a cached folder result closed while search is hidden", async () => {
  const { navigation, selection } = await withSearch({ secondTab: 2 }, async (_, closeTab) => {
    closeSearchPanel();
    closeTab();
    await stepSearchMatch(1);
    expect(state.searchMatches.map(match => match.tabId)).toEqual([null, 1, 1]);
  });
  expect(navigation).toEqual([["open_folder_file", "B.md"]]);
  expect(selection).toEqual([1, 2]);
});

test("F3 reuses B.md until Save As changes the cached tab's path but not its text", async () => {
  const { navigation, selection } = await withSearch({ secondTab: 2 }, async (_, __, saveAs, calls) => {
    closeSearchPanel();
    await stepSearchMatch(1);
    expect(calls).toEqual([["set_active_tab", 2]]);
    saveAs("copy.md");
    await stepSearchMatch(1);
    expect(state.searchMatches.map(match => match.tabId)).toEqual([null, 1, 1]);
  });
  expect(navigation).toEqual([["set_active_tab", 2], ["open_folder_file", "B.md"]]);
  expect(selection).toEqual([2, 3]);
});

test("F3 after Save As treats backslashes as separators only on Windows", async () => {
  for (const [pathB, savedAs, expected] of [
    ["/work/docs/B.md", "/work/docs\\B.md", ["open_folder_file", "/work/docs/B.md"]],
    [String.raw`\\?\C:\Docs\B.md`, "c:/docs/b.md", ["set_active_tab", 2]],
  ]) {
    const { navigation } = await withSearch({ secondTab: 2, pathB }, async (_, __, saveAs) => {
      closeSearchPanel();
      saveAs(savedAs);
      await stepSearchMatch(1);
    });
    expect(navigation).toEqual([expected]);
  }
});

test("closing during a switch restores tab 0 and F3 retries the cancelled match", async () => {
  const { applied, selection } = await withSearch({ secondTab: 2 }, async delay => {
    await delay(closeSearchPanel, 1);
    expect(state.workspace).toEqual({ activeTabId: 0, tabs: [{ id: 0 }, { id: 2, path: "B.md" }] });
    expect(state.activeMatchIndex).toBe(0);
    await stepSearchMatch(1);
    expect(state.activeMatchIndex).toBe(1);
  });
  expect(applied).toEqual([2, 0, 2]);
  expect(selection).toEqual([1, 2]);
});

for (const [delta, index] of [[1, 0], [-1, 1]]) {
  test(`F3 → F3 → ${delta === 1 ? "F3" : "Shift+F3"} accumulates during a delayed switch`, async () => {
    const { applied, selection } = await withSearch({ secondTab: 2 }, async delay => {
      await delay(async () => {
        await stepSearchMatch(1);
        await stepSearchMatch(delta);
      }, 1);
      expect(state.activeMatchIndex).toBe(index);
    });
    expect(applied).toEqual(index === 0 ? [2, 1] : [2]);
    expect(selection).toEqual([index, index + 1]);
  });
}
