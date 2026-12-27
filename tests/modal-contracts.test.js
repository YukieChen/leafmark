import { afterEach, beforeEach, expect, test } from "bun:test";
import "../frontend/vendor/codemirror-bundle.js";

function element() {
  const classes = new Set();
  const listeners = new Map();
  const attributes = new Map();
  return {
    value: "", disabled: false, dataset: {}, style: { setProperty() {}, removeProperty() {} },
    classList: {
      add: name => classes.add(name),
      remove: name => classes.delete(name),
      contains: name => classes.has(name),
      toggle: (name, on) => on ? classes.add(name) : classes.delete(name),
    },
    setAttribute: (key, value) => attributes.set(key, value),
    getAttribute: key => attributes.get(key),
    addEventListener: (type, fn) => listeners.set(type, fn),
    removeEventListener: type => listeners.delete(type),
    // Deliberately dispatch even to disabled buttons, and await the real listener.
    emit: (type, event) => listeners.get(type)?.(event),
    isConnected: true,
    focus() { document.activeElement = this; },
    children: [],
    appendChild(child) { this.children.push(child); },
    select() {}, querySelector: () => null, querySelectorAll: () => [],
  };
}

const events = new Map();
globalThis.window = { __TAURI__: {
  core: { async invoke() {} },
  event: { listen: (name, handler) => events.set(name, handler) },
} };
globalThis.document = { getElementById: element, querySelectorAll: () => [] };
const { dom, state, tauriApi, DEFAULT_DISPLAY_PREFS } = await import("../frontend/modules/state.js");
const ex = await import("../frontend/modules/export.js");
const modal = await import("../frontend/modules/modals.js");
const themes = await import("../frontend/modules/themes.js");
delete globalThis.document;
delete globalThis.window;
const app = await import("../frontend/app.js");
await app.setupTauriEvents();
const { initFolder } = await import("../frontend/modules/folder.js");
const html = await Bun.file(new URL("../frontend/index.html", import.meta.url)).text();
const initial = { ...state };
const snapshot = id => ({ activeStyleId: id, styles: [{ id, name: id, lineHeight: 1.5 }] });
let calls;

beforeEach(() => {
  const tab = { id: 42, title: "draft.md" };
  Object.assign(state, initial, {
    workspace: { activeTab: tab, activeTabId: tab.id, tabs: [tab] },
    displayPrefs: { ...DEFAULT_DISPLAY_PREFS }, mermaidExportMode: "source",
  });
  for (const key of Object.keys(dom)) if (!Array.isArray(dom[key])) dom[key] = element();
  globalThis.document = {
    ...element(), body: element(), documentElement: element(),
    createElement: element, querySelectorAll: () => [],
  };
  calls = [];
  tauriApi.core.invoke = async (cmd, args) => {
    calls.push([cmd, args]);
    if (cmd === "list_export_styles") return snapshot("paper");
    if (cmd === "get_app_version") return " 1.2.3 ";
    return "output";
  };
  ex.initExport({ flushPendingEdit: async () => true, closeAboutModal: modal.closeAboutModal });
  modal.initModals({
    focusEditor: () => {},
    closeExportModal: ex.closeExportModal, applyLockedExportFormat: ex.applyLockedExportFormat,
    populateExportStyleSelect: ex.populateExportStyleSelect, getEditorView: () => null,
  });
  ex.bindExportEvents();
  modal.bindDisplayAndGotoEvents();
});

afterEach(() => {
  modal.flushDisplayPrefsSave();
  clearTimeout(state.statusClearTimer);
  clearTimeout(state.recoveryDebounceTimer);
  clearInterval(state.recoveryMaxTimer);
  delete globalThis.window;
  delete globalThis.document;
  delete globalThis.localStorage;
});

function key(key, options = {}) {
  let prevented = false;
  document.emit("keydown", { key, ...options, preventDefault() { prevented = true; } });
  expect(prevented).toBe(true);
}

function deferCommand(command) {
  const started = Promise.withResolvers();
  const response = Promise.withResolvers();
  const invoke = tauriApi.core.invoke;
  tauriApi.core.invoke = (cmd, args) => {
    if (cmd !== command) return invoke(cmd, args);
    tauriApi.core.invoke = invoke;
    started.resolve();
    return response.promise;
  };
  return { started: started.promise, ...response };
}

const v2 = { tabId: 42, path: "draft.txt", status: "modified",
  fingerprint: { modifiedMs: 2, len: 10 } };
const v3 = { ...v2, fingerprint: { modifiedMs: 3, len: 10 } };
const checkWorkspace = () => events.get("leafmark://workspace-updated")({ payload: state.workspace });
const ignoreChange = () => dom.externalChangeActions.children.at(-1).emit("click");

async function showExternalChange(change = v2, ...additional) {
  // Each scenario reopens the same tab IDs in a fresh workspace.
  const workspace = state.workspace;
  app.applyWorkspace({ tabs: [], activeTab: null, activeTabId: null });
  const tab = workspace.activeTab;
  Object.assign(tab, { path: change.path, content: "", revision: 1 });
  const initialCheck = deferCommand("check_external_changes");
  await events.get("leafmark://workspace-updated")({ payload: workspace });
  initialCheck.resolve(structuredClone([change, ...additional]));
  await new Promise(setImmediate);
  expect(dom.externalChangeBanner.classList.contains("hidden")).toBe(false);
}

for (const timing of ["before", "during"]) {
  test(`#93: late V2 check started ${timing} dismiss cannot revive V2`, async () => {
    await showExternalChange();
    const late = deferCommand("check_external_changes");
    if (timing === "before") await checkWorkspace();
    const dismiss = deferCommand("dismiss_external_change");
    const pending = ignoreChange();
    await dismiss.started;
    if (timing === "during") await checkWorkspace();
    tauriApi.core.invoke = async cmd => cmd === "check_external_changes" ? [] : undefined;
    dismiss.resolve();
    await pending;
    late.resolve([structuredClone(v2)]);
    await new Promise(setImmediate);
    expect(state.externalChanges.has(v2.tabId)).toBe(false);
    expect(dom.externalChangeBanner.classList.contains("hidden")).toBe(true);
  });
}

const deleted = { ...v2, status: "deleted", fingerprint: null };
for (const [name, original, result, expected] of [
  ["same V2", v2, v2, undefined],
  ["same deletion", deleted, deleted, undefined],
  ["new V3", v2, v3, v3],
]) {
  test(`#93: dismiss compares ${name} received before completion by value`, async () => {
    await showExternalChange(original);
    const dismiss = deferCommand("dismiss_external_change");
    const pending = ignoreChange();
    await dismiss.started;
    const early = deferCommand("check_external_changes");
    await checkWorkspace();
    early.resolve([structuredClone(result)]);
    await new Promise(setImmediate);
    expect(state.externalChanges.get(original.tabId)).toEqual(result);
    const refresh = deferCommand("check_external_changes");
    dismiss.resolve();
    await pending;
    // Check the local decision before a fresh snapshot can mask it.
    expect(state.externalChanges.get(original.tabId)).toEqual(expected);
    refresh.resolve(expected ? [structuredClone(expected)] : []);
    await new Promise(setImmediate);
    expect(state.externalChanges.get(original.tabId)).toEqual(expected);
  });
}

const other = { ...v2, tabId: 43, path: "other.txt" };

async function startDelayedDismiss(change) {
  const tabB = { id: other.tabId, title: other.path, path: other.path, content: "", revision: 1 };
  state.workspace.tabs.push(tabB);
  await showExternalChange(change, other);
  const dismiss = deferCommand("dismiss_external_change");
  const pending = ignoreChange();
  await dismiss.started;
  return async () => {
    const refresh = deferCommand("check_external_changes");
    dismiss.resolve();
    await pending;
    await refresh.started;
    refresh.reject(new Error("refresh failed"));
    await new Promise(setImmediate);
    expect(state.externalChanges.get(other.tabId)).toEqual(other);
  };
}

async function expectVisibleWithTabB(change) {
  const check = deferCommand("check_external_changes");
  await checkWorkspace();
  check.resolve(structuredClone([change, other]));
  await new Promise(setImmediate);
  expect(state.externalChanges.get(other.tabId)).toEqual(other);
  expect(state.externalChanges.get(change.tabId)).toEqual(change);
  expect(dom.externalChangeBanner.classList.contains("hidden")).toBe(false);
}

test("#93: delayed dismiss after resave cannot hide a second deletion", async () => {
  const finish = await startDelayedDismiss(deleted);
  const save = deferCommand("save_tab");
  const saving = dom.externalChangeActions.children.at(-2).emit("click");
  await save.started;
  save.resolve({ workspace: state.workspace, path: deleted.path });
  expect(await saving).toBe(true);
  expect(state.externalChanges.has(deleted.tabId)).toBe(false);
  await finish();
  await expectVisibleWithTabB(deleted);
});

test("#93: delayed dismiss after reloading V3 cannot hide a second deletion", async () => {
  const finish = await startDelayedDismiss(deleted);
  await expectVisibleWithTabB(v3);
  const reload = deferCommand("reload_tab_from_disk");
  const loading = app.handleReloadTabFromDisk(v3.tabId);
  await reload.started;
  reload.resolve(state.workspace);
  await loading;
  expect(state.externalChanges.has(v3.tabId)).toBe(false);
  await finish();
  await expectVisibleWithTabB(deleted);
});

test("#93: delayed dismiss cannot hide V2 when a newer workspace supersedes the reload snapshot", async () => {
  const finish = await startDelayedDismiss(v2);
  const reload = deferCommand("reload_tab_from_disk");
  const loading = app.handleReloadTabFromDisk(v2.tabId);
  await reload.started;
  const snapshot = state.workspace;
  // Advance the workspace sequence without changing the editor input.
  expect(app.applyWorkspace(structuredClone(snapshot))).toBe(true);
  reload.resolve(snapshot);
  await loading;
  expect(state.externalChanges.get(v2.tabId)).toEqual(v2);
  await finish();
  await expectVisibleWithTabB(v2);
});

test("#93: delayed dismiss after close leaves no ignored version for the tab ID", async () => {
  const finish = await startDelayedDismiss(deleted);
  const workspace = state.workspace;
  const tabB = workspace.tabs.find(tab => tab.id === other.tabId);
  const close = deferCommand("close_tab");
  dom.tabList.children.at(-2).emit("auxclick", { button: 1, preventDefault() {} });
  await close.started;
  close.resolve({ closed: true, workspace: { tabs: [tabB], activeTab: tabB, activeTabId: tabB.id } });
  await new Promise(setImmediate);
  expect(state.workspace.tabs).toEqual([tabB]);
  await finish();
  expect(state.externalChanges.has(deleted.tabId)).toBe(false);
  // Reuse the ID without an empty workspace reset, which would clear stale dismissals.
  app.applyWorkspace(workspace);
  await expectVisibleWithTabB(deleted);
});

test("#93: delayed dismiss of V2 after V3 and failed refresh leaves V3 and B intact", async () => {
  const finish = await startDelayedDismiss(v2);
  await expectVisibleWithTabB(v3);
  await finish();
  expect(state.externalChanges.get(v3.tabId)).toEqual(v3);
  expect(dom.externalChangeBanner.classList.contains("hidden")).toBe(false);
  // A later return to V2 must not be filtered by the obsolete dismissal.
  await expectVisibleWithTabB(v2);
});

for (const [name, lateChanges, fresh] of [
  ["V3", [v3], v3],
  ["tab B", [v2, other], other],
]) {
  test(`#93: dismiss V2 recovers ${name} when the background reply arrives late`, async () => {
    const tabB = { id: other.tabId, title: other.path, path: other.path, content: "", revision: 1 };
    state.workspace.tabs.push(tabB);
    await showExternalChange();
    const dismiss = deferCommand("dismiss_external_change");
    const pending = ignoreChange();
    await dismiss.started;
    const late = deferCommand("check_external_changes");
    await checkWorkspace();
    const refresh = deferCommand("check_external_changes");
    dismiss.resolve();
    await pending;
    expect(state.externalChanges.has(v2.tabId)).toBe(false);
    late.resolve(structuredClone(lateChanges));
    await new Promise(setImmediate);
    expect([...state.externalChanges.values()]).toEqual([fresh]);
    refresh.resolve([structuredClone(fresh)]);
    await new Promise(setImmediate);
    expect([...state.externalChanges.values()]).toEqual([fresh]);
    if (fresh === other) {
      app.applyWorkspace({ ...state.workspace, activeTab: tabB, activeTabId: tabB.id });
    }
    expect(dom.externalChangeBanner.classList.contains("hidden")).toBe(false);
  });
}

for (const [failure, incoming, expected] of [
  ["dismiss", v3, v3],
  ["refresh", v3, v3],
  ["refresh", v2, undefined],
]) {
  test(`#93: failed ${failure} keeps tab B and handles late V${incoming.fingerprint.modifiedMs}`, async () => {
    const tabB = { id: other.tabId, title: other.path, path: other.path, content: "", revision: 1 };
    state.workspace.tabs.push(tabB);
    await showExternalChange();
    const late = deferCommand("check_external_changes");
    await checkWorkspace();
    await late.started;
    const dismiss = deferCommand("dismiss_external_change");
    const pending = ignoreChange();
    await dismiss.started;
    if (failure === "dismiss") {
      dismiss.reject(new Error("dismiss failed"));
    } else {
      const refresh = deferCommand("check_external_changes");
      dismiss.resolve();
      await refresh.started;
      refresh.reject(new Error("refresh failed"));
    }
    await pending;
    await new Promise(setImmediate);
    expect(state.externalChanges.get(v2.tabId)).toEqual(failure === "dismiss" ? v2 : undefined);

    late.resolve(structuredClone([incoming, other]));
    await new Promise(setImmediate);
    expect(state.externalChanges.get(v2.tabId)).toEqual(expected);
    expect(dom.externalChangeBanner.classList.contains("hidden")).toBe(expected === undefined);
    expect(state.externalChanges.get(other.tabId)).toEqual(other);
    app.applyWorkspace({ ...state.workspace, activeTab: tabB, activeTabId: tabB.id });
    expect(dom.externalChangeBanner.classList.contains("hidden")).toBe(false);
  });
}

test("#93: consecutive dismissals accept only the latest refresh and stop checking", async () => {
  await showExternalChange();
  const checks = [];
  tauriApi.core.invoke = cmd => {
    if (cmd !== "check_external_changes") return;
    const reply = Promise.withResolvers();
    checks.push(reply);
    return reply.promise;
  };
  await ignoreChange();
  await checkWorkspace();
  checks.at(-1).resolve([v3]);
  await new Promise(setImmediate);
  expect(state.externalChanges.get(v3.tabId)).toEqual(v3);
  await ignoreChange();
  expect(checks).toHaveLength(3);
  const v4 = { ...v3, fingerprint: { modifiedMs: 4, len: 10 } };
  checks[2].resolve([v4]);
  await new Promise(setImmediate);
  checks[0].resolve([structuredClone(v3)]);
  await new Promise(setImmediate);
  expect(state.externalChanges.get(v4.tabId)).toEqual(v4);
  expect(checks).toHaveLength(3);
});

test("recovery failures back off, stop, and reset after edits and success", async () => {
  const tab = state.workspace.activeTab;
  Object.assign(tab, { id: 104, path: "draft.txt", dirty: true, content: "", revision: 1 });
  state.workspace.activeTabId = tab.id;
  const timers = { setTimeout, clearTimeout };
  let attempts = 0;
  tauriApi.core.invoke = async cmd => {
    if (cmd === "update_tab_content") return { tabId: tab.id, dirty: true, revision: ++tab.revision };
    if (cmd === "save_recovery_snapshot" && ++attempts !== 6) throw new Error("disk full");
  };
  try {
    globalThis.setTimeout = (fn, delay) => Object.assign(() => fn(), { delay });
    globalThis.clearTimeout = () => {};
    app.handleEditorInput();
    for (const delay of [5000, 15000, 30000]) {
      await state.recoveryDebounceTimer();
      expect(state.recoveryDebounceTimer?.delay).toBe(delay);
    }
    await state.recoveryDebounceTimer();
    expect(state.recoveryDebounceTimer).toBeNull();
    expect(state.recoveryMaxTimer).toBeNull();
    app.handleEditorInput();
    await state.recoveryDebounceTimer();
    expect(state.recoveryDebounceTimer.delay).toBe(5000);
    await state.recoveryDebounceTimer();
    expect(attempts).toBe(6);
    expect(state.recoveryDebounceTimer).toBeNull();
    expect(state.recoveryMaxTimer).toBeNull();
  } finally {
    Object.assign(globalThis, timers);
  }
});

test("failed_close_retries_paused_checkpoint_without_new_input", async () => {
  const tab = state.workspace.activeTab;
  Object.assign(tab, { id: 95, path: "draft.txt", dirty: true, content: "", revision: 1 });
  state.workspace.activeTabId = tab.id;
  const timers = { setTimeout, clearTimeout };
  const attempts = [];
  let paused = true;
  tauriApi.core.invoke = async cmd => {
    if (cmd === "get_workspace") return state.workspace;
    if (cmd === "update_tab_content") return { tabId: tab.id, dirty: true, revision: 2 };
    if (cmd === "save_recovery_snapshot") {
      attempts.push(paused);
      return { paused };
    }
  };
  dom.modalActions.appendChild = button => {
    if (button.className.includes("danger")) queueMicrotask(() => button.emit("click"));
  };
  const confirm = deferCommand("confirm_close_window");
  try {
    globalThis.setTimeout = fn => () => fn();
    globalThis.clearTimeout = () => {};
    app.handleEditorInput();
    const closing = events.get("leafmark://close-requested")();
    await confirm.started;
    await state.recoveryDebounceTimer();
    const retry = state.recoveryDebounceTimer;
    paused = false;
    confirm.reject(new Error("close failed"));
    await closing;
    expect(typeof retry).toBe("function");
    expect(state.recoveryDebounceTimer).not.toBe(retry);
    await state.recoveryDebounceTimer();
    expect(attempts).toEqual([true, false]);
  } finally {
    Object.assign(globalThis, timers);
  }
});

function newDraft() {
  dom.btnExportNewStyle.emit("click");
  dom.esName.value = "  New draft  ";
  dom.esLineHeight.value = "2.10";
  dom.esLineHeight.emit("input");
  dom.esLineHeight.focus();
}

function expectDocxDraft() {
  expect(state.exportModalOpen).toBe(true);
  expect(dom.exportModalBackdrop.classList.contains("hidden")).toBe(false);
  expect(state.exportFormat).toBe("docx");
  expect(state.editingExportStyleId).toBe("");
  expect(dom.exportEditorPanel.classList.contains("hidden")).toBe(false);
  expect(dom.esName.value).toBe("  New draft  ");
  expect(dom.esLineHeight.value).toBe("2.10");
  expect(dom.exportPreviewBox.style.lineHeight).toBe("2.1");
  expect(document.activeElement).toBe(dom.esLineHeight);
}

async function pendingQuitSave() {
  const tab = state.workspace.activeTab;
  Object.assign(tab, { dirty: true, content: "", revision: 1 });
  await ex.openExportModal("docx");
  newDraft();
  const invoke = tauriApi.core.invoke;
  tauriApi.core.invoke = async (cmd, args) =>
    cmd === "get_workspace" ? state.workspace : invoke(cmd, args);
  const save = deferCommand("save_all_tabs");
  dom.modalActions.appendChild = button => {
    if (button.className.includes("primary")) queueMicrotask(() => button.emit("click"));
  };
  const closing = events.get("leafmark://close-requested")();
  await save.started;
  expect(state.exportModalOpen).toBe(false);
  expect(state.editingExportStyleId).toBe("");
  return { save, closing, report: { workspace: state.workspace, saved: [], failed: [], needsSaveAs: [] } };
}

test("R4-M-01: IPC failure restores the draft after About opens and closes during quit save", async () => {
  const { save, closing } = await pendingQuitSave();
  await modal.openAboutModal();
  expect(state.aboutModalOpen).toBe(true);
  modal.closeAboutModal();
  save.reject(new Error("IPC unavailable"));
  await closing;
  expectDocxDraft();
  expect(dom.btnExportRunPdf.disabled).toBe(true);
  expect(dom.btnExportRunDocx.disabled).toBe(false);
});

test("R4-M-01: a failed tab closes About and restores the draft during quit save", async () => {
  const { save, closing, report } = await pendingQuitSave();
  await modal.openAboutModal();
  expect(state.aboutModalOpen).toBe(true);
  save.resolve({ ...report, failed: [{ tabId: 42, title: "draft.md", error: "disk full" }] });
  await closing;
  expectDocxDraft();
  expect(state.aboutModalOpen).toBe(false);
  expect(dom.aboutModalBackdrop.classList.contains("hidden")).toBe(true);
  expect(calls.some(([cmd]) => cmd === "confirm_close_window")).toBe(false);
});

test("R4-M-01: dirty tabs after quit save dismiss Display, Theme or Go To Line before restoring the draft", async () => {
  ex.initExport({
    closeDisplayModal: modal.closeDisplayModal, closeThemeModal: themes.closeThemeModal,
    closeGotoLineDialog: modal.closeGotoLineDialog,
  });
  themes.initThemes({ closeExportModal: ex.closeExportModal });
  modal.initModals({ getEditorView: () => ({
    state: { doc: { lines: 1, lineAt: () => ({ number: 1 }) }, selection: { main: { head: 0 } } },
  }) });
  for (const [open, flag, backdrop] of [
    [modal.openDisplayModal, "displayModalOpen", dom.displayModalBackdrop],
    [themes.openThemeModal, "themeModalOpen", dom.themeModalBackdrop],
    [modal.openGotoLineDialog, "gotoLineOpen", dom.gotoLineBackdrop],
  ]) {
    const { save, closing, report } = await pendingQuitSave();
    await open();
    expect(state[flag]).toBe(true);
    save.resolve(report);
    await closing;
    expectDocxDraft();
    expect(state[flag]).toBe(false);
    expect(backdrop.classList.contains("hidden")).toBe(true);
    ex.closeExportModal();
  }
});

test("R4-M-01: About cannot discard the draft before quit is confirmed or revive it afterward", async () => {
  const { save, closing, report } = await pendingQuitSave();
  await modal.openAboutModal();
  expect(state.aboutModalOpen).toBe(true);
  const confirm = deferCommand("confirm_close_window");
  state.workspace.activeTab.dirty = false;
  save.resolve({ ...report, saved: [{ tabId: 42 }] });
  await confirm.started;
  const draftBeforeConfirmation = state.editingExportStyleId;
  confirm.resolve();
  await closing;
  modal.closeAboutModal();
  expect(draftBeforeConfirmation).toBe("");
  expect(state.editingExportStyleId).toBeNull();
  expect(state.exportModalOpen).toBe(false);
  expect(dom.exportEditorPanel.classList.contains("hidden")).toBe(true);
  expect(dom.exportPreviewBox.style.lineHeight).toBe("1.5");
});

for (const outcome of ["error", "failed tab", "dirty", "cancel prompt", "cancel picker", "saved"]) {
  test(`R3-M-01: quit with Save All settles the draft only after ${outcome}`, async () => {
    const tab = state.workspace.activeTab;
    Object.assign(tab, { dirty: true, content: "", revision: 1 });
    await ex.openExportModal("docx");
    newDraft();
    const untitled = outcome.startsWith("cancel");
    const commands = [];
    tauriApi.core.invoke = async cmd => {
      commands.push(cmd);
      if (cmd === "get_workspace") return state.workspace;
      if (cmd === "save_all_tabs") {
        if (outcome === "error") throw new Error("disk full");
        if (outcome === "saved") tab.dirty = false;
        return {
          workspace: state.workspace, saved: [],
          failed: outcome === "failed tab" ? [{ error: "disk full" }] : [],
          needsSaveAs: untitled ? [{ tabId: tab.id, title: tab.title }] : [],
        };
      }
      if (cmd === "pick_save_path") return null;
    };
    let prompts = 0;
    dom.modalActions.appendChild = button => {
      if (!button.className.includes("primary")) return;
      prompts++;
      queueMicrotask(() => {
        if (prompts === 2 && outcome === "cancel prompt") key("Escape", { stopImmediatePropagation() {} });
        else button.emit("click");
      });
    };
    await events.get("leafmark://close-requested")();
    expect(commands).toContain("save_all_tabs");
    expect(prompts).toBe(untitled ? 2 : 1);
    expect(commands.includes("pick_save_path")).toBe(outcome === "cancel picker");
    expect(commands.includes("confirm_close_window")).toBe(outcome === "saved");
    if (outcome === "saved") {
      expect(state.editingExportStyleId).toBeNull();
      expect(state.exportModalOpen).toBe(false);
    } else {
      expectDocxDraft();
    }
  });
}

for (const [button, command] of [
  ["btnExportReloadStyles", "reload_export_styles"],
  ["btnExportSaveAsNew", "save_export_style"],
  ["btnExportSaveAsNew", "set_active_export_style"],
  ["btnExportDeleteStyle", "delete_export_style"],
]) {
  for (const outcome of ["success", "failure"]) {
    test(`R3-M-02: same-window ${command} ${outcome} cannot change a later draft`, async () => {
      await ex.openExportModal("docx");
      if (button === "btnExportSaveAsNew") {
        dom.btnExportNewStyle.emit("click");
        dom.esId.value = "original";
        tauriApi.core.invoke = async () => snapshot("original");
      }
      const old = deferCommand(command);
      const running = dom[button].emit("click");
      await old.started;
      newDraft();
      ex.setExportStatus("current");
      if (outcome === "success") old.resolve(snapshot("obsolete"));
      else old.reject(new Error("obsolete"));
      await running;
      expectDocxDraft();
      expect(dom.exportStatus.textContent).toBe("current");
    });
  }
}

for (const outcome of ["success", "failure"]) {
  for (const command of ["pick_theme_file", "import_theme_file", "delete_theme", "set_active_theme"]) {
    test(`R3-M-03: stale ${command} ${outcome} leaves reopened themes intact`, async () => {
      const original = { id: "old", label: "Old", ui: {}, syntax: {} };
      const fresh = { id: "fresh", label: "Fresh" };
      let listed = [original];
      tauriApi.core.invoke = async cmd => {
        if (cmd === "list_themes") return listed;
        if (cmd === "pick_theme_file") return "theme.json";
        calls.push([cmd]);
        return { themes: [original], activeTheme: original, installed: [original] };
      };
      await themes.openThemeModal();
      const card = dom.themeInstalledList.children[0];
      const old = deferCommand(command);
      const running = command === "delete_theme"
        ? card.children.at(-1).emit("click", { stopPropagation() {} })
        : command === "set_active_theme" ? card.emit("click") : themes.handleImportThemeFile();
      await old.started;
      themes.closeThemeModal();
      listed = [fresh];
      await themes.openThemeModal();
      dom.btnThemeDone.focus();
      themes.setThemeStatus("current");
      const currentCard = dom.themeInstalledList.children.at(-1);
      if (outcome === "failure") old.reject(new Error("obsolete"));
      else if (command === "pick_theme_file") old.resolve("old.json");
      else if (command === "set_active_theme") old.resolve(original);
      else old.resolve({ themes: [original], activeTheme: original, installed: [original] });
      await running;
      expect(calls).toEqual([]);
      expect(dom.themeStatus.textContent).toBe("current");
      expect(state.themes).toEqual([fresh]);
      expect(state.activeTheme).not.toBe(original);
      expect(dom.themeInstalledList.children.at(-1)).toBe(currentCard);
      expect(document.activeElement).toBe(dom.btnThemeDone);
    });
  }
}

for (const timing of ["during confirmation", "after resuming"]) {
  test(`R3-m-01: DOCX completed ${timing} replaces progress with its result`, async () => {
    await ex.openExportModal("docx");
    newDraft();
    const job = deferCommand("export_tab_to_docx");
    const running = dom.btnExportRunDocx.emit("click");
    await job.started;
    expect(dom.exportStatus.textContent).not.toBe("");
    const confirm = modal.showModal({ title: "Quit?" });
    if (timing === "during confirmation") {
      job.resolve("done.docx");
      await running;
    }
    key("Escape", { stopImmediatePropagation() {} });
    await confirm;
    if (timing === "after resuming") {
      expect(dom.btnExportRunDocx.disabled).toBe(true);
      job.resolve("done.docx");
      await running;
    }
    expectDocxDraft();
    expect(dom.btnExportRunDocx.disabled).toBe(false);
    expect(dom.exportStatus.textContent).toContain("done.docx");
  });
}

for (const reopen of [true, false]) {
  test(`R3-M-04: late print preserves a new draft (reopen=${reopen})`, async () => {
    document.head = element();
    let printed = false;
    globalThis.window = { print() { printed = true; } };
    await ex.openExportModal(reopen ? "pdf" : "docx");
    const job = deferCommand("build_print_document");
    const running = dom.btnExportPrintWithStyle.emit("click");
    await job.started;
    if (reopen) {
      ex.closeExportModal();
      await ex.openExportModal("docx");
    }
    newDraft();
    job.resolve({ css: "", html: "<p>print</p>" });
    await running;
    expect(printed).toBe(true);
    expectDocxDraft();
  });
}

for (const outcome of ["success", "failure"]) {
  test(`R2-M-01: stale theme ${outcome} cannot replace the list or steal focus`, async () => {
    const fresh = [{ id: "fresh", label: "Fresh" }];
    tauriApi.core.invoke = async () => fresh;
    const old = deferCommand("list_themes");
    const opening = themes.openThemeModal();
    themes.closeThemeModal();
    await themes.openThemeModal();
    dom.btnThemeDone.focus();
    if (outcome === "success") old.resolve([{ id: "old", label: "Old" }]);
    else old.reject(new Error("obsolete"));
    await opening;
    expect(state.themes).toEqual(fresh);
    expect(document.activeElement).toBe(dom.btnThemeDone);
  });
}

for (const choice of ["Escape", "cancel", "discard", "close-export"]) {
  test(`R2-M-02: dirty quit with an export draft: ${choice}`, async () => {
    state.workspace.activeTab.dirty = true;
    await ex.openExportModal("docx");
    dom.btnExportNewStyle.emit("click");
    dom.esName.value = "  Draft  ";
    dom.esLineHeight.value = "2.10";
    dom.esLineHeight.emit("input");
    dom.esLineHeight.focus();
    const actions = [];
    dom.modalActions.appendChild = button => actions.push(button);
    const answer = modal.showModal({
      title: "Quit?", listItems: state.workspace.tabs.filter(tab => tab.dirty).map(tab => tab.title),
      buttons: [{ label: "Cancel", value: "cancel" }, { label: "Discard", value: "discard" }],
    });
    expect(state.exportModalOpen).toBe(false);
    expect(dom.exportModalBackdrop.classList.contains("hidden")).toBe(true);
    expect(state.editingExportStyleId).toBe("");
    if (choice === "close-export") ex.closeExportModal();
    if (choice === "Escape") key("Escape", { stopImmediatePropagation() {} });
    else actions[choice === "discard" ? 1 : 0].emit("click");
    expect(await answer).toBe(choice === "discard" ? "discard" : "cancel");
    if (choice === "discard" || choice === "close-export") {
      expect(state.exportModalOpen).toBe(false);
      expect(state.editingExportStyleId).toBeNull();
      return;
    }
    expect(state.exportModalOpen).toBe(true);
    expect(dom.exportModalBackdrop.classList.contains("hidden")).toBe(false);
    expect(state.exportFormat).toBe("docx");
    expect(dom.btnExportRunPdf.disabled).toBe(true);
    expect(state.editingExportStyleId).toBe("");
    expect(dom.esName.value).toBe("  Draft  ");
    expect(dom.esLineHeight.value).toBe("2.10");
    expect(dom.exportPreviewBox.style.lineHeight).toBe("2.1");
    expect(document.activeElement).toBe(dom.esLineHeight);
  });
}

for (const [button, command] of [
  ["btnExportReloadStyles", "reload_export_styles"],
  ["btnExportSaveStyle", "save_export_style"],
  ["btnExportSaveStyle", "set_active_export_style"],
  ["btnExportDeleteStyle", "delete_export_style"],
  ["exportStyleSelect", "set_active_export_style"],
]) {
  test(`R2-M-03: late ${button} / ${command} leaves the new DOCX draft intact`, async () => {
    await ex.openExportModal("pdf");
    dom.btnExportEditStyle.emit("click");
    const old = deferCommand(command);
    const running = dom[button].emit(button === "exportStyleSelect" ? "change" : "click");
    await old.started;
    ex.closeExportModal();
    await ex.openExportModal("docx");
    dom.btnExportNewStyle.emit("click");
    dom.esLineHeight.value = "2.2";
    dom.esLineHeight.emit("input");
    if (button === "exportStyleSelect") old.reject(new Error("obsolete"));
    else old.resolve(snapshot("obsolete"));
    await running;
    expect(state.exportStyles).toEqual(snapshot("paper").styles);
    expect(state.editingExportStyleId).toBe("");
    expect(dom.exportPreviewBox.style.lineHeight).toBe("2.2");
    expect(dom.exportStatus.textContent).toBe("");
  });
}

test("R2-m-02: About wraps Tab both ways and returns focus to the opener", async () => {
  const opener = element();
  opener.focus();
  await modal.openAboutModal();
  expect(document.activeElement).toBe(dom.btnAboutClose);
  key("Tab");
  expect(document.activeElement).toBe(dom.btnCloseAboutModal);
  key("Tab", { shiftKey: true });
  expect(document.activeElement).toBe(dom.btnAboutClose);
  dom.btnAboutClose.emit("click");
  expect(document.activeElement).toBe(opener);
});

for (const mode of ["preview", "empty"]) {
  test(`R2-m-02: closing About with a detached opener avoids editor focus in ${mode}`, async () => {
    if (mode === "preview") state.viewMode = "preview";
    else state.workspace = { activeTab: null, activeTabId: null, tabs: [] };
    const opener = element();
    const editor = element();
    modal.initModals({ focusEditor: () => editor.focus() });
    opener.focus();
    await modal.openAboutModal();
    opener.isConnected = false;
    modal.closeAboutModal();
    expect(document.activeElement).not.toBe(editor);
    expect(document.activeElement).not.toBe(opener);
  });
}

test("About and Export replace one another; Go To Line yields to About", async () => {
  const view = { state: { doc: { lines: 2, lineAt: () => ({ number: 1 }) }, selection: { main: { head: 0 } } } };
  modal.initModals({ getEditorView: () => view });
  modal.openGotoLineDialog();
  expect(state.gotoLineOpen).toBe(true);
  await modal.openAboutModal();
  expect(state.gotoLineOpen).toBe(false);
  expect(state.aboutModalOpen).toBe(true);
  await ex.openExportModal();
  expect(state.aboutModalOpen).toBe(false);
  expect(state.exportModalOpen).toBe(true);
  await modal.openAboutModal();
  expect(state.exportModalOpen).toBe(false);
  expect(state.aboutModalOpen).toBe(true);
});

test("confirmation takes priority over About in both directions", async () => {
  await modal.openAboutModal();
  const answer = modal.showModal({ title: "Save?" });
  expect(state.aboutModalOpen).toBe(false);
  await modal.openAboutModal();
  expect(state.aboutModalOpen).toBe(false);
  expect(state.modalOpen).toBe(true);
  key("Escape", { stopImmediatePropagation() {} });
  expect(await answer).toBe("cancel");
});

test("F11 is consumed without toggling focus while About is open", async () => {
  app.setupShortcuts();
  await modal.openAboutModal();
  key("F11");
  expect(state.focusMode).toBe(false);
  key("Escape");
  key("F11");
  expect(state.focusMode).toBe(true);
});

test("holding Ctrl+Shift+E toggles and persists the sidebar only once", () => {
  app.setupShortcuts();
  initFolder({ applyDisplayPrefs: modal.applyDisplayPrefs });
  const mods = { ctrlKey: true, shiftKey: true };
  key("E", mods);
  expect(state.displayPrefs.showFolderSidebar).toBe(true);
  key("E", { ...mods, repeat: true });
  expect(state.displayPrefs.showFolderSidebar).toBe(true);
  expect(calls.filter(([cmd]) => cmd === "save_display_prefs")).toHaveLength(1);
});

for (const [field, pref, valid, max] of [
  ["dsEditorLineHeight", "editorLineHeight", 1.9, 2.5],
  ["dsPreviewLineHeight", "previewLineHeight", 2, 2.5],
  ["dsPreviewParagraphSpacing", "previewParagraphSpacingEm", 0.8, 2.5],
  ["dsEditorSize", "editorFontSizePx", 16, 28],
  ["dsPreviewSize", "previewFontSizePx", 18, 28],
  ["dsZoomPercent", "zoomPercent", 120, 220],
]) {
  test(`${pref}: blanks do not commit, blur and change show the effective value`, () => {
    ex.applyExportSnapshot(snapshot("paper"));
    modal.openDisplayModal();
    const input = dom[field];
    for (const value of [String(valid), "", "  "]) {
      input.value = value;
      input.emit("input");
      expect(state.displayPrefs[pref]).toBe(valid);
    }
    input.emit("blur");
    expect(input.value).toBe(String(valid));
    input.value = "999";
    input.emit("input");
    expect(state.displayPrefs[pref]).toBe(max);
    input.emit("change");
    expect(input.value).toBe(String(max));
    expect(dom.exportPreviewBox.style.lineHeight).toBe("1.5");
    expect(state.exportStyles[0].lineHeight).toBe(1.5);
  });
}

test("Escape while blank saves the last valid spacing", () => {
  app.setupShortcuts();
  modal.openDisplayModal();
  for (const value of ["1.2", ""]) {
    dom.dsPreviewParagraphSpacing.value = value;
    dom.dsPreviewParagraphSpacing.emit("input");
  }
  key("Escape");
  expect(state.displayModalOpen).toBe(false);
  expect(dom.dsPreviewParagraphSpacing.value).toBe("1.2");
  expect(calls.at(-1)[1].prefs.previewParagraphSpacingEm).toBe(1.2);
});

test("stored non-numbers fall back individually without dropping valid settings", () => {
  for (const bad of [null, "", " ", "2", true, [2], {}]) {
    globalThis.localStorage = { getItem: () => JSON.stringify({
      editorLineHeight: bad, previewLineHeight: bad, previewParagraphSpacingEm: bad, zoomPercent: 130,
    }) };
    expect(modal.loadDisplayPrefs()).toMatchObject({
      editorLineHeight: 1.65, previewLineHeight: 1.7, previewParagraphSpacingEm: 0.7, zoomPercent: 130,
    });
  }
});

test("invalid backend values use defaults; absent fields still inherit the cache", async () => {
  Object.assign(state.displayPrefs, {
    editorLineHeight: 2, previewLineHeight: 2, previewParagraphSpacingEm: 1, zoomPercent: 150,
  });
  tauriApi.core.invoke = async () => ({
    exists: true, prefs: { editorLineHeight: null, previewLineHeight: "2", previewParagraphSpacingEm: "" },
  });
  await modal.syncDisplayPrefsFromBackend();
  expect(state.displayPrefs).toMatchObject({
    editorLineHeight: 1.65, previewLineHeight: 1.7, previewParagraphSpacingEm: 0.7, zoomPercent: 150,
  });
});

test("language change preserves a loaded About version through DOM translation", async () => {
  const tag = html.match(/<span id="about-version"[^>]*>/)[0];
  const translation = tag.match(/data-i18n="([^"]+)"/)?.[1];
  if (translation) dom.aboutVersion.setAttribute("data-i18n", translation);
  document.querySelectorAll = selector => selector === "[data-i18n]" && translation ? [dom.aboutVersion] : [];
  await modal.openAboutModal();
  expect(dom.aboutVersion.textContent).toBe("v1.2.3");
  modal.setAppLanguage("ja", { persist: false });
  expect(dom.aboutVersion.textContent).toBe("v1.2.3");
});

test("language refresh previews the unsaved style instead of the preset", async () => {
  await ex.openExportModal();
  dom.btnExportNewStyle.emit("click");
  dom.esLineHeight.value = "2.1";
  dom.esLineHeight.emit("input");
  expect(dom.exportPreviewBox.style.lineHeight).toBe("2.1");
  modal.setAppLanguage("zh-TW", { persist: false });
  expect(dom.exportPreviewBox.style.lineHeight).toBe("2.1");
  expect(state.exportStyles[0].lineHeight).toBe(1.5);
});

const formats = [
  ["html", "btnExportRunHtml", "export_markdown_html"],
  ["docx", "btnExportRunDocx", "export_tab_to_docx"],
  ["pdf", "btnExportRunPdf", "export_tab_to_pdf"],
];
test("pending input during diagram extraction cancels export before IPC", async () => {
  await ex.openExportModal("html");
  state.mermaidExportMode = "rendered";
  let pending = false;
  ex.initExport({ hasPendingEdit: () => pending });
  try {
    const extraction = deferCommand("extract_tab_mermaid_blocks");
    const run = dom.btnExportRunHtml.emit("click");
    await extraction.started;
    pending = true;
    extraction.resolve({ revision: 8, blocks: [] });
    await run;
    expect(calls.some(([cmd]) => cmd === "export_markdown_html")).toBe(false);
    expect(dom.exportStatus.textContent).not.toBe("");
  } finally {
    ex.initExport({ hasPendingEdit: () => false });
  }
});

for (const [format, key, command] of formats) {
  test(`${format}: rendered export submits extraction revision even for empty blocks`, async () => {
    await ex.openExportModal(format);
    state.mermaidExportMode = "rendered";
    const extraction = deferCommand("extract_tab_mermaid_blocks");
    const run = dom[key].emit("click");
    await extraction.started;
    extraction.resolve({ revision: 7, blocks: [] });
    await run;
    expect(calls.find(([cmd]) => cmd === command)?.[1].expectedRevision).toBe(7);
  });
  for (const outcome of ["success", "failure"]) {
    test(`R2-m-01: late ${format} ${outcome} cannot write into a reopened dialog`, async () => {
      await ex.openExportModal(format);
      const old = deferCommand(command);
      const run = dom[key].emit("click");
      await old.started;
      expect(dom.exportStatus.textContent).not.toBe("");
      ex.closeExportModal();
      await ex.openExportModal("docx");
      if (outcome === "success") old.resolve("old-output");
      else old.reject(new Error("obsolete"));
      await run;
      expect(dom.exportStatus.textContent).toBe("");
      if (outcome === "success") expect(dom.statusMessage.textContent).toContain("old-output");
    });
  }

  test(`${format}: click flushes, picks a path and exports the active tab and style`, async () => {
    await ex.openExportModal(format);
    ex.initExport({ flushPendingEdit: async () => { calls.push(["flush"]); return true; } });
    calls.length = 0;
    await dom[key].emit("click");
    expect(calls).toEqual([
      ["flush"], [`pick_export_${format}_path`, { defaultName: "draft.md" }],
      [command, expect.objectContaining({ tabId: 42, styleId: "paper", outputPath: "output" })],
    ]);
    expect(dom[key].disabled).toBe(false);
  });

  test(`${format}: hidden or closed run buttons cannot invoke IPC`, async () => {
    await ex.openExportModal(format);
    calls.length = 0;
    for (const [, other] of formats) {
      if (other === key) continue;
      await dom[other].emit("click");
      expect(dom[other].disabled).toBe(true);
      expect(dom[other].getAttribute("aria-hidden")).toBe("true");
      expect(dom[other].classList.contains("hidden")).toBe(true);
    }
    ex.closeExportModal();
    await dom[key].emit("click");
    expect(calls).toEqual([]);
  });
}

test("a synthetic event on a disabled active format does not start an export", async () => {
  await ex.openExportModal("pdf");
  calls.length = 0;
  dom.btnExportRunPdf.disabled = true;
  await dom.btnExportRunPdf.emit("click");
  expect(calls).toEqual([]);
});

test("busy survives language refresh; completion cannot unlock a previous format", async () => {
  await ex.openExportModal("pdf");
  const pending = Promise.withResolvers();
  let picks = 0;
  tauriApi.core.invoke = async cmd => {
    if (cmd === "pick_export_pdf_path") { picks++; return pending.promise; }
    if (cmd === "list_export_styles") return snapshot("paper");
    return "output";
  };
  const run = dom.btnExportRunPdf.emit("click");
  modal.refreshDynamicI18n();
  expect(dom.btnExportRunPdf.disabled).toBe(true);
  await dom.btnExportRunPdf.emit("click");
  await ex.openExportModal("docx");
  pending.resolve("output");
  await run;
  expect(picks).toBe(1);
  expect(dom.btnExportRunPdf.disabled).toBe(true);
  expect(dom.btnExportRunHtml.disabled).toBe(true);
  expect(dom.btnExportRunDocx.disabled).toBe(false);
});

async function pendingExport() {
  const requested = Promise.withResolvers();
  const styles = Promise.withResolvers();
  const invoke = tauriApi.core.invoke;
  tauriApi.core.invoke = cmd => {
    if (cmd !== "list_export_styles") return invoke(cmd);
    tauriApi.core.invoke = invoke;
    requested.resolve();
    return styles.promise;
  };
  const opening = ex.openExportModal("pdf");
  await requested.promise;
  return async () => { styles.resolve(snapshot("obsolete")); await opening; };
}

test("R3-m-01: Confirm keeps the DOCX job but cancels a pending PDF opening", async () => {
  await ex.openExportModal("docx");
  newDraft();
  const job = deferCommand("export_tab_to_docx");
  const running = dom.btnExportRunDocx.emit("click");
  await job.started;
  const finish = await pendingExport();
  const confirm = modal.showModal({ title: "Quit?" });
  await finish();
  const hidden = !state.exportModalOpen;
  key("Escape", { stopImmediatePropagation() {} });
  await confirm;
  job.resolve("done.docx");
  await running;
  expect(hidden).toBe(true);
  expectDocxDraft();
  expect(dom.exportStatus.textContent).toContain("done.docx");
});

test("late PDF response cannot replace DOCX styles or format", async () => {
  const finish = await pendingExport();
  await ex.openExportModal("docx");
  await finish();
  expect(state.exportFormat).toBe("docx");
  expect(state.activeExportStyleId).toBe("paper");
  expect(state.exportStyles).toEqual(snapshot("paper").styles);
});

test("closing during flush prevents the style request", async () => {
  const flush = Promise.withResolvers();
  ex.initExport({ flushPendingEdit: () => flush.promise });
  const opening = ex.openExportModal();
  ex.closeExportModal();
  flush.resolve(true);
  await opening;
  expect(calls).toEqual([]);
  expect(state.exportModalOpen).toBe(false);
});

for (const [name, interrupt] of [
  ["close", ex.closeExportModal], ["About", modal.openAboutModal], ["Display", modal.openDisplayModal],
  ["Confirm", () => { void modal.showModal({ title: "Save?" }); }],
]) {
  test(`${name} invalidates a pending export without committing its snapshot`, async () => {
    const finish = await pendingExport();
    await interrupt();
    await finish();
    expect(state.exportModalOpen).toBe(false);
    expect(state.exportStyles).toEqual([]);
  });
}
