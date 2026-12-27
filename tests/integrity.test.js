import { expect, test } from "bun:test";
import { DICTS, setLanguage, t } from "../frontend/i18n.js";
import "../frontend/vendor/codemirror-bundle.js";

globalThis.window = { __TAURI__: { core: { async invoke(cmd) { throw new Error(cmd); } } } };
globalThis.document = { getElementById: () => null, querySelectorAll: () => [] };
const { dom, state, tauriApi } = await import("../frontend/modules/state.js");
const { initExport, handleExportTabToHtml, handleExportTabToDocx, handleExportTabToPdf,
  handlePrintDocument, openExportModal, applyLockedExportFormat } = await import("../frontend/modules/export.js");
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
    attrs: {},
    setAttribute(name, val) { this.attrs[name] = String(val); },
    getAttribute(name) { return this.attrs[name]; },
    focus() {},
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
    initSearch({ flushPendingEdit: async () => true, applyWorkspace: () => {},
      scheduleRecoverySnapshot: () => {} });
    initExport({ flushPendingEdit: async () => true });
    tauriApi.core.invoke = originalInvoke;
    Object.assign(state, previous);
    Object.assign(dom, previousDom);
    delete globalThis.document;
  }
}

test("#101: superseded replacement still schedules recovery", async () => {
  const delays = [];
  await withDocument(async () => true, async () => ({
    workspace: state.workspace, totalReplacements: 1, affectedTabs: 1,
  }), async () => {
    initSearch({ applyWorkspace: () => false, scheduleRecoverySnapshot: ms => delays.push(ms) });
    await handleReplaceAll();
    expect(delays).toEqual([300]);
  });
});

for (const [lang, dict] of Object.entries(DICTS)) {
  test(`#101: ${lang} reports skipped tabs even when none were replaced`, async () => {
    let total = 7;
    await withDocument(async () => true, async cmd => {
      if (cmd === "search_documents") return { matches: [] };
      if (cmd !== "replace_all_documents") throw new Error(cmd);
      return { workspace: state.workspace, totalReplacements: total,
        affectedTabs: total ? 1 : 0, skippedTabs: [2, 3] };
    }, async () => {
      dom.statusMessage = element();
      initSearch({ applyWorkspace: () => true, scheduleRecoverySnapshot: () => {} });
      setLanguage(lang);
      try {
        for (total of [7, 0]) {
          await handleReplaceAll();
          const message = dom.statusMessage.textContent;
          expect(message).toBe(t("search.replaceAllSkipped", { total, skipped: 2 }));
          expect(dict["search.replaceAllSkipped"]).toBeDefined();
          expect(message).toContain(String(total));
          expect(message).toContain("2");
          expect(message).not.toContain("{");
        }
      } finally {
        clearTimeout(state.statusClearTimer);
        setLanguage("en");
      }
    });
  });
}

test("failed_flush_aborts_all_document_actions", async () => {
  const calls = [];
  let flushes = 0;
  await withDocument(async () => { flushes++; return false; }, async cmd => {
    calls.push(cmd);
    return null;
  }, async () => {
    state.mermaidExportMode = "rendered";
    for (const action of [handleExportTabToHtml, handleExportTabToDocx, handleExportTabToPdf,
      handleReplaceAll, handleReplaceOne, handlePrintDocument, openExportModal, runSearch]) {
      const before = flushes;
      await action();
      expect(flushes).toBe(before + 1);
      expect(calls).toEqual([]);
    }
  });
});

for (const mode of ["source", "rendered"]) {
  test(`${mode} exports and print request Rust blocks only in rendered mode`, async () => {
    const calls = [];
    await withDocument(async () => { calls.push("flush"); return true; }, async (cmd, args) => {
      calls.push([cmd, args.tabId, args.expectedRevision]);
      if (cmd.startsWith("pick_export_")) return "output";
      if (cmd === "extract_tab_mermaid_blocks") return { revision: 9, blocks: [] };
      return cmd === "build_print_document" ? { css: "", html: "" } : "output";
    }, async () => {
      state.mermaidExportMode = mode;
      dom.exportStatus = element();
      dom.statusMessage = element();
      dom.printSheet = element();
      document.head = element();
      globalThis.window = { print() {} };
      try {
        for (const [action, format, command] of [
          [handleExportTabToHtml, "html", "export_markdown_html"],
          [handleExportTabToDocx, "docx", "export_tab_to_docx"],
          [handleExportTabToPdf, "pdf", "export_tab_to_pdf"],
          [handlePrintDocument, null, "build_print_document"],
        ]) {
          calls.length = 0;
          await action();
          const expected = ["flush"];
          if (format) expected.push([`pick_export_${format}_path`, undefined, undefined]);
          if (mode === "rendered") expected.push(["extract_tab_mermaid_blocks", 1, undefined]);
          expected.push([command, 1, mode === "rendered" ? 9 : undefined]);
          expect(calls).toEqual(expected);
        }
      } finally {
        clearTimeout(state.statusClearTimer);
        delete globalThis.window;
      }
    });
  });
}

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

test("replace_one_rejects_stale_search_generation", async () => {
  const started = Promise.withResolvers();
  const delayed = Promise.withResolvers();
  const replacements = [];
  let first = true;
  const hit = byteStart => ({ matches: [{ tabId: 1, tabTitle: "a.md", tabRevision: 1,
    byteStart, byteEnd: byteStart + 1, line: 1, column: byteStart + 1, lineText: "ax" }] });
  await withDocument(async () => true, async (cmd, args) => {
    if (cmd === "replace_single") {
      replacements.push([args.options.query, args.byteStart]);
      return { workspace: state.workspace };
    }
    if (cmd !== "search_documents") throw new Error(cmd);
    if (args.options.query === "a") return hit(0);
    if (first) {
      first = false;
      started.resolve();
      return delayed.promise;
    }
    return hit(1);
  }, async () => {
    await runSearch();
    dom.searchInput.value = "x";
    const pending = runSearch();
    await started.promise;
    await handleReplaceOne();
    delayed.resolve(hit(1));
    await pending;
    expect(replacements).toEqual([["x", 1]]);
  });
});

test("replace_one_rejects_changed_active_tab", async () => {
  const replaced = [];
  await withDocument(async () => true, async (cmd, args) => {
    if (cmd === "replace_single") {
      replaced.push(args.tabId);
      return { workspace: state.workspace };
    }
    if (cmd !== "search_documents") throw new Error(cmd);
    return { matches: [{ tabId: state.workspace.activeTabId, tabRevision: 1,
      byteStart: 0, byteEnd: 1, line: 1, lineText: "a" }] };
  }, async () => {
    state.searchOptions.scope = "currentTab";
    const other = { id: 2, revision: 1, title: "b.md" };
    state.workspace.tabs.push(other);
    await runSearch();
    expect(state.searchMatches[0].tabId).toBe(1);
    Object.assign(state.workspace, { activeTab: other, activeTabId: 2 });
    await handleReplaceOne();
    expect(replaced).toEqual([2]);
  });
});

test("current tab search discards a reply received after switching tabs", async () => {
  const started = Promise.withResolvers();
  const reply = Promise.withResolvers();
  await withDocument(async () => true, async cmd => {
    if (cmd !== "search_documents") throw new Error(cmd);
    started.resolve();
    return reply.promise;
  }, async () => {
    state.searchOptions.scope = "currentTab";
    state.searchMatches = [];
    const pending = runSearch();
    await started.promise;
    const other = { id: 2, revision: 1 };
    state.workspace.tabs.push(other);
    Object.assign(state.workspace, { activeTab: other, activeTabId: other.id });
    reply.resolve({ matches: [{ tabId: 1, tabRevision: 1 }] });
    await pending;
    expect(state.searchMatches).toEqual([]);
  });
});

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

test("export_modal_locks_single_format", async () => {
  await withDocument(async () => true, async () => null, async () => {
    dom.exportModalTitle = element();
    dom.btnExportRunHtml = element();
    dom.btnExportRunDocx = element();
    dom.btnExportRunPdf = element();
    for (const [format, activeKey, expectedTitle] of [
      ["pdf", "btnExportRunPdf", "Export PDF"],
      ["docx", "btnExportRunDocx", "Export DOCX"],
      ["html", "btnExportRunHtml", "Export HTML"],
    ]) {
      const btn = applyLockedExportFormat(format);
      expect(state.exportFormat).toBe(format);
      expect(btn).toBe(dom[activeKey]);
      expect(dom.exportModalTitle.textContent).toBe(expectedTitle);
      for (const key of ["btnExportRunHtml", "btnExportRunDocx", "btnExportRunPdf"]) {
        const isActive = key === activeKey;
        expect(dom[key].classList.contains("primary")).toBe(isActive);
        expect(dom[key].classList.contains("hidden")).toBe(!isActive);
        expect(dom[key].getAttribute("aria-hidden")).toBe(String(!isActive));
      }
    }
  });
});
