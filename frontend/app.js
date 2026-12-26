// leafmark — Pure Vanilla ES Modules Frontend (Zero node_modules)
// All document state, atomic saves, search/replace, and Markdown sanitization live in Rust.

import { t, setLanguage, normalizeLanguage } from "./i18n.js";
import {
  tauriApi,
  state,
  dom,
  invoke,
  listen,
  IMAGE_EXT_RE,
  setStatusMessage,
  formatBytes,
} from "./modules/state.js";
import {
  initOutline,
  extractMarkdownHeadings,
  renderOutline,
} from "./modules/outline.js";
import {
  initThemes,
  applyLeafmarkTheme,
  applyTheme,
  initTheme,
  renderInstalledThemes,
  openThemeModal,
  closeThemeModal,
  bindThemeEvents,
} from "./modules/themes.js";
import {
  configureEditor,
  initEditor,
  getEditorView,
  getEditorText,
  focusEditor,
  requestEditorMeasure,
  setEditorContent,
  applyEditorPerformanceMode,
  handleDroppedImages,
  updateCursorAndCounts,
  setupScrollSync,
  syncPreviewToEditor,
  reconfigureWordWrap,
  reconfigurePlaceholder,
  setupSplitter,
  applyMarkdownFormat,
} from "./modules/editor.js";
import {
  initSearch,
  setupSearchDialogDrag,
  openSearchPanel,
  closeSearchPanel,
  stepSearchMatch,
  renderSearchResults,
  runSearch,
  updateSearchDialogPosition,
  bindSearchEvents,
} from "./modules/search.js";
import {
  initMenubar,
  closeMenubar,
  bindMenubar,
} from "./modules/menubar.js";
import {
  initModals,
  setViewMode,
  applySplitRatio,
  loadDisplayPrefs,
  syncDisplayPrefsFromBackend,
  flushDisplayPrefsSave,
  updateLanguageMenuChecks,
  setAppLanguage,
  applyDisplayPrefs,
  setWordWrap,
  setScrollSync,
  setOutlineOpen,
  setShowToolbar,
  setZoomPercent,
  adjustZoom,
  openDisplayModal,
  closeDisplayModal,
  showModal,
  openGotoLineDialog,
  closeGotoLineDialog,
  bindDisplayAndGotoEvents,
} from "./modules/modals.js";
import {
  initExport,
  populateExportStyleSelect,
  openExportModal,
  closeExportModal,
  handlePrintDocument,
  bindExportEvents,
} from "./modules/export.js";

export { extractMarkdownHeadings };

async function refreshPreview(markdown) {
  const seq = ++state.renderSeq;
  try {
    const html = await invoke("render_markdown", {
      markdown,
      tabId: state.workspace.activeTabId,
    });
    if (seq === state.renderSeq) {
      // Output is strictly sanitized by Rust ammonia::Builder
      dom.preview.innerHTML = html;
      if (state.displayPrefs.scrollSync && state.viewMode === "split") {
        requestAnimationFrame(() => {
          if (seq === state.renderSeq && state.displayPrefs.scrollSync && state.viewMode === "split") {
            syncPreviewToEditor({ respectPreviewScroll: true });
          }
        });
        for (const img of dom.preview.querySelectorAll("img")) {
          if (!img.complete) {
            img.addEventListener(
              "load",
              () => {
                if (seq === state.renderSeq && state.displayPrefs.scrollSync && state.viewMode === "split") {
                  syncPreviewToEditor({ respectPreviewScroll: true });
                }
              },
              { once: true }
            );
          }
        }
      }
    }
  } catch (err) {
    if (seq === state.renderSeq) {
      setStatusMessage(t("status.renderFailed", { err }), true);
    }
  }
}

function updateWindowTitle() {
  const active = state.workspace.activeTab;
  const title = active
    ? `${active.dirty ? "● " : ""}${active.title} — leafmark`
    : "leafmark";
  document.title = title;
  if (tauriApi?.window?.getCurrentWindow) {
    tauriApi.window.getCurrentWindow().setTitle(title).catch(() => {});
  }
}

function renderTabs() {
  const { tabs, activeTabId } = state.workspace;
  dom.tabList.textContent = "";

  for (const tab of tabs) {
    const item = document.createElement("div");
    item.className = "tab-item" + (tab.id === activeTabId ? " active" : "");
    item.setAttribute("role", "tab");
    item.setAttribute("aria-selected", String(tab.id === activeTabId));
    item.dataset.tabId = String(tab.id);
    item.title = tab.path || tab.title;

    if (tab.dirty) {
      const dot = document.createElement("span");
      dot.className = "tab-dirty";
      dot.textContent = "●";
      dot.setAttribute("aria-label", t("tab.dirtyAria"));
      item.appendChild(dot);
    }

    const titleEl = document.createElement("span");
    titleEl.className = "tab-title";
    titleEl.textContent = tab.title;
    item.appendChild(titleEl);

    const closeBtn = document.createElement("button");
    closeBtn.className = "tab-close";
    closeBtn.type = "button";
    closeBtn.textContent = "×";
    const closeTitle = t("tab.closeTitle", { title: tab.title });
    closeBtn.title = closeTitle;
    closeBtn.setAttribute("aria-label", closeTitle);
    closeBtn.addEventListener("click", (e) => {
      e.stopPropagation();
      handleCloseTab(tab.id);
    });
    item.appendChild(closeBtn);

    item.addEventListener("click", () => handleSelectTab(tab.id));
    item.addEventListener("mousedown", (e) => {
      if (e.button === 1) {
        e.preventDefault();
      }
    });
    item.addEventListener("auxclick", (e) => {
      if (e.button === 1) {
        e.preventDefault();
        handleCloseTab(tab.id);
      }
    });

    dom.tabList.appendChild(item);
  }
}

function updateUndoRedoButtons() {
  const active = state.workspace.activeTab;
  const isReadOnly = Boolean(active?.readOnly);
  const undoDisabled = isReadOnly || !(active && active.canUndo);
  const redoDisabled = isReadOnly || !(active && active.canRedo);
  if (dom.btnUndo) dom.btnUndo.disabled = undoDisabled;
  if (dom.miUndo) dom.miUndo.disabled = undoDisabled;
  if (dom.btnRedo) dom.btnRedo.disabled = redoDisabled;
  if (dom.miRedo) dom.miRedo.disabled = redoDisabled;
}


function updateToolbarForActiveTab(active) {
  const isReadOnly = Boolean(active?.readOnly);
  const roTitle = t("largeFile.readOnlyTip");
  if (dom.btnSave) {
    dom.btnSave.disabled = isReadOnly;
    dom.btnSave.title = isReadOnly ? roTitle : t("toolbar.saveTitle");
  }
  if (dom.miSave) {
    dom.miSave.disabled = isReadOnly;
    dom.miSave.title = isReadOnly ? roTitle : "";
  }
  if (dom.miSaveAs) {
    dom.miSaveAs.disabled = isReadOnly;
    dom.miSaveAs.title = isReadOnly ? roTitle : "";
  }
  if (dom.miExportPdf) {
    dom.miExportPdf.disabled = isReadOnly;
    dom.miExportPdf.title = isReadOnly ? roTitle : "";
  }
  if (dom.miExportDocx) {
    dom.miExportDocx.disabled = isReadOnly;
    dom.miExportDocx.title = isReadOnly ? roTitle : "";
  }
  if (dom.miPrint) {
    dom.miPrint.disabled = isReadOnly;
    dom.miPrint.title = isReadOnly ? roTitle : "";
  }
  for (const el of [dom.miFmtBold, dom.miFmtItalic, dom.miFmtCode, dom.miFmtLink]) {
    if (el) {
      el.disabled = isReadOnly;
      el.title = isReadOnly ? roTitle : "";
    }
  }
  for (const btn of dom.modeButtons) {
    if (btn.dataset.mode === "split" || btn.dataset.mode === "preview") {
      btn.disabled = isReadOnly;
      btn.title = isReadOnly
        ? roTitle
        : btn.dataset.mode === "split"
          ? t("toolbar.modeSplitTitle")
          : t("toolbar.modePreviewTitle");
    }
  }
  for (const item of dom.miModeButtons) {
    if (item.dataset.mode === "split" || item.dataset.mode === "preview") {
      item.disabled = isReadOnly;
      item.title = isReadOnly ? roTitle : "";
    }
  }
  updateUndoRedoButtons();
}

async function loadTabChunk(chunkIndex) {
  const active = state.workspace.activeTab;
  if (!active || !active.readOnly) return;
  const tabId = active.id;
  const maxIndex = Math.max(0, (Number(active.chunkCount) || 1) - 1);
  const clamped = Math.max(0, Math.min(maxIndex, Math.floor(Number(chunkIndex) || 0)));
  const seq = ++state.chunkLoadSeq;
  try {
    const snapshot = await invoke("load_tab_chunk", {
      tabId,
      chunkIndex: clamped,
    });
    if (seq !== state.chunkLoadSeq || state.workspace.activeTabId !== tabId) return;
    applyWorkspace(snapshot, { preserveEditorFocus: true, resetScroll: true });
    const loadedActive = snapshot.activeTab;
    const loadedPage = (Number(loadedActive?.chunkIndex) || 0) + 1;
    const loadedCount = Math.max(1, Number(loadedActive?.chunkCount) || 1);
    setStatusMessage(t("largeFile.chunkLoaded", { page: loadedPage, total: loadedCount }), false, 2000);
  } catch (err) {
    if (seq !== state.chunkLoadSeq || state.workspace.activeTabId !== tabId) return;
    setStatusMessage(t("largeFile.chunkLoadFailed", { err }), true, 6000);
  }
}

function renderLargeFileBanner(active) {
  if (!dom.largeFileBanner || !dom.largeFileText || !dom.largeFileControls) return;
  dom.largeFileControls.textContent = "";

  if (!active || (!active.readOnly && !active.isLargeFile)) {
    dom.largeFileBanner.classList.add("hidden");
    dom.largeFileBanner.classList.remove("read-only");
    dom.largeFileText.textContent = "";
    return;
  }

  const sizeText = formatBytes(active.fileSizeBytes || active.content.length);

  if (active.readOnly) {
    const chunkIndex = Number(active.chunkIndex) || 0;
    const chunkCount = Math.max(1, Number(active.chunkCount) || 1);
    const currentPage = chunkIndex + 1;

    dom.largeFileBanner.classList.add("read-only");
    dom.largeFileText.textContent = t("largeFile.readOnlyBanner", {
      size: sizeText,
      page: currentPage,
      total: chunkCount,
    });

    const prevBtn = document.createElement("button");
    prevBtn.type = "button";
    prevBtn.className = "action-btn";
    prevBtn.textContent = t("largeFile.prevPage");
    prevBtn.disabled = chunkIndex <= 0;
    prevBtn.addEventListener("click", () => loadTabChunk(chunkIndex - 1));

    const pageInput = document.createElement("input");
    pageInput.type = "number";
    pageInput.className = "chunk-page-input";
    pageInput.min = "1";
    pageInput.max = String(chunkCount);
    pageInput.value = String(currentPage);
    pageInput.setAttribute("aria-label", t("largeFile.pageInputAria"));
    pageInput.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        const targetPage = Math.max(1, Math.min(chunkCount, Math.floor(Number(pageInput.value) || 1)));
        pageInput.value = String(targetPage);
        loadTabChunk(targetPage - 1);
      }
    });

    const totalLabel = document.createElement("span");
    totalLabel.className = "chunk-page-label";
    totalLabel.textContent = t("largeFile.pageTotal", { total: chunkCount });

    const nextBtn = document.createElement("button");
    nextBtn.type = "button";
    nextBtn.className = "action-btn";
    nextBtn.textContent = t("largeFile.nextPage");
    nextBtn.disabled = chunkIndex >= chunkCount - 1;
    nextBtn.addEventListener("click", () => loadTabChunk(chunkIndex + 1));

    dom.largeFileControls.appendChild(prevBtn);
    dom.largeFileControls.appendChild(pageInput);
    dom.largeFileControls.appendChild(totalLabel);
    dom.largeFileControls.appendChild(nextBtn);
    dom.largeFileBanner.classList.remove("hidden");
    return;
  }

  dom.largeFileBanner.classList.remove("read-only");
  dom.largeFileText.textContent = t("largeFile.largeBanner", { size: sizeText });

  const refreshBtn = document.createElement("button");
  refreshBtn.type = "button";
  refreshBtn.className = "action-btn";
  refreshBtn.textContent = t("largeFile.refreshPreview");
  refreshBtn.addEventListener("click", () => {
    if (state.viewMode === "edit") {
      setViewMode("split");
    } else {
      refreshPreview(getEditorText());
    }
  });
  dom.largeFileControls.appendChild(refreshBtn);
  dom.largeFileBanner.classList.remove("hidden");
}

function applyWorkspace(snapshot, { preserveEditorFocus = false, resetScroll = false } = {}) {
  const prevActiveId = state.workspace.activeTabId;
  state.workspace = snapshot;
  renderTabs();
  updateWindowTitle();

  const active = snapshot.activeTab;
  updateToolbarForActiveTab(active);
  applyEditorPerformanceMode(active);

  if (!active) {
    if (state.editDebounceTimer) {
      clearTimeout(state.editDebounceTimer);
      state.editDebounceTimer = null;
    }
    dom.emptyState.classList.remove("hidden");
    setEditorContent("", { resetScroll: true });
    dom.preview.textContent = "";
    dom.statusPath.textContent = t("status.noOpenDoc");
    dom.statusPath.title = "";
    dom.statusEol.textContent = "-";
    dom.statusReadonly?.classList.add("hidden");
    dom.statusFileSize?.classList.add("hidden");
    updateCursorAndCounts();
    renderOutline("");
    renderLargeFileBanner(null);
    state.externalChanges.clear();
    renderExternalChangeBanner();
    return;
  }

  dom.emptyState.classList.add("hidden");

  const tabChanged = prevActiveId !== active.id;
  if (tabChanged) {
    if (active.readOnly || active.isLargeFile) {
      if (state.viewMode !== "edit") {
        setViewMode("edit", { isUserAction: false });
      }
    } else if (state.viewMode !== state.preferredViewMode) {
      setViewMode(state.preferredViewMode, { isUserAction: false });
    }
  }

  const shouldResetScroll = tabChanged || resetScroll;
  if (shouldResetScroll || getEditorText() !== active.content) {
    if (state.editDebounceTimer) {
      clearTimeout(state.editDebounceTimer);
      state.editDebounceTimer = null;
    }
    if (state.previewDebounceTimer) {
      clearTimeout(state.previewDebounceTimer);
      state.previewDebounceTimer = null;
    }
    setEditorContent(active.content, { resetScroll: shouldResetScroll });
    if (shouldResetScroll) {
      dom.previewPane.scrollTop = 0;
    }
  }

  dom.statusPath.textContent = active.path || t("status.unsavedSuffix", { title: active.title });
  dom.statusPath.title = active.path || active.title;
  dom.statusEol.textContent = active.lineEnding || "LF";
  if (dom.statusReadonly) {
    dom.statusReadonly.classList.toggle("hidden", !active.readOnly);
  }
  if (dom.statusFileSize) {
    const showSize = Boolean(active.readOnly || active.isLargeFile);
    dom.statusFileSize.classList.toggle("hidden", !showSize);
    if (showSize) {
      dom.statusFileSize.textContent = formatBytes(active.fileSizeBytes || active.content.length);
    }
  }

  updateCursorAndCounts();
  if (active.readOnly || active.isLargeFile) {
    state.outlineHeadings = [];
    state.activeOutlineLine = -1;
    if (dom.outlineList) {
      dom.outlineList.textContent = "";
      const empty = document.createElement("div");
      empty.className = "outline-empty";
      empty.textContent = t("outline.paused");
      dom.outlineList.appendChild(empty);
    }
    if (active.readOnly) {
      dom.preview.textContent = "";
    }
  } else {
    renderOutline(active.content);
    refreshPreview(active.content);
  }
  renderLargeFileBanner(active);
  renderExternalChangeBanner();

  if (preserveEditorFocus) {
    focusEditor();
  }
}

function syncLocalTabMeta(tabId, dirty, revision, canUndo, canRedo, content) {
  let dirtyChanged = false;
  const summary = state.workspace.tabs.find((t) => t.id === tabId);
  if (summary) {
    if (summary.dirty !== dirty) {
      summary.dirty = dirty;
      dirtyChanged = true;
    }
    if (typeof revision === "number") summary.revision = revision;
    if (typeof canUndo === "boolean") summary.canUndo = canUndo;
    if (typeof canRedo === "boolean") summary.canRedo = canRedo;
  }
  if (state.workspace.activeTab && state.workspace.activeTab.id === tabId) {
    if (state.workspace.activeTab.dirty !== dirty) {
      state.workspace.activeTab.dirty = dirty;
      dirtyChanged = true;
    }
    if (typeof revision === "number") state.workspace.activeTab.revision = revision;
    if (typeof canUndo === "boolean") state.workspace.activeTab.canUndo = canUndo;
    if (typeof canRedo === "boolean") state.workspace.activeTab.canRedo = canRedo;
    state.workspace.activeTab.content = content;
  }
  if (dirtyChanged) {
    renderTabs();
    updateWindowTitle();
    renderExternalChangeBanner();
  }
  updateUndoRedoButtons();
}

async function syncEditorContentNow(tabId, content) {
  const prev = state.editFlushPromise || Promise.resolve();
  const p = prev
    .catch(() => {})
    .then(async () => {
      const res = await invoke("update_tab_content", { tabId, content });
      syncLocalTabMeta(res.tabId, res.dirty, res.revision, res.canUndo, res.canRedo, content);
      return res;
    });
  state.editFlushPromise = p;
  try {
    return await p;
  } finally {
    if (state.editFlushPromise === p) {
      state.editFlushPromise = null;
    }
  }
}

async function flushPendingEdit() {
  if (state.editDebounceTimer) {
    clearTimeout(state.editDebounceTimer);
    state.editDebounceTimer = null;
    const activeId = state.workspace.activeTabId;
    if (activeId != null) {
      try {
        await syncEditorContentNow(activeId, getEditorText());
      } catch (err) {
        setStatusMessage(t("status.syncFailed", { err }), true);
      }
    }
  }
  while (state.editFlushPromise) {
    try {
      await state.editFlushPromise;
    } catch {
      // Error already surfaced by the initiating sync
    }
  }
}

async function handleUndo() {
  if (state.historyInFlight) return;
  const active = state.workspace.activeTab;
  if (!active) return;
  if (active.readOnly) {
    setStatusMessage(t("largeFile.readOnlyTip"), true, 3000);
    return;
  }
  const activeId = active.id;

  state.historyInFlight = true;
  try {
    await flushPendingEdit();
    const res = await invoke("undo_tab", { tabId: activeId });
    applyWorkspace(res.workspace, { preserveEditorFocus: true });
    scheduleRecoverySnapshot(300);
    if (res.changed && state.searchOpen) {
      await runSearch();
    }
  } catch (err) {
    setStatusMessage(t("status.undoFailed", { err }), true);
  } finally {
    state.historyInFlight = false;
  }
}

async function handleRedo() {
  if (state.historyInFlight) return;
  const active = state.workspace.activeTab;
  if (!active) return;
  if (active.readOnly) {
    setStatusMessage(t("largeFile.readOnlyTip"), true, 3000);
    return;
  }
  const activeId = active.id;

  state.historyInFlight = true;
  try {
    await flushPendingEdit();
    const res = await invoke("redo_tab", { tabId: activeId });
    applyWorkspace(res.workspace, { preserveEditorFocus: true });
    scheduleRecoverySnapshot(300);
    if (res.changed && state.searchOpen) {
      await runSearch();
    }
  } catch (err) {
    setStatusMessage(t("status.redoFailed", { err }), true);
  } finally {
    state.historyInFlight = false;
  }
}

// ---------- Workspace Actions ----------

async function handleNewTab() {
  await flushPendingEdit();
  try {
    const snapshot = await invoke("new_tab");
    applyWorkspace(snapshot, { preserveEditorFocus: true });
    setStatusMessage(t("status.newTabCreated"));
    if (state.searchOpen) {
      runSearch();
    }
  } catch (err) {
    setStatusMessage(t("status.newTabFailed", { err }), true);
  }
}

async function openFilePaths(paths) {
  if (!paths || paths.length === 0) return;
  await flushPendingEdit();
  try {
    const res = await invoke("open_files", { paths });
    applyWorkspace(res.workspace, { preserveEditorFocus: true });
    if (res.errors.length > 0) {
      const firstErr = res.errors[0];
      setStatusMessage(
        t("status.openFilesFailedCount", { count: res.errors.length, msg: firstErr.message }),
        true,
        7000
      );
    } else if (res.openedTabIds.length > 0) {
      setStatusMessage(t("status.filesOpened", { count: res.openedTabIds.length }));
    }
    if (state.searchOpen) {
      runSearch();
    }
  } catch (err) {
    setStatusMessage(t("status.openFilesFailed", { err }), true);
  }
}

async function handleOpenFiles() {
  try {
    const paths = await invoke("pick_open_files");
    if (paths && paths.length > 0) {
      await openFilePaths(paths);
    }
  } catch (err) {
    setStatusMessage(t("status.filePickerFailed", { err }), true);
  }
}

async function handleSelectTab(tabId) {
  if (tabId === state.workspace.activeTabId) return;
  await flushPendingEdit();
  try {
    const snapshot = await invoke("set_active_tab", { tabId });
    applyWorkspace(snapshot, { preserveEditorFocus: true });
    if (state.searchOpen && state.searchOptions.scope === "currentTab") {
      runSearch();
    }
  } catch (err) {
    setStatusMessage(t("status.switchTabFailed", { err }), true);
  }
}

function cancelRecoverySnapshot() {
  if (state.recoveryDebounceTimer) {
    clearTimeout(state.recoveryDebounceTimer);
    state.recoveryDebounceTimer = null;
  }
}

function scheduleRecoverySnapshot(delayMs = 5000) {
  cancelRecoverySnapshot();
  state.recoveryDebounceTimer = setTimeout(async () => {
    state.recoveryDebounceTimer = null;
    try {
      await invoke("save_recovery_snapshot");
    } catch (err) {
      console.warn("[leafmark] recovery snapshot failed:", err);
    }
  }, delayMs);
}

async function saveTabById(tabId, forceSaveAs = false, forceOverwrite = false) {
  await flushPendingEdit();
  const tabSummary = state.workspace.tabs.find((t) => t.id === tabId);
  if (!tabSummary) return false;

  try {
    if (!forceSaveAs && tabSummary.path) {
      const res = await invoke("save_tab", { tabId, forceOverwrite });
      state.externalChanges.delete(tabId);
      applyWorkspace(res.workspace);
      setStatusMessage(t("status.saved", { path: res.path }));
      scheduleRecoverySnapshot(300);
      return true;
    }

    const defaultName = tabSummary.title.endsWith(".md")
      ? tabSummary.title
      : `${tabSummary.title}.md`;
    const chosenPath = await invoke("pick_save_path", { defaultName });
    if (!chosenPath) {
      setStatusMessage(t("status.saveCanceled"));
      return false;
    }

    const res = await invoke("save_tab_as", { tabId, path: chosenPath });
    state.externalChanges.delete(tabId);
    applyWorkspace(res.workspace);
    setStatusMessage(t("status.savedAs", { path: res.path }));
    scheduleRecoverySnapshot(300);
    return true;
  } catch (err) {
    const msg = String(err);
    if (!forceSaveAs && !forceOverwrite && msg.includes("EXTERNAL_CONFLICT")) {
      checkExternalChanges({ force: true });
      const choice = await showModal({
        title: t("modal.conflictTitle"),
        body: t("modal.conflictBody", { title: tabSummary.title }),
        buttons: [
          { label: t("modal.cancel"), value: "cancel" },
          { label: t("modal.saveAs"), value: "save_as" },
          { label: t("external.reloadDiscard"), value: "reload" },
          { label: t("modal.overwrite"), value: "overwrite", variant: "danger" },
        ],
      });
      if (choice === "overwrite") {
        return saveTabById(tabId, false, true);
      }
      if (choice === "save_as") {
        return saveTabById(tabId, true);
      }
      if (choice === "reload") {
        await handleReloadTabFromDisk(tabId);
        return false;
      }
      setStatusMessage(t("status.overwriteCanceled"));
      return false;
    }
    setStatusMessage(t("status.saveFailed", { err: msg }), true, 7000);
    return false;
  }
}

// ---------- External File Change Detection (Issue #18) ----------

async function handleReloadTabFromDisk(tabId) {
  await flushPendingEdit();
  try {
    const snapshot = await invoke("reload_tab_from_disk", { tabId });
    state.externalChanges.delete(tabId);
    applyWorkspace(snapshot, { preserveEditorFocus: true });
    scheduleRecoverySnapshot(300);
    setStatusMessage(t("status.reloadedFromDisk"));
    if (state.searchOpen) {
      runSearch();
    }
  } catch (err) {
    setStatusMessage(t("status.reloadFailed", { err }), true, 7000);
  }
}

async function handleDismissExternalChange(tabId) {
  try {
    await invoke("dismiss_external_change", { tabId });
  } catch {
    // ignore IPC errors during dismiss
  }
  state.externalChanges.delete(tabId);
  renderExternalChangeBanner();
}

function renderExternalChangeBanner() {
  if (!dom.externalChangeBanner || !dom.externalChangeText || !dom.externalChangeActions) {
    return;
  }
  const active = state.workspace.activeTab;
  const change = active ? state.externalChanges.get(active.id) : null;
  if (!active || !change) {
    dom.externalChangeBanner.classList.add("hidden");
    dom.externalChangeText.textContent = "";
    dom.externalChangeActions.textContent = "";
    return;
  }

  const isDirty = Boolean(active.dirty);
  dom.externalChangeActions.textContent = "";

  if (change.status === "deleted") {
    dom.externalChangeText.textContent = t("external.deleted", { title: active.title });
    const resaveBtn = document.createElement("button");
    resaveBtn.type = "button";
    resaveBtn.className = "action-btn primary";
    resaveBtn.textContent = t("external.resave");
    resaveBtn.addEventListener("click", () => saveTabById(active.id, false, true));

    const ignoreBtn = document.createElement("button");
    ignoreBtn.type = "button";
    ignoreBtn.className = "action-btn";
    ignoreBtn.textContent = t("external.ignore");
    ignoreBtn.addEventListener("click", () => handleDismissExternalChange(active.id));

    dom.externalChangeActions.appendChild(resaveBtn);
    dom.externalChangeActions.appendChild(ignoreBtn);
  } else if (isDirty) {
    dom.externalChangeText.textContent = t("external.modifiedDirty", { title: active.title });
    const reloadBtn = document.createElement("button");
    reloadBtn.type = "button";
    reloadBtn.className = "action-btn danger";
    reloadBtn.textContent = t("external.reloadDiscard");
    reloadBtn.addEventListener("click", () => handleReloadTabFromDisk(active.id));

    const keepBtn = document.createElement("button");
    keepBtn.type = "button";
    keepBtn.className = "action-btn";
    keepBtn.textContent = t("external.keepLocal");
    keepBtn.addEventListener("click", () => handleDismissExternalChange(active.id));

    dom.externalChangeActions.appendChild(reloadBtn);
    dom.externalChangeActions.appendChild(keepBtn);
  } else {
    dom.externalChangeText.textContent = t("external.modified", { title: active.title });
    const reloadBtn = document.createElement("button");
    reloadBtn.type = "button";
    reloadBtn.className = "action-btn primary";
    reloadBtn.textContent = t("external.reload");
    reloadBtn.addEventListener("click", () => handleReloadTabFromDisk(active.id));

    const ignoreBtn = document.createElement("button");
    ignoreBtn.type = "button";
    ignoreBtn.className = "action-btn";
    ignoreBtn.textContent = t("external.ignore");
    ignoreBtn.addEventListener("click", () => handleDismissExternalChange(active.id));

    dom.externalChangeActions.appendChild(reloadBtn);
    dom.externalChangeActions.appendChild(ignoreBtn);
  }

  dom.externalChangeBanner.classList.remove("hidden");
}

async function checkExternalChanges({ force = false } = {}) {
  const now = Date.now();
  if (!force && now - state.lastExternalCheckAt < 800) {
    return;
  }
  state.lastExternalCheckAt = now;
  try {
    const changes = await invoke("check_external_changes");
    const nextMap = new Map();
    if (Array.isArray(changes)) {
      for (const item of changes) {
        nextMap.set(item.tabId, item);
      }
    }
    state.externalChanges = nextMap;
    renderExternalChangeBanner();
  } catch {
    // ignore transient background check errors
  }
}


async function handleSaveActive() {
  const active = state.workspace.activeTab;
  if (!active) return;
  if (active.readOnly) {
    setStatusMessage(t("largeFile.readOnlyNoSave"), true, 3500);
    return;
  }
  await saveTabById(active.id, false);
}

async function handleSaveAsActive() {
  const active = state.workspace.activeTab;
  if (!active) return;
  if (active.readOnly) {
    setStatusMessage(t("largeFile.readOnlyNoSaveAs"), true, 3500);
    return;
  }
  await saveTabById(active.id, true);
}

async function handleSaveAll() {
  await flushPendingEdit();
  try {
    const res = await invoke("save_all_tabs");
    for (const entry of res.saved || []) {
      state.externalChanges.delete(entry.tabId);
    }
    applyWorkspace(res.workspace);
    renderExternalChangeBanner();
    scheduleRecoverySnapshot(300);

    const conflictEntries = (res.failed || []).filter((f) =>
      String(f.error || "").includes("EXTERNAL_CONFLICT")
    );
    const sep = t("status.listSep");
    const parts = [];
    if (res.saved.length > 0) {
      parts.push(t("status.saveAllSaved", { count: res.saved.length }));
    }
    if (res.needsSaveAs.length > 0) {
      const names = res.needsSaveAs.map((tab) => tab.title).join(sep);
      parts.push(t("status.saveAllNeedsSaveAs", { count: res.needsSaveAs.length, names }));
    }
    if (conflictEntries.length > 0) {
      const names = conflictEntries.map((f) => f.title).join(sep);
      parts.push(t("status.saveAllConflicts", { count: conflictEntries.length, names }));
    }
    const otherFailedCount = (res.failed || []).length - conflictEntries.length;
    if (otherFailedCount > 0) {
      parts.push(t("status.saveAllOtherFailed", { count: otherFailedCount }));
    }

    if (parts.length === 0) {
      setStatusMessage(t("status.saveAllNone"));
    } else {
      setStatusMessage(parts.join(" · "), res.failed.length > 0, 7000);
    }

    if (conflictEntries.length > 0) {
      checkExternalChanges({ force: true });
      await showModal({
        title: t("modal.saveAllConflictTitle"),
        body: t("modal.saveAllConflictBody"),
        listItems: conflictEntries.map((f) => f.title),
        buttons: [{ label: t("modal.ok"), value: "ok", variant: "primary" }],
      });
    }

    // If there are untitled dirty tabs, switch to the first one and offer Save As
    if (res.needsSaveAs.length > 0) {
      const firstUntitled = res.needsSaveAs[0];
      await handleSelectTab(firstUntitled.tabId);
      const shouldSaveAs = await showModal({
        title: t("modal.untitledSaveAllTitle"),
        body: t("modal.untitledSaveAllBody"),
        listItems: res.needsSaveAs.map((tab) => tab.title),
        buttons: [
          { label: t("modal.cancel"), value: "cancel" },
          { label: t("modal.saveEach"), value: "save_each", variant: "primary" },
        ],
      });
      if (shouldSaveAs === "save_each") {
        for (const item of res.needsSaveAs) {
          await handleSelectTab(item.tabId);
          await saveTabById(item.tabId, true);
        }
      }
    }

    return res;
  } catch (err) {
    setStatusMessage(t("status.saveAllFailed", { err }), true, 7000);
    return null;
  }
}

async function handleCloseTab(tabId) {
  await flushPendingEdit();
  try {
    const res = await invoke("close_tab", { tabId, force: false });
    if (res.closed) {
      state.externalChanges.delete(tabId);
      applyWorkspace(res.workspace, { preserveEditorFocus: true });
      renderExternalChangeBanner();
      scheduleRecoverySnapshot(300);
      if (state.searchOpen) runSearch();
      return;
    }

    if (res.needsConfirmation) {
      const choice = await showModal({
        title: t("modal.closeDirtyTitle"),
        body: t("modal.closeDirtyBody", { title: res.tabTitle }),
        buttons: [
          { label: t("modal.cancel"), value: "cancel" },
          { label: t("modal.closeDiscard"), value: "discard", variant: "danger" },
          { label: t("modal.closeSave"), value: "save", variant: "primary" },
        ],
      });

      if (choice === "discard") {
        const forced = await invoke("close_tab", { tabId, force: true });
        state.externalChanges.delete(tabId);
        applyWorkspace(forced.workspace, { preserveEditorFocus: true });
        renderExternalChangeBanner();
        scheduleRecoverySnapshot(300);
        if (state.searchOpen) runSearch();
      } else if (choice === "save") {
        const ok = await saveTabById(tabId, false);
        if (ok) {
          const closed = await invoke("close_tab", { tabId, force: false });
          state.externalChanges.delete(tabId);
          applyWorkspace(closed.workspace, { preserveEditorFocus: true });
          renderExternalChangeBanner();
          scheduleRecoverySnapshot(300);
          if (state.searchOpen) runSearch();
        }
      }
    }
  } catch (err) {
    setStatusMessage(t("status.closeTabFailed", { err }), true);
  }
}


// ---------- Editor Events ----------

function handleEditorInput() {
  const active = state.workspace.activeTab;
  const activeId = state.workspace.activeTabId;
  if (activeId == null || active?.readOnly) return;

  const isLarge = Boolean(active?.isLargeFile);
  updateCursorAndCounts();

  if (state.editDebounceTimer) clearTimeout(state.editDebounceTimer);
  state.editDebounceTimer = setTimeout(async () => {
    state.editDebounceTimer = null;
    if (state.workspace.activeTabId !== activeId) return;
    try {
      await syncEditorContentNow(activeId, getEditorText());
    } catch (err) {
      setStatusMessage(t("status.updateFailed", { err }), true);
    }
  }, isLarge ? 500 : 80);

  if (!isLarge) {
    if (state.previewDebounceTimer) clearTimeout(state.previewDebounceTimer);
    state.previewDebounceTimer = setTimeout(() => {
      state.previewDebounceTimer = null;
      const text = getEditorText();
      refreshPreview(text);
      renderOutline(text);
    }, 120);
  }

  if (state.searchOpen && state.searchOptions.query) {
    if (state.searchDebounceTimer) clearTimeout(state.searchDebounceTimer);
    state.searchDebounceTimer = setTimeout(() => {
      state.searchDebounceTimer = null;
      runSearch();
    }, 250);
  }

  scheduleRecoverySnapshot(5000);
}



// ---------- Global Shortcuts & Tauri Events ----------

function setupShortcuts() {
  document.addEventListener("keydown", (e) => {
    const mod = e.ctrlKey || e.metaKey;
    const key = e.key.toLowerCase();
    const anyModalOpen =
      state.modalOpen ||
      state.gotoLineOpen ||
      state.exportModalOpen ||
      state.themeModalOpen ||
      state.displayModalOpen;

    if (
      anyModalOpen &&
      mod &&
      (key === "n" ||
        key === "o" ||
        key === "s" ||
        key === "p" ||
        key === "f" ||
        key === "h" ||
        key === "g" ||
        key === "w" ||
        key === "z" ||
        key === "y")
    ) {
      const tag = document.activeElement?.tagName;
      if ((key === "z" || key === "y") && (tag === "INPUT" || tag === "TEXTAREA")) {
        return;
      }
      e.preventDefault();
      return;
    }

    if (mod && !e.altKey && (e.key === "=" || e.key === "+" || e.code === "NumpadAdd")) {
      e.preventDefault();
      adjustZoom(10);
      return;
    }
    if (mod && !e.altKey && (e.key === "-" || e.code === "NumpadSubtract")) {
      e.preventDefault();
      adjustZoom(-10);
      return;
    }
    if (mod && !e.altKey && (e.key === "0" || e.code === "Numpad0")) {
      e.preventDefault();
      setZoomPercent(100, { immediate: true });
      return;
    }

    if (mod && !e.shiftKey && !e.altKey && key === "n") {
      e.preventDefault();
      handleNewTab();
    } else if (mod && !e.shiftKey && !e.altKey && key === "o") {
      e.preventDefault();
      handleOpenFiles();
    } else if (mod && !e.shiftKey && !e.altKey && key === "s") {
      e.preventDefault();
      handleSaveActive();
    } else if (mod && e.shiftKey && !e.altKey && key === "s") {
      e.preventDefault();
      handleSaveAsActive();
    } else if (mod && e.altKey && key === "s") {
      e.preventDefault();
      handleSaveAll();
    } else if (mod && !e.shiftKey && !e.altKey && key === "p") {
      e.preventDefault();
      handlePrintDocument();
    } else if (mod && !e.shiftKey && !e.altKey && key === "f") {
      e.preventDefault();
      openSearchPanel("currentTab", "search");
    } else if (mod && !e.shiftKey && !e.altKey && key === "h") {
      e.preventDefault();
      openSearchPanel(null, "replace");
    } else if (mod && e.shiftKey && !e.altKey && key === "f") {
      e.preventDefault();
      openSearchPanel("allOpenTabs", "search");
    } else if (mod && !e.shiftKey && !e.altKey && key === "g") {
      e.preventDefault();
      openGotoLineDialog();
    } else if (e.key === "F3" && !mod && !e.altKey && !anyModalOpen) {
      e.preventDefault();
      stepSearchMatch(e.shiftKey ? -1 : 1);
    } else if (mod && !e.shiftKey && !e.altKey && key === "w") {
      e.preventDefault();
      if (state.workspace.activeTabId != null) {
        handleCloseTab(state.workspace.activeTabId);
      }
    } else if (
      mod &&
      !e.altKey &&
      (key === "z" || (!e.shiftKey && key === "y")) &&
      !state.modalOpen &&
      !(getEditorView() && getEditorView().dom.contains(e.target)) &&
      e.target?.tagName !== "INPUT" &&
      e.target?.tagName !== "TEXTAREA"
    ) {
      e.preventDefault();
      if (key === "y" || e.shiftKey) {
        handleRedo();
      } else {
        handleUndo();
      }
    } else if (e.key === "Escape" && (state.activeMenu || state.recentMenuOpen || state.languageMenuOpen)) {
      e.preventDefault();
      closeMenubar();
    } else if (e.key === "Escape" && state.gotoLineOpen && !state.modalOpen) {
      e.preventDefault();
      closeGotoLineDialog();
    } else if (e.key === "Escape" && state.displayModalOpen && !state.modalOpen) {
      e.preventDefault();
      closeDisplayModal();
    } else if (e.key === "Escape" && state.exportModalOpen && !state.modalOpen) {
      e.preventDefault();
      closeExportModal();
    } else if (e.key === "Escape" && state.themeModalOpen && !state.modalOpen) {
      e.preventDefault();
      closeThemeModal();
    } else if (e.key === "Escape" && state.searchOpen && dom.modalBackdrop.classList.contains("hidden")) {
      e.preventDefault();
      closeSearchPanel();
    }
  });
}

async function setupTauriEvents() {
  // Drag & drop native files (Tauri v2 events)
  await listen("tauri://drag-enter", () => {
    dom.dropOverlay.classList.remove("hidden");
  });
  await listen("tauri://drag-leave", () => {
    dom.dropOverlay.classList.add("hidden");
  });
  await listen("tauri://drag-drop", async (event) => {
    dom.dropOverlay.classList.add("hidden");
    const paths = event?.payload?.paths;
    if (Array.isArray(paths) && paths.length > 0) {
      const imagePaths = paths.filter((p) => typeof p === "string" && IMAGE_EXT_RE.test(p));
      const otherPaths = paths.filter((p) => typeof p === "string" && !IMAGE_EXT_RE.test(p));
      if (otherPaths.length > 0) {
        await openFilePaths(otherPaths);
      }
      if (imagePaths.length > 0) {
        await handleDroppedImages(imagePaths);
      }
    }
  });

  // Single-instance secondary launch updates workspace live (Issue #17)
  await listen("leafmark://workspace-updated", async (event) => {
    if (!event?.payload) return;
    let snapshot = event.payload;
    if (state.editDebounceTimer || state.editFlushPromise) {
      await flushPendingEdit();
      try {
        snapshot = await invoke("get_workspace");
      } catch {
        // fall back to event payload if refresh fails
      }
    }
    const anyModalOpen =
      state.modalOpen ||
      state.gotoLineOpen ||
      state.exportModalOpen ||
      state.themeModalOpen ||
      state.displayModalOpen;
    applyWorkspace(snapshot, { preserveEditorFocus: !anyModalOpen });
    checkExternalChanges({ force: true });
  });

  // Window close interception when unsaved tabs exist
  await listen("leafmark://close-requested", async (event) => {
    if (state.closeRequestInFlight || state.modalOpen) return;
    state.closeRequestInFlight = true;

    try {
      flushDisplayPrefsSave();
      await flushPendingEdit();
      let dirtyTitles = Array.isArray(event?.payload) ? event.payload : [];
      try {
        const latest = await invoke("get_workspace");
        applyWorkspace(latest);
        dirtyTitles = latest.tabs.filter((t) => t.dirty).map((t) => t.title);
        if (dirtyTitles.length === 0) {
          cancelRecoverySnapshot();
          await invoke("confirm_close_window");
          return;
        }
      } catch {
        // Fall back to event payload titles if refresh fails
      }

      const choice = await showModal({
        title: t("modal.quitDirtyTitle"),
        body: t("modal.quitDirtyBody"),
        listItems: dirtyTitles,
        buttons: [
          { label: t("modal.cancel"), value: "cancel" },
          { label: t("modal.quitDiscard"), value: "discard", variant: "danger" },
          { label: t("modal.quitSaveAll"), value: "save_all", variant: "primary" },
        ],
      });

      if (choice === "discard") {
        cancelRecoverySnapshot();
        await invoke("confirm_close_window");
      } else if (choice === "save_all") {
        const report = await handleSaveAll();
        if (report && report.failed.length === 0) {
          const latest = await invoke("get_workspace");
          const remainingDirty = latest.tabs.filter((t) => t.dirty);
          if (remainingDirty.length === 0) {
            cancelRecoverySnapshot();
            await invoke("confirm_close_window");
          }
        }
      }
    } finally {
      state.closeRequestInFlight = false;
    }
  });
}


function bindUI() {
  bindMenubar();

  dom.btnNew.addEventListener("click", handleNewTab);
  dom.btnAddTab.addEventListener("click", handleNewTab);
  dom.btnEmptyNew.addEventListener("click", handleNewTab);

  dom.btnOpen.addEventListener("click", handleOpenFiles);
  dom.btnEmptyOpen.addEventListener("click", handleOpenFiles);

  dom.btnSave.addEventListener("click", handleSaveActive);
  dom.btnUndo.addEventListener("click", handleUndo);
  dom.btnRedo.addEventListener("click", handleRedo);

  dom.btnSearch.addEventListener("click", () => {
    if (state.searchOpen) {
      closeSearchPanel();
    } else {
      openSearchPanel();
    }
  });

  dom.btnOutline?.addEventListener("click", () => setOutlineOpen(!state.displayPrefs.outlineOpen));
  dom.btnCloseOutline?.addEventListener("click", () => setOutlineOpen(false));
  bindDisplayAndGotoEvents();
  const onZoomWheel = (e) => {
    if (!e.ctrlKey && !e.metaKey) return;
    e.preventDefault();
    adjustZoom(e.deltaY < 0 ? 10 : -10);
  };
  dom.editorPane.addEventListener("wheel", onZoomWheel, { passive: false });
  dom.previewPane.addEventListener("wheel", onZoomWheel, { passive: false });
  window.addEventListener("resize", requestEditorMeasure);
  window.addEventListener("focus", () => checkExternalChanges());

  bindExportEvents();
  bindThemeEvents();
  for (const btn of dom.modeButtons) {
    btn.addEventListener("click", () => setViewMode(btn.dataset.mode, { isUserAction: true }));
  }


  bindSearchEvents();
  // Prevent preview links from navigating the editor WebView away (left & middle click)
  const interceptPreviewLink = (e) => {
    const link = e.target.closest("a");
    if (link) {
      e.preventDefault();
      const href = link.getAttribute("href");
      if (href) {
        setStatusMessage(t("status.linkClicked", { href }));
      }
    }
  };
  dom.preview.addEventListener("click", interceptPreviewLink);
  dom.preview.addEventListener("auxclick", interceptPreviewLink);

  // Prevent default browser file drop navigation
  window.addEventListener("dragover", (e) => e.preventDefault());
  window.addEventListener("drop", (e) => e.preventDefault());
  window.addEventListener("beforeunload", () => {
    cancelRecoverySnapshot();
    flushDisplayPrefsSave();
  });
}

function wireModuleHooks() {
  initOutline({
    getEditorView,
    setViewMode,
    updateCursorAndCounts,
  });
  initThemes({
    closeDisplayModal,
    closeExportModal,
    focusEditor,
  });
  initExport({
    flushPendingEdit,
    closeDisplayModal,
    closeThemeModal,
    focusEditor,
  });
  initSearch({
    getEditorView,
    focusEditor,
    flushPendingEdit,
    applyWorkspace,
    updateCursorAndCounts,
    setViewMode,
    scheduleRecoverySnapshot,
  });
  initModals({
    getEditorView,
    focusEditor,
    getEditorText,
    requestEditorMeasure,
    reconfigureWordWrap,
    reconfigurePlaceholder,
    renderOutline,
    renderTabs,
    renderLargeFileBanner,
    renderExternalChangeBanner,
    renderSearchResults,
    renderInstalledThemes,
    updateToolbarForActiveTab,
    updateCursorAndCounts,
    applyWorkspace,
    flushPendingEdit,
    closeExportModal,
    closeThemeModal,
    populateExportStyleSelect,
    refreshPreview,
    syncPreviewToEditor,
    updateSearchDialogPosition,
    scheduleRecoverySnapshot,
  });
  initMenubar({
    openFilePaths,
    handleNewTab,
    handleOpenFiles,
    handleSaveActive,
    handleSaveAsActive,
    handleSaveAll,
    openExportModal,
    handlePrintDocument,
    handleCloseTab,
    handleUndo,
    handleRedo,
    openSearchPanel,
    openGotoLineDialog,
    applyMarkdownFormat,
    setViewMode,
    setOutlineOpen,
    setShowToolbar,
    setWordWrap,
    setScrollSync,
    adjustZoom,
    setZoomPercent,
    openDisplayModal,
    openThemeModal,
    applyTheme,
    applyLeafmarkTheme,
    setAppLanguage,
    updateLanguageMenuChecks,
  });
  configureEditor({
    applySplitRatio,
    handleEditorInput,
    handleUndo,
    handleRedo,
    syncEditorContentNow,
  });
}

async function bootstrap() {
  wireModuleHooks();
  state.displayPrefs = loadDisplayPrefs();
  setLanguage(normalizeLanguage(state.displayPrefs.language));
  initEditor();
  bindUI();
  applyDisplayPrefs({ persist: false, forceI18n: true });
  setupScrollSync();
  setupSplitter();
  setupSearchDialogDrag();
  setupShortcuts();
  await initTheme();
  await syncDisplayPrefsFromBackend();
  await setupTauriEvents();

  try {
    const snapshot = await invoke("get_workspace");
    applyWorkspace(snapshot, { preserveEditorFocus: true });
    const recovered = await invoke("consume_recovered_count");
    if (recovered > 0) {
      setStatusMessage(t("status.recoveredDrafts", { count: recovered }), false, 7000);
    }
  } catch (err) {
    setStatusMessage(t("status.initFailed", { err }), true, 0);
  }
}

bootstrap();
