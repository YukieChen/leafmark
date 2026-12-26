import { expect, test } from "bun:test";
import "../frontend/vendor/codemirror-bundle.js";

globalThis.window = { __TAURI__: { core: { async invoke(cmd) { throw new Error(cmd); } } } };
globalThis.document = { getElementById: () => null, querySelectorAll: () => [] };
const { dom, state, tauriApi } = await import("../frontend/modules/state.js");
const { initExport, handleExportTabToHtml, handleExportTabToDocx, handleExportTabToPdf,
  handlePrintDocument, openExportModal } = await import("../frontend/modules/export.js");
const { initSearch, runSearch, handleReplaceOne, handleReplaceAll } =
  await import("../frontend/modules/search.js");
delete globalThis.document;
delete globalThis.window;
const { handleEditorInput } = await import("../frontend/app.js");

function element() {
  const classes = new Set(["hidden"]);
  return {
    classList: {
      add: name => classes.add(name),
      remove: name => classes.delete(name),
      toggle: (name, hide) => hide ? classes.add(name) : classes.delete(name),
      contains: name => classes.has(name),
    },
    dataset: {}, appendChild() {}, addEventListener() {}, querySelector: () => null,
  };
}

async function withDocument(flushPendingEdit, invoke, run) {
  const previous = { ...state };
  const previousDom = { ...dom };
  const originalInvoke = tauriApi.core.invoke;
  try {
    globalThis.document = { createElement: element, createDocumentFragment: element };
    for (const key of ["searchInput", "replaceInput", "searchSummary", "searchTruncated",
      "searchResults", "searchError", "btnExportRunPdf"]) dom[key] = element();
    const tab = { id: 1, title: "a.md", revision: 1 };
    state.workspace = { tabs: [tab], activeTab: tab, activeTabId: tab.id };
    state.searchOptions = { scope: "allOpenTabs", query: "a" };
    state.searchMatches = [{ tabId: 1, tabRevision: 1 }];
    state.activeMatchIndex = 0;
    dom.searchInput.value = "a";
    dom.replaceInput.value = "b";
    tauriApi.core.invoke = invoke;
    initSearch({ flushPendingEdit, beginWorkspaceMutation: () => 1 });
    initExport({ flushPendingEdit });
    await run();
  } finally {
    initSearch({ flushPendingEdit: async () => true });
    tauriApi.core.invoke = originalInvoke;
    Object.assign(state, previous);
    Object.assign(dom, previousDom);
    delete globalThis.document;
  }
}

test("failed_flush_aborts_all_document_actions", async () => {
  const calls = [];
  let flushes = 0;
  await withDocument(async () => { flushes++; return false; }, async cmd => {
    calls.push(cmd);
    return null;
  }, async () => {
    for (const action of [handleExportTabToHtml, handleExportTabToDocx, handleExportTabToPdf,
      handleReplaceAll, handleReplaceOne, handlePrintDocument, openExportModal, runSearch]) {
      const before = flushes;
      await action();
      expect(flushes).toBe(before + 1);
      expect(calls).toEqual([]);
    }
  });
});

async function checkContinuousRecovery(editInterval) {
  const timers = new Map();
  const originals = { setTimeout, clearTimeout, setInterval, clearInterval };
  let now = 0;
  function schedule(fn, delay, repeat = false) {
    const timer = { fn, due: now + delay, repeat, delay };
    timers.set(timer, timer);
    return timer;
  }
  const snapshots = [];
  let revision = 1;
  let lastEdit = null;
  let syncedEdit = null;
  await withDocument(null, async cmd => {
    if (cmd === "update_tab_content") {
      const sentEdit = lastEdit;
      await new Promise(resolve => schedule(resolve, 100));
      syncedEdit = sentEdit;
      return { tabId: 1, dirty: true, revision: ++revision };
    }
    if (cmd !== "save_recovery_snapshot") throw new Error(cmd);
    snapshots.push({ now, revision, syncedEdit, lastEdit });
  }, async () => {
    Object.assign(state.workspace.activeTab, { dirty: true, path: "notes.txt" });
    dom.statusCursor = element();
    dom.statusCounts = element();
    try {
      globalThis.setTimeout = schedule;
      globalThis.setInterval = (fn, delay) => schedule(fn, delay, true);
      globalThis.clearInterval = globalThis.clearTimeout = timer => timers.delete(timer);
      for (now = 0; now <= 30500; now += 20) {
        for (const timer of timers.keys()) {
          if (timer.due !== now) continue;
          if (timer.repeat) timer.due += timer.delay;
          else timers.delete(timer);
          timer.fn();
          await new Promise(setImmediate);
        }
        if (now <= 30240 && now % editInterval === 0) {
          lastEdit = now;
          handleEditorInput();
        }
      }
      expect(snapshots).toHaveLength(1);
      expect(snapshots[0].now).toBeGreaterThanOrEqual(30000);
      expect(snapshots[0].now).toBeLessThanOrEqual(30200);
      expect(snapshots[0].revision).toBeGreaterThan(1);
      // The deadline timer fires before the input at 30s. Its flush must cover
      // the preceding edit, without waiting for every subsequent keystroke.
      expect(snapshots[0].syncedEdit).toBeGreaterThanOrEqual(30000 - editInterval);
      expect(snapshots[0].lastEdit).toBeGreaterThan(snapshots[0].syncedEdit);
    } finally {
      Object.assign(globalThis, originals);
    }
  });
}

test("recovery checkpoints continuous 80ms edits despite 100ms IPC", () =>
  checkContinuousRecovery(80));

test("recovery flushes by the deadline even when 60ms edits prevent debounce", () =>
  checkContinuousRecovery(60));

test("workspace_search_reports_truncation", async () => {
  const matches = [{ tabId: 1, tabTitle: "a.md", line: 1, column: 1, lineText: "a" }];
  await withDocument(async () => true, async cmd => {
    if (cmd !== "search_documents") throw new Error(cmd);
    return { matches, totalMatches: 6000, truncated: true };
  }, async () => {
    await runSearch();
    expect(state.searchTruncated).toBe(true);
    expect(dom.searchTruncated.classList.contains("hidden")).toBe(false);
    expect(dom.searchSummary.textContent).toContain("6000");
  });
});
