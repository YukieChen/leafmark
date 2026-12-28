// leafmark — Pure Vanilla ES Modules Frontend (Zero node_modules)
// All document state, atomic saves, search/replace, and Markdown sanitization live in Rust.

import { t, setLanguage, normalizeLanguage } from "./i18n.js";
import { createRecoveryScheduler } from "./modules/recovery-scheduler.js";
import {
  initFolder, restoreFolder, renderFolder, highlightFolderFile, pickFolder, setFolderVisible,
} from "./modules/folder.js";
import { handleQuickKey, openQuickOpen, renderMatches } from "./modules/quick-panel.js";
import {
  tauriApi,
  state,
  invalidateMarkdownPreview,
  editBuffer,
  dom,
  invoke,
  listen,
  IMAGE_EXT_RE,
  setMenuItemChecked,
  setStatusMessage,
  formatBytes,
} from "./modules/state.js";
import {
  initOutline,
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
  isMarkdownFilePath,
  isHtmlFilePath,
  isPreviewableFilePath,
  getEditorView,
  getEditorText,
  getEditorHistoryState,
  undoEditor,
  redoEditor,
  focusEditor,
  requestEditorMeasure,
  switchEditorTab,
  deleteEditorTabState,
  applyEditorPerformanceMode,
  handleDroppedImages,
  updateCursorAndCounts,
  setupScrollSync,
  resetPreviewScroll,
  replaceMarkdownPreview,
  loadHtmlPreview,
  clearHtmlPreview,
  syncPreviewToEditor,
  reconfigureWordWrap,
  reconfigureSpellcheck,
  reconfigurePlaceholder,
  setupSplitter,
  applyMarkdownFormat,
} from "./modules/editor.js";
import { didChangeDirectory, hasRelativeLocalImage } from "./modules/save-as-hint.js";
import {
  initSearch,
  onActiveTabChanged,
  updateFolderScope,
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
  setSpellcheck,
  setScrollSync,
  applyOutlineVisibility,
  setOutlineOpen,
  setShowToolbar,
  setZoomPercent,
  adjustZoom,
  openDisplayModal,
  closeDisplayModal,
  openAboutModal,
  closeAboutModal,
  showModal,
  openGotoLineDialog,
  closeGotoLineDialog,
  bindDisplayAndGotoEvents,
} from "./modules/modals.js";
import {
  initExport,
  setMermaidExportMode,
  populateExportStyleSelect,
  openExportModal,
  closeExportModal,
  suspendExportDraft,
  applyLockedExportFormat,
  handlePrintDocument,
  bindExportEvents,
} from "./modules/export.js";
import { enhancePreview } from "./modules/preview-enhance.js";

async function enhanceCurrentPreview() {
  // A newer request can reuse this DOM while math or diagrams are still loading.
  const mounted = state.markdownPreview;
  const attempt = { status: "pending" };
  if (mounted) mounted.enhancement = attempt;
  const first = dom.preview.firstChild;
  const isMounted = () => dom.preview.firstChild === first &&
    state.markdownPreview === mounted && (!mounted || mounted.enhancement === attempt);
  try {
    const result = await enhancePreview(dom.preview, {
      isDark: state.theme === "dark",
      renderToken: isMounted,
    });
    if (isMounted()) attempt.status = result?.failed ? "failed" : "success";
  } catch (err) {
    if (!isMounted()) return;
    attempt.status = "failed";
    setStatusMessage(t("status.renderFailed", { err }), true);
  }
}

function clearMarkdownPreview() {
  state.markdownPreview = null;
  replaceMarkdownPreview("");
}

function syncRenderedPreview(seq) {
  if (seq === state.renderSeq && state.displayPrefs.scrollSync && state.viewMode === "split") {
    syncPreviewToEditor({ respectPreviewScroll: true });
  }
}

function mountMarkdownPreview(tabId, html, seq) {
  // Compare Rust's sanitized output, not the DOM modified by KaTeX/Mermaid.
  const mounted = state.markdownPreview;
  if (mounted && !mounted.stale && mounted.tabId === tabId && mounted.html === html && dom.preview.firstChild) {
    mounted.seq = seq;
    if (mounted.enhancement.status === "failed") enhanceCurrentPreview();
    return;
  }
  replaceMarkdownPreview(html);
  const preview = { tabId, html, seq, stale: false };
  state.markdownPreview = preview;
  enhanceCurrentPreview();
  // Reused images keep a single listener tied to the latest matching render.
  for (const img of dom.preview.querySelectorAll("img")) {
    if (!img.complete) {
      img.addEventListener("load", () => {
        if (state.markdownPreview !== preview) return;
        syncRenderedPreview(preview.seq);
      }, { once: true });
    }
  }
}

function isActiveTabPreviewable() {
  return isPreviewableFilePath(state.workspace.activeTab?.path);
}

async function refreshPreview(source) {
  const seq = ++state.renderSeq;
  const active = state.workspace.activeTab;
  const tabId = state.workspace.activeTabId;
  const isHtml = isHtmlFilePath(active?.path);
  if (!isHtml) clearHtmlPreview();
  if (!active || active.readOnly || !isActiveTabPreviewable()) {
    clearMarkdownPreview();
    renderOutline([]);
    return;
  }
  try {
    if (isHtml) {
      clearMarkdownPreview();
      dom.preview.classList.add("hidden");
      dom.previewPane.classList.add("showing-html");
      dom.htmlPreviewFrame.classList.remove("hidden");
      const result = await invoke("render_html_preview", { html: source, tabId });
      if (seq !== state.renderSeq) return;
      loadHtmlPreview(result.html, seq, onZoomWheel);
      renderOutline(result.outline);
      return;
    }
    const result = await invoke("render_markdown", { markdown: source, tabId });
    if (seq === state.renderSeq) {
      const html = typeof result === "string" ? result : (result?.html ?? "");
      const outline = Array.isArray(result?.outline) ? result.outline : [];
      mountMarkdownPreview(tabId, html, seq);
      renderOutline(outline);
      if (state.displayPrefs.scrollSync && state.viewMode === "split") {
        requestAnimationFrame(() => syncRenderedPreview(seq));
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

const TAB_MIME = "application/x-leafmark-tab";

function clearTabDrag() {
  for (const el of dom.tabList.children) {
    el.classList.remove("dragging", "insert-left", "insert-right");
  }
}

function afterMidpoint(item, x) {
  const rect = item.getBoundingClientRect();
  return x >= rect.left + rect.width / 2;
}

async function dropTab(item, x, transfer) {
  if (!transfer.types.includes(TAB_MIME)) return;
  clearTabDrag();
  const tabId = Number(transfer.getData(TAB_MIME));
  const { tabs } = state.workspace;
  const from = tabs.findIndex((tab) => tab.id === tabId);
  const target = tabs.findIndex((tab) => tab.id === Number(item.dataset.tabId));
  if (from < 0 || target < 0) return;
  const gap = target + Number(afterMidpoint(item, x));
  const toIndex = gap > from ? gap - 1 : gap;
  if (toIndex === from) return;
  if (!(await flushPendingEdit())) return;
  try {
    const seq = ++workspaceMutationSeq;
    const snapshot = await invoke("reorder_tabs", { tabId, toIndex });
    if (!applyWorkspace(snapshot, { seq })) return;
    if (state.searchOpen) runSearch();
  } catch (err) {
    setStatusMessage(t("status.reorderFailed", { err }), true);
  }
}

function markTabGap(item, x) {
  const right = afterMidpoint(item, x);
  item.classList.toggle("insert-left", !right);
  item.classList.toggle("insert-right", right);
}

function bindTabDrag(item) {
  item.draggable = true;
  item.addEventListener("dragstart", (e) => {
    e.dataTransfer.setData(TAB_MIME, item.dataset.tabId);
    e.dataTransfer.effectAllowed = "move";
    item.classList.add("dragging");
  });
  item.addEventListener("dragover", (e) => {
    if (!e.dataTransfer.types.includes(TAB_MIME)) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "move";
    markTabGap(item, e.clientX);
  });
  item.addEventListener("dragleave", (e) => {
    if (e.dataTransfer.types.includes(TAB_MIME) && !item.contains(e.relatedTarget)) {
      item.classList.remove("insert-left", "insert-right");
    }
  });
  item.addEventListener("drop", (e) => {
    if (!e.dataTransfer.types.includes(TAB_MIME)) return;
    e.preventDefault();
    dropTab(item, e.clientX, e.dataTransfer);
  });
  item.addEventListener("dragend", clearTabDrag);

  // Wry replaces WebView2's native drop target to receive external files.
  // Keep internal drags in the page without disabling Tauri's file drops.
  if (!tauriApi || !navigator.userAgent.includes("Windows")) return;
  let startX;
  let transfer;
  let target;
  item.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 || e.target.closest("button")) return;
    e.preventDefault();
    startX = e.clientX;
    item.setPointerCapture(e.pointerId);
  });
  item.addEventListener("pointermove", (e) => {
    if (!item.hasPointerCapture(e.pointerId)) return;
    if (!transfer) {
      if (Math.abs(e.clientX - startX) < 5) return;
      transfer = new DataTransfer();
      transfer.setData(TAB_MIME, item.dataset.tabId);
      item.classList.add("dragging");
    }
    target?.classList.remove("insert-left", "insert-right");
    target = document.elementFromPoint(e.clientX, e.clientY)?.closest(".tab-item");
    if (target) markTabGap(target, e.clientX);
  });
  item.addEventListener("pointerup", (e) => {
    if (!transfer || !item.hasPointerCapture(e.pointerId)) return;
    item.addEventListener("click", (event) => event.stopImmediatePropagation(),
      { capture: true, once: true });
    if (target) dropTab(target, e.clientX, transfer);
  });
  item.addEventListener("lostpointercapture", () => {
    transfer = target = null;
    clearTabDrag();
  });
}

function closeTabMenu() {
  state.contextTabId = null;
  dom.tabContextMenu.classList.add("hidden");
}

function openTabMenu(e, tab) {
  e.preventDefault();
  closeMenubar();
  state.contextTabId = tab.id;
  const menu = dom.tabContextMenu;
  const { tabs } = state.workspace;
  menu.querySelector('[data-action="others"]').disabled = tabs.length === 1;
  menu.querySelector('[data-action="right"]').disabled = tabs.at(-1).id === tab.id;
  menu.querySelector('[data-action="copy"]').disabled = !tab.path;
  menu.querySelector('[data-action="reveal"]').disabled = !tab.path;
  menu.classList.remove("hidden");
  menu.style.left = `${Math.max(4, Math.min(e.clientX, innerWidth - menu.offsetWidth - 4))}px`;
  menu.style.top = `${Math.max(4, Math.min(e.clientY, innerHeight - menu.offsetHeight - 4))}px`;
  menu.querySelector("button").focus({ preventScroll: true });
}

let batchClosingTabs = false;

function bindTabMenu() {
  const menu = dom.tabContextMenu;
  menu.addEventListener("click", async (e) => {
    const button = e.target.closest("button:enabled");
    if (!button) return;
    const { tabs } = state.workspace;
    const index = tabs.findIndex((tab) => tab.id === state.contextTabId);
    closeTabMenu();
    if (index < 0) return;
    const { id, path } = tabs[index];
    const action = button.dataset.action;
    switch (action) {
      case "close":
        await handleCloseTab(id);
        break;
      case "others":
      case "right": {
        if (batchClosingTabs) return;
        const targets = action === "others" ? tabs.filter((tab) => tab.id !== id) : tabs.slice(index + 1);
        batchClosingTabs = true;
        try {
          if (!(await flushPendingEdit())) return;
          for (const tab of targets) {
            if (!(await handleCloseTab(tab.id, { skipFocus: true }))) break;
          }
        } finally {
          batchClosingTabs = false;
          focusEditor();
        }
        break;
      }
      case "copy":
        if (!path) return;
        try {
          await navigator.clipboard.writeText(path);
          setStatusMessage(t("status.pathCopied"));
        } catch (err) {
          setStatusMessage(t("status.copyPathFailed", { err }), true);
        }
        break;
      case "reveal":
        try {
          await invoke("reveal_tab_in_file_manager", { tabId: id });
        } catch (err) {
          setStatusMessage(t("status.revealFailed", { err }), true);
        }
        break;
    }
  });
  document.addEventListener("pointerdown", (e) => {
    if (state.contextTabId != null && !menu.contains(e.target)) closeTabMenu();
  }, true);
  window.addEventListener("blur", closeTabMenu);
  window.addEventListener("resize", closeTabMenu);
  menu.addEventListener("keydown", (e) => {
    if (e.ctrlKey || e.metaKey || e.key === "F3" || e.key === "F11") {
      closeTabMenu();
      return;
    }
    e.stopPropagation();
    if (e.key === "Escape" || e.key === "Tab") {
      e.preventDefault();
      closeTabMenu();
      focusEditor();
    } else if (e.key === "ArrowUp" || e.key === "ArrowDown") {
      e.preventDefault();
      const buttons = [...menu.querySelectorAll("button:enabled")];
      const next = buttons.indexOf(document.activeElement) + (e.key === "ArrowUp" ? -1 : 1);
      buttons[(next + buttons.length) % buttons.length].focus();
    }
  });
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
    bindTabDrag(item);
    item.addEventListener("contextmenu", (e) => openTabMenu(e, tab));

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
      return handleCloseTab(tab.id);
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
  const { canUndo, canRedo } = isReadOnly ? { canUndo: false, canRedo: false } : getEditorHistoryState();
  const undoDisabled = isReadOnly || !canUndo;
  const redoDisabled = isReadOnly || !canRedo;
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
  const markdown = isMarkdownFilePath(active?.path);
  for (const el of [dom.miFmtBold, dom.miFmtItalic, dom.miFmtCode, dom.miFmtLink,
    dom.miExportHtml, dom.miExportPdf, dom.miExportDocx, dom.miPrint]) {
    if (el) {
      el.disabled = !markdown || isReadOnly;
      el.title = isReadOnly ? roTitle : "";
    }
  }
  const previewable = isPreviewableFilePath(active?.path);
  applyOutlineVisibility(previewable);
  for (const btn of dom.modeButtons) {
    btn.disabled = !previewable || (isReadOnly && btn.dataset.mode !== "edit");
    if (btn.dataset.mode === "split" || btn.dataset.mode === "preview") {
      btn.title = isReadOnly
        ? roTitle
        : btn.dataset.mode === "split"
          ? t("toolbar.modeSplitTitle")
          : t("toolbar.modePreviewTitle");
    }
  }
  for (const item of dom.miModeButtons) {
    item.disabled = !previewable || (isReadOnly && item.dataset.mode !== "edit");
    if (item.dataset.mode === "split" || item.dataset.mode === "preview") {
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
    const workspaceSeq = ++workspaceMutationSeq;
    const snapshot = await invoke("load_tab_chunk", {
      tabId,
      chunkIndex: clamped,
    });
    if (seq !== state.chunkLoadSeq || state.workspace.activeTabId !== tabId) return;
    if (!applyWorkspace(snapshot, { seq: workspaceSeq, preserveEditorFocus: true, resetScroll: true, resetHistory: true })) return;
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
  refreshBtn.disabled = !isPreviewableFilePath(active.path);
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

const hasPendingEdit = editBuffer.hasAnyPending;
const tabRevisions = new Map();
let workspaceMutationSeq = 0;
let appliedWorkspaceSeq = 0;
let appliedWorkspaceStateVersion = -Infinity;

function isStaleWorkspace(snapshot, seq) {
  return Number.isFinite(snapshot.stateVersion)
    ? snapshot.stateVersion < appliedWorkspaceStateVersion
    : seq < appliedWorkspaceSeq;
}

function rememberRevision(tabId, revision) {
  if (typeof revision === "number") {
    tabRevisions.set(tabId, Math.max(tabRevisions.get(tabId) ?? -1, revision));
  }
}

function decideWorkspace(snapshot, { seq, resetHistory, resetScroll }) {
  if (isStaleWorkspace(snapshot, seq)) return "ignore";
  const next = snapshot.activeTab;
  if (!next) return "empty";
  const same = state.workspace.activeTabId === next.id;
  if (!same && editBuffer.getPendingContent(next.id) !== undefined) return "restorePending";
  if (next.revision < (tabRevisions.get(next.id) ?? -1)) {
    return same ? "keepLocal" : "tabsOnly";
  }
  // History and scroll resets are requests, never permission to overwrite input.
  if (same && editBuffer.hasPendingForTab(next.id)) return "keepLocal";
  if (!same || resetHistory || resetScroll || getEditorText() !== next.content) return "replace";
  return "metadata";
}

export function applyWorkspace(
  snapshot,
  { seq = ++workspaceMutationSeq, preserveEditorFocus = false, resetScroll = false, resetHistory = false } = {}
) {
  const decision = decideWorkspace(snapshot, { seq, resetHistory, resetScroll });
  if (decision === "ignore") return false;
  if (Number.isFinite(snapshot.stateVersion)) appliedWorkspaceStateVersion = snapshot.stateVersion;
  appliedWorkspaceSeq = Math.max(appliedWorkspaceSeq, seq);
  const prevActiveId = state.workspace.activeTabId;
  const prevActive = state.workspace.activeTab;
  const nextActive = snapshot.activeTab;
  const sameActiveTab = nextActive && prevActiveId === nextActive.id;
  const pathChanged = sameActiveTab && prevActive.path !== nextActive.path;
  if (nextActive) rememberRevision(nextActive.id, nextActive.revision);
  const keepLocalEdit = decision === "keepLocal";
  const restorePending = decision === "restorePending";
  // Save As can change metadata while typing. Keep acknowledged text for the close check.
  let active = nextActive;
  if (keepLocalEdit) {
    active = { ...nextActive, content: prevActive.content, dirty: prevActive.dirty, revision: prevActive.revision,
      isLargeFile: prevActive.isLargeFile, fileSizeBytes: prevActive.fileSizeBytes };
  } else if (restorePending) {
    active = { ...nextActive, content: editBuffer.getPendingContent(nextActive.id), dirty: true,
      revision: tabRevisions.get(nextActive.id) };
  }
  const previous = new Map(state.workspace.tabs.map(tab => [tab.id, tab]));
  const tabs = snapshot.tabs.map(tab => {
    const known = previous.get(tab.id);
    previous.delete(tab.id);
    rememberRevision(tab.id, tab.revision);
    if ((keepLocalEdit || restorePending) && tab.id === active.id) {
      return { ...tab, dirty: active.dirty, revision: active.revision, isLargeFile: active.isLargeFile };
    }
    if (known && (known.revision > tab.revision || (decision === "tabsOnly" && tab.id === prevActiveId))) return known;
    return tab;
  });
  // Only removed tabs remain. Live editor input is handed off separately below.
  for (const id of previous.keys()) editBuffer.clearTab(id);

  if (decision === "tabsOnly") {
    state.workspace.tabs = tabs;
    renderTabs();
    return false;
  }

  const tabChanged = !sameActiveTab;
  if (tabChanged && prevActive && editBuffer.hasInput()) {
    const unsyncedText = getEditorText();
    const unsyncedTabId = prevActive.id;
    editBuffer.cancelDebounce();
    const stillOpen = snapshot.tabs.some(tab => tab.id === unsyncedTabId);
    if (stillOpen || unsyncedText.length > 0) {
      void syncEditorContentNow(stillOpen ? unsyncedTabId : null, unsyncedText);
    }
  }

  state.workspace = { ...snapshot, activeTab: active, tabs };
  if (prevActiveId !== snapshot.activeTabId) onActiveTabChanged();
  highlightFolderFile();
  if (dom.quickOpen.open) renderMatches();
  renderTabs();
  updateWindowTitle();

  if (decision === "empty") {
    state.renderSeq++;
    clearHtmlPreview();
    editBuffer.resetForTab();
    dom.emptyState.classList.remove("hidden");
    switchEditorTab(null, "", { resetState: true, resetScroll: true });
    updateToolbarForActiveTab(null);
    clearMarkdownPreview();
    dom.statusPath.textContent = t("status.noOpenDoc");
    dom.statusPath.title = "";
    dom.statusEol.textContent = "-";
    dom.statusReadonly?.classList.add("hidden");
    dom.statusFileSize?.classList.add("hidden");
    updateCursorAndCounts();
    renderOutline([]);
    renderLargeFileBanner(null);
    state.externalChanges.clear();
    dismissedExternalVersions.clear();
    renderExternalChangeBanner();
    return true;
  }

  dom.emptyState.classList.add("hidden");

  if (tabChanged || pathChanged) {
    invalidateMarkdownPreview();
    clearHtmlPreview();
    if (!isActiveTabPreviewable() || active.readOnly || active.isLargeFile) {
      if (state.viewMode !== "edit") {
        setViewMode("edit", { isUserAction: false });
      }
    } else if (state.viewMode !== state.preferredViewMode) {
      setViewMode(state.preferredViewMode, { isUserAction: false });
    }
  }

  const updateEditor = decision === "replace" || restorePending;
  if ((updateEditor || pathChanged) && state.previewDebounceTimer) {
    clearTimeout(state.previewDebounceTimer);
    state.previewDebounceTimer = null;
  }
  if (updateEditor) {
    editBuffer.resetForTab();
    switchEditorTab(active.id, active.content, {
      path: active.path,
      readOnly: active.readOnly,
      isLargeFile: active.isLargeFile,
      resetState: resetHistory,
      resetScroll,
    });
    if (tabChanged || resetScroll || resetHistory) {
      resetPreviewScroll();
    }
  } else {
    applyEditorPerformanceMode(active);
  }
  updateToolbarForActiveTab(active);

  dom.statusPath.textContent = active.path || t("status.unsavedSuffix", { title: active.title });
  dom.statusPath.title = active.path || active.title;
  dom.statusEol.textContent = active.lineEnding || "LF";
  if (dom.statusReadonly) {
    dom.statusReadonly.classList.toggle("hidden", !active.readOnly);
  }
  renderActivePreview(active, keepLocalEdit);
  renderExternalChangeBanner();

  if (keepLocalEdit) return false;
  if (preserveEditorFocus) {
    focusEditor();
  }
  return true;
}

function renderActivePreview(active, useEditorText) {
  if (dom.statusFileSize) {
    const showSize = Boolean(active.readOnly || active.isLargeFile);
    dom.statusFileSize.classList.toggle("hidden", !showSize);
    if (showSize) {
      dom.statusFileSize.textContent = formatBytes(active.fileSizeBytes || active.content.length);
    }
  }

  updateCursorAndCounts();
  if (isActiveTabPreviewable() && (active.readOnly || active.isLargeFile)) {
    state.renderSeq++;
    clearHtmlPreview();
    clearMarkdownPreview();
    state.outlineHeadings = [];
    state.activeOutlineLine = -1;
    if (dom.outlineList) {
      dom.outlineList.textContent = "";
      const empty = document.createElement("div");
      empty.className = "outline-empty";
      empty.textContent = t("outline.paused");
      dom.outlineList.appendChild(empty);
    }
  } else {
    refreshPreview(useEditorText ? getEditorText() : active.content);
  }
  renderLargeFileBanner(active);
}

function syncLocalTabMeta(res, content, promise) {
  const { tabId, dirty, revision, contentLen } = res;
  const summary = state.workspace.tabs.find((t) => t.id === tabId);
  if (!summary || revision < (tabRevisions.get(tabId) ?? -1)) return;
  rememberRevision(tabId, revision);
  if (!editBuffer.isLatestFlush(tabId, promise)) return;
  const active = state.workspace.activeTab;
  const meta = { dirty, revision };
  if (res.isLargeFile !== undefined) meta.isLargeFile = Boolean(res.isLargeFile);
  if (contentLen !== undefined) meta.fileSizeBytes = contentLen;
  const modeChanged = active?.id === tabId && meta.isLargeFile !== undefined &&
    Boolean(active.isLargeFile) !== meta.isLargeFile;
  const dirtyChanged = summary.dirty !== dirty || (active?.id === tabId && active.dirty !== dirty);
  Object.assign(summary, meta);
  if (active?.id === tabId) {
    Object.assign(active, meta, { content });
    if (modeChanged) {
      clearTimeout(state.previewDebounceTimer);
      state.previewDebounceTimer = null;
      state.renderSeq++;
      applyEditorPerformanceMode(active);
      if (isActiveTabPreviewable()) {
        setViewMode(active.isLargeFile ? "edit" : state.preferredViewMode);
      }
      renderActivePreview(active, true);
    }
  }
  if (dirtyChanged) {
    renderTabs();
    updateWindowTitle();
    renderExternalChangeBanner();
  }
  updateUndoRedoButtons();
}

function syncEditorContentNow(targetId, content) {
  const token = editBuffer.captureToken(targetId);
  // Opening a file can replace the only blank draft while the user is typing.
  const recoverySeq = targetId === null ? ++workspaceMutationSeq : null;
  const prev = editBuffer.inFlight || Promise.resolve();
  let tabId = targetId;
  const p = prev
    .then(async () => {
      if (tabId === null) {
        const draft = await invoke("new_tab");
        tabId = draft.activeTabId;
        editBuffer.bindTab(tabId, p, content);
        applyWorkspace(draft, { seq: recoverySeq, preserveEditorFocus: true });
      }
      const res = await invoke("update_tab_content", { tabId, content });
      if (res === false) return false;
      editBuffer.acknowledge(token);
      syncLocalTabMeta(res, content, p);
      return true;
    })
    .catch(err => {
      setStatusMessage(t("status.syncFailed", { err }), true);
      return false;
    });
  return editBuffer.trackFlush(targetId, p, content);
}

async function flushPendingEdit({ until = null, retryFailed = true } = {}) {
  try {
    while (true) {
      const barrier = editBuffer.captureFlushBarrier();
      if (barrier) {
        if (await barrier === false) return false;
        continue;
      }
      const writes = new Map(retryFailed ? editBuffer.getFailedTabs() : []);
      const activeId = state.workspace.activeTabId;
      if (editBuffer.needsFlush(until)) {
        if (activeId == null) return false;
        editBuffer.cancelDebounce();
        writes.set(activeId, getEditorText());
      } else if (editBuffer.hasInput()) {
        // A bounded flush must not acknowledge newer input with a failed copy.
        writes.delete(activeId);
      }
      if (!writes.size) return true;
      // Queue the entire batch before yielding; each write still chains onto tail.
      const results = await Promise.all(Array.from(writes, ([id, content]) => syncEditorContentNow(id, content)));
      if (results.includes(false)) return false;
    }
  } catch (err) {
    setStatusMessage(t("status.syncFailed", { err }), true);
    return false;
  }
}

function handleUndo() {
  const active = state.workspace.activeTab;
  if (!active) return;
  if (active.readOnly) {
    setStatusMessage(t("largeFile.readOnlyTip"), true, 3000);
    return;
  }
  undoEditor();
}

function handleRedo() {
  const active = state.workspace.activeTab;
  if (!active) return;
  if (active.readOnly) {
    setStatusMessage(t("largeFile.readOnlyTip"), true, 3000);
    return;
  }
  redoEditor();
}

// ---------- Workspace Actions ----------

export async function handleNewTab() {
  if (!(await flushPendingEdit())) return;
  try {
    const seq = ++workspaceMutationSeq;
    const snapshot = await invoke("new_tab");
    if (!applyWorkspace(snapshot, { seq, preserveEditorFocus: true })) return;
    setStatusMessage(t("status.newTabCreated"));
    if (state.searchOpen) {
      runSearch();
    }
  } catch (err) {
    setStatusMessage(t("status.newTabFailed", { err }), true);
  }
}

export async function openFilePaths(paths) {
  const aborted = { openedCount: 0, failedCount: paths?.length ?? 0, activeTabId: null };
  if (!paths?.length || !(await flushPendingEdit())) return aborted;
  try {
    const seq = ++workspaceMutationSeq;
    const res = await invoke("open_files", { paths });
    const applied = applyWorkspace(res.workspace, { seq, preserveEditorFocus: true });
    if (res.errors.length > 0) {
      const firstErr = res.errors[0];
      setStatusMessage(
        t("status.openFilesFailedCount", { count: res.errors.length, msg: firstErr.message }),
        true,
        7000
      );
    } else if (applied && res.openedTabIds.length > 0) {
      setStatusMessage(t("status.filesOpened", { count: res.openedTabIds.length }));
    }
    if (!applied) return aborted;
    if (state.searchOpen) {
      runSearch();
    }
    const { activeTabId } = res.workspace;
    return {
      openedCount: res.openedTabIds.length,
      failedCount: res.errors.length,
      activeTabId: res.openedTabIds.includes(activeTabId) ? activeTabId : null,
    };
  } catch (err) {
    setStatusMessage(t("status.openFilesFailed", { err }), true);
    return aborted;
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

async function handleSelectTab(tabId, { fromSearch = false } = {}) {
  if (tabId === state.workspace.activeTabId) return true;
  // Navigation must still reach a failed tab so restorePending can recover its text.
  if (!(await flushPendingEdit({ retryFailed: false }))) return false;
  try {
    const seq = ++workspaceMutationSeq;
    const snapshot = await invoke("set_active_tab", { tabId });
    if (isStaleWorkspace(snapshot, seq)) return false;
    // The old editor is still live until applyWorkspace switches it.
    if (hasPendingEdit() && !(await flushPendingEdit({ retryFailed: false }))) return false;
    if (!applyWorkspace(snapshot, { seq, preserveEditorFocus: !fromSearch })) return false;
    if (!fromSearch && state.searchOpen && state.searchOptions.scope === "currentTab") {
      runSearch();
    }
    return true;
  } catch (err) {
    setStatusMessage(t("status.switchTabFailed", { err }), true);
    return false;
  }
}

let lastSkippedCount = 0;
const recovery = state.recoveryScheduler ??= createRecoveryScheduler({
  needed: () => hasPendingEdit() || state.workspace.tabs.some(tab => tab.dirty),
  hasPending: hasPendingEdit,
  flush: () => flushPendingEdit({ until: editBuffer.captureToken() }),
  write: () => invoke("save_recovery_snapshot"),
  onSuccess(res) {
    if (res?.skippedCount > 0 && res.skippedCount !== lastSkippedCount) {
      setStatusMessage(t("status.recoverySkipped", { count: res.skippedCount }), false);
    }
    lastSkippedCount = res?.skippedCount ?? 0;
  },
  onError(err) {
    console.warn("[leafmark] recovery snapshot failed:", err);
    setStatusMessage(t("status.saveFailed", { err: `recovery.json: ${err}` }), true, 7000);
  },
});
const { schedule: scheduleRecoverySnapshot, cancel: cancelRecoverySnapshot } = recovery;

async function saveTabById(tabId, forceSaveAs = false, forceOverwrite = false, allowRecreateDeleted = false) {
  if (!(await flushPendingEdit())) return false;
  const tabSummary = state.workspace.tabs.find((t) => t.id === tabId);
  if (!tabSummary) return false;

  try {
    if (!forceSaveAs && tabSummary.path) {
      const seq = ++workspaceMutationSeq;
      const res = await invoke("save_tab", { tabId, forceOverwrite, allowRecreateDeleted });
      clearExternalChange(tabId);
      applyWorkspace(res.workspace, { seq });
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

    if (!(await flushPendingEdit())) return false;
    const prevPath = tabSummary.path;
    const seq = ++workspaceMutationSeq;
    const res = await invoke("save_tab_as", { tabId, path: chosenPath });
    clearExternalChange(tabId);
    applyWorkspace(res.workspace, { seq });
    const savedTab = res.workspace.activeTab;
    if (didChangeDirectory(prevPath, res.path) && savedTab?.id === tabId && hasRelativeLocalImage(savedTab.content)) {
      setStatusMessage(t("status.saveAsRelativeAssetsHint"), false);
    } else {
      setStatusMessage(t("status.savedAs", { path: res.path }));
    }
    scheduleRecoverySnapshot(300);
    return true;
  } catch (err) {
    const msg = String(err);
    if (!forceOverwrite && msg.includes("EXTERNAL_CONFLICT")) {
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

export async function handleReloadTabFromDisk(tabId) {
  const token = editBuffer.captureToken();
  const target = () => state.workspace.tabs.find(item => item.id === tabId);
  const expectedPath = target()?.path;
  if (!expectedPath) return;
  const inputChanged = () => !editBuffer.isTokenCurrent(token) ||
    hasPendingEdit() || target()?.path !== expectedPath;
  if (!(await flushPendingEdit({ until: token }))) return;
  if (inputChanged()) {
    setStatusMessage(t("status.reloadInterrupted"), true);
    return;
  }
  try {
    const seq = ++workspaceMutationSeq;
    const snapshot = await invoke("reload_tab_from_disk", {
      tabId, expectedRevision: target().revision, expectedPath,
    });
    bumpExternalDismissEpoch(tabId);
    if (inputChanged()) {
      setStatusMessage(t("status.reloadInterrupted"), true);
      return;
    }
    const resetHistory = snapshot.activeTabId === tabId;
    if (!applyWorkspace(snapshot, { seq, preserveEditorFocus: true, resetHistory })) return;
    editBuffer.clearTab(tabId);
    if (!resetHistory) deleteEditorTabState(tabId);
    clearExternalChange(tabId);
    renderExternalChangeBanner();
    scheduleRecoverySnapshot(300);
    setStatusMessage(t("status.reloadedFromDisk"));
    if (state.searchOpen) {
      runSearch();
    }
  } catch (err) {
    setStatusMessage(inputChanged() ? t("status.reloadInterrupted") : t("status.reloadFailed", { err }), true, 7000);
  }
}

let externalCheckSeq = 0;
let latestAppliedCheckSeq = 0;
const dismissedExternalVersions = new Map();
const externalDismissEpoch = new Map();

function bumpExternalDismissEpoch(tabId) {
  externalDismissEpoch.set(tabId, (externalDismissEpoch.get(tabId) || 0) + 1);
  dismissedExternalVersions.delete(tabId);
}

function clearExternalChange(tabId) {
  state.externalChanges.delete(tabId);
  bumpExternalDismissEpoch(tabId);
}

function sameExternalVersion(a, b) {
  if (!a || a.tabId !== b.tabId || a.path !== b.path) return false;
  if (a.fingerprint === null || b.fingerprint === null) {
    return a.fingerprint === null && b.fingerprint === null;
  }
  return a.fingerprint.modifiedMs === b.fingerprint.modifiedMs &&
    a.fingerprint.len === b.fingerprint.len;
}

async function handleDismissExternalChange(tabId) {
  const change = state.externalChanges.get(tabId);
  if (!change) return;
  const dismissEpoch = externalDismissEpoch.get(tabId) || 0;
  try {
    await invoke("dismiss_external_change", {
      tabId, expectedPath: change.path, fingerprint: change.fingerprint,
    });
  } catch (err) {
    setStatusMessage(String(err), true);
    return;
  }
  if ((externalDismissEpoch.get(tabId) || 0) === dismissEpoch &&
      state.workspace.tabs.some(tab => tab.id === tabId)) {
    dismissedExternalVersions.set(tabId, change);
    if (sameExternalVersion(state.externalChanges.get(tabId), change)) {
      state.externalChanges.delete(tabId);
    }
    renderExternalChangeBanner();
  }
  void checkExternalChanges({ force: true });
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
    resaveBtn.addEventListener("click", () => saveTabById(active.id, false, false, true));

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
  const seq = ++externalCheckSeq;
  try {
    const changes = await invoke("check_external_changes");
    // A pending or failed refresh cannot supersede a valid snapshot.
    if (seq < latestAppliedCheckSeq || !Array.isArray(changes)) return;
    const nextMap = new Map();
    for (const item of changes) {
      if (sameExternalVersion(dismissedExternalVersions.get(item.tabId), item)) continue;
      if (!sameExternalVersion(state.externalChanges.get(item.tabId), item)) {
        bumpExternalDismissEpoch(item.tabId);
      }
      nextMap.set(item.tabId, item);
    }
    state.externalChanges = nextMap;
    latestAppliedCheckSeq = seq;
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

export async function handleSaveAll() {
  if (!(await flushPendingEdit())) return;
  try {
    const seq = ++workspaceMutationSeq;
    const res = await invoke("save_all_tabs");
    for (const entry of res.saved || []) {
      clearExternalChange(entry.tabId);
    }
    if (!applyWorkspace(res.workspace, { seq })) return res;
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

async function handleCloseTab(tabId, { skipFocus = false } = {}) {
  if (batchClosingTabs && !skipFocus) return false;
  if (!(await flushPendingEdit())) return false;
  // A failed sync leaves the backend unable to prompt for the latest changes.
  const active = state.workspace.activeTab;
  if (active && !active.readOnly && active.content !== getEditorText()) return false;
  try {
    let seq = ++workspaceMutationSeq;
    let res = await invoke("close_tab", { tabId, force: false });
    if (res.needsConfirmation) {
      if (isStaleWorkspace(res.workspace, seq)) return false;
      const choice = await showModal({
        title: t("modal.closeDirtyTitle"),
        body: t("modal.closeDirtyBody", { title: res.tabTitle }),
        buttons: [
          { label: t("modal.cancel"), value: "cancel" },
          { label: t("modal.closeDiscard"), value: "discard", variant: "danger" },
          { label: t("modal.closeSave"), value: "save", variant: "primary" },
        ],
      });

      if (choice !== "discard" && choice !== "save") return false;
      if (choice === "save" && !(await saveTabById(tabId))) return false;
      seq = ++workspaceMutationSeq;
      res = await invoke("close_tab", { tabId, force: choice === "discard" });
    }
    if (!res.closed || res.workspace.tabs.some(tab => tab.id === tabId)) return false;
    editBuffer.clearTab(tabId);
    tabRevisions.delete(tabId);
    deleteEditorTabState(tabId);
    clearExternalChange(tabId);
    applyWorkspace(res.workspace, { seq, preserveEditorFocus: !skipFocus && tabId === state.workspace.activeTabId });
    scheduleRecoverySnapshot(300);
    if (state.searchOpen) runSearch();
    return true;
  } catch (err) {
    setStatusMessage(t("status.closeTabFailed", { err }), true);
    return false;
  }
}


// ---------- Editor Events ----------

export function handleEditorInput() {
  const active = state.workspace.activeTab;
  const activeId = state.workspace.activeTabId;
  if (activeId == null || active?.readOnly) return;

  const isLarge = Boolean(active?.isLargeFile);
  editBuffer.markEdit(isLarge ? 500 : 80, until => flushPendingEdit({ until }));
  updateCursorAndCounts();

  if (!isLarge && isActiveTabPreviewable()) {
    if (state.previewDebounceTimer) clearTimeout(state.previewDebounceTimer);
    state.previewDebounceTimer = setTimeout(() => {
      state.previewDebounceTimer = null;
      refreshPreview(getEditorText());
    }, 120);
  }

  if (state.searchOpen && state.searchOptions.query) {
    if (state.searchDebounceTimer) clearTimeout(state.searchDebounceTimer);
    state.searchDebounceTimer = setTimeout(() => {
      state.searchDebounceTimer = null;
      runSearch();
    }, 250);
  }

  scheduleRecoverySnapshot();
}



// ---------- Global Shortcuts & Tauri Events ----------

function setFocusMode(enabled) {
  state.focusMode = enabled;
  document.body.classList.toggle("focus-mode", enabled);
  setMenuItemChecked(dom.miFocusMode, enabled);
  dom.btnExitFocus.hidden = !enabled;
  dom.btnExitFocus.setAttribute("aria-pressed", String(enabled));
  if (document.activeElement === document.body && state.viewMode !== "preview") focusEditor();
}

function toggleFocusMode() {
  setFocusMode(!state.focusMode);
}

export function setupShortcuts() {
  document.addEventListener("keydown", (e) => {
    const anyModalOpen =
      state.modalOpen ||
      state.gotoLineOpen ||
      state.exportModalOpen ||
      state.themeModalOpen ||
      state.displayModalOpen ||
      state.aboutModalOpen ||
      dom.quickOpen.open ||
      dom.folderActions.open;
    if (e.key === "F11") {
      e.preventDefault();
      if (anyModalOpen) return;
      closeMenubar();
      if (!e.repeat) toggleFocusMode();
      return;
    }
    if (dom.quickOpen.open) {
      handleQuickKey(e);
      return;
    }
    if (dom.folderActions.open) return;
    if (e.key === "Escape" && state.contextTabId !== null) {
      closeTabMenu();
      e.preventDefault();
      return;
    }
    const mod = e.ctrlKey || e.metaKey;
    const key = e.key.toLowerCase();

    if (mod && !e.altKey && !e.shiftKey && key === "e") {
      e.preventDefault();
      if (!anyModalOpen) {
        closeTabMenu();
        closeMenubar();
        openQuickOpen();
      }
      return;
    }

    if (mod && e.shiftKey && !e.altKey && key === "e") {
      e.preventDefault();
      if (e.repeat) return;
      if (!anyModalOpen) {
        closeTabMenu();
        closeMenubar();
        setFolderVisible(!state.displayPrefs.showFolderSidebar);
      }
      return;
    }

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
    } else if (e.key === "Escape" && state.aboutModalOpen && !state.modalOpen) {
      e.preventDefault();
      closeAboutModal();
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
    } else if (e.key === "Escape" && state.focusMode && !anyModalOpen && !state.searchOpen && !e.defaultPrevented) {
      e.preventDefault();
      setFocusMode(false);
    }
  });
}

async function dirtyTabsForClose() {
  // A debounce may even finish while get_workspace is in flight.
  while (true) {
    if (!(await flushPendingEdit())) return null;
    const token = editBuffer.captureToken();
    const latest = await invoke("get_workspace");
    if (editBuffer.isTokenCurrent(token) && !hasPendingEdit()) {
      return latest.tabs.filter(tab => tab.dirty);
    }
  }
}

export async function setupTauriEvents() {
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
      const target = otherPaths.length ? await openFilePaths(otherPaths) : null;
      if (target && (target.failedCount > 0 || target.openedCount === 0 || target.activeTabId == null)) return;
      if (imagePaths.length) await handleDroppedImages(imagePaths, target?.activeTabId);
    }
  });

  // Single-instance secondary launch updates workspace live (Issue #17)
  await listen("leafmark://workspace-updated", async (event) => {
    if (!event?.payload) return;
    let seq = ++workspaceMutationSeq;
    let snapshot = event.payload;
    if (hasPendingEdit()) {
      if (!(await flushPendingEdit())) return;
      try {
        const refreshSeq = ++workspaceMutationSeq;
        snapshot = await invoke("get_workspace");
        seq = refreshSeq;
      } catch {
        // fall back to event payload if refresh fails
      }
    }
    const anyModalOpen =
      state.modalOpen ||
      state.gotoLineOpen ||
      state.exportModalOpen ||
      state.themeModalOpen ||
      state.displayModalOpen ||
      state.aboutModalOpen;
    applyWorkspace(snapshot, { seq, preserveEditorFocus: !anyModalOpen });
    checkExternalChanges({ force: true });
  });

  // The backend requests a check even when its last snapshot was clean.
  await listen("leafmark://close-requested", async () => {
    if (state.closeRequestInFlight) return;
    state.closeRequestInFlight = true;
    let draft;

    try {
      const dirtyTabs = await dirtyTabsForClose();
      if (!dirtyTabs || state.modalOpen) return;
      flushDisplayPrefsSave();
      if (dirtyTabs.length === 0) {
        await invoke("confirm_close_window");
        cancelRecoverySnapshot();
        return;
      }

      // Own the draft across all prompts until the close actually succeeds.
      draft = suspendExportDraft({ forQuit: true });
      const choice = await showModal({
        title: t("modal.quitDirtyTitle"),
        body: t("modal.quitDirtyBody"),
        listItems: dirtyTabs.map(tab => tab.title),
        buttons: [
          { label: t("modal.cancel"), value: "cancel" },
          { label: t("modal.quitDiscard"), value: "discard", variant: "danger" },
          { label: t("modal.quitSaveAll"), value: "save_all", variant: "primary" },
        ],
      });

      if (choice === "discard") {
        await invoke("confirm_close_window");
        draft?.discard();
        cancelRecoverySnapshot();
      } else if (choice === "save_all") {
        const report = await handleSaveAll();
        if (report && report.failed.length === 0) {
          const remainingDirty = await dirtyTabsForClose();
          if (remainingDirty?.length === 0) {
            await invoke("confirm_close_window");
            cancelRecoverySnapshot();
            draft?.discard();
          }
        }
      }
    } catch (err) {
      recovery.resumeAfterFailedClose();
      setStatusMessage(t("status.syncFailed", { err }), true);
    } finally {
      draft?.resume();
      state.closeRequestInFlight = false;
    }
  });
}


function onZoomWheel(e) {
  if (!e.ctrlKey && !e.metaKey) return;
  e.preventDefault();
  adjustZoom(e.deltaY < 0 ? 10 : -10);
}

function bindUI() {
  bindTabMenu();
  bindMenubar();
  dom.btnExitFocus.addEventListener("click", () => setFocusMode(false));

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
      if (e.type === "click" && href?.startsWith("#")) {
        const targetId = href.slice(1);
        if (targetId) {
          const target = dom.preview.querySelector(`#${CSS.escape(targetId)}`);
          target?.scrollIntoView({ behavior: "smooth", block: "nearest" });
        }
        return;
      }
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
    syncPreviewToEditor,
  });
  initThemes({
    onThemeChange() {
      if (dom.preview.querySelector(".md-mermaid")) enhanceCurrentPreview();
    },
    closeDisplayModal,
    closeExportModal,
    closeAboutModal,
    focusEditor,
  });
  initExport({
    flushPendingEdit,
    hasPendingEdit,
    closeGotoLineDialog,
    closeDisplayModal,
    closeThemeModal,
    closeAboutModal,
    focusEditor,
  });
  const beginWorkspaceMutation = () => ++workspaceMutationSeq;
  initFolder({
    beginWorkspaceMutation, applyWorkspace, flushPendingEdit, handleSelectTab,
    applyDisplayPrefs, showModal, checkExternalChanges, runSearch, updateFolderScope,
  });
  initSearch({
    getEditorView,
    getEditorText,
    focusEditor,
    handleSelectTab,
    flushPendingEdit,
    beginWorkspaceMutation,
    applyWorkspace,
    updateCursorAndCounts,
    setViewMode,
    scheduleRecoverySnapshot,
  });
  initModals({
    renderFolder,
    getEditorView,
    focusEditor,
    getEditorText,
    requestEditorMeasure,
    reconfigureWordWrap,
    reconfigureSpellcheck,
    reconfigurePlaceholder,
    renderOutline,
    renderTabs,
    renderLargeFileBanner,
    renderExternalChangeBanner,
    renderSearchResults,
    renderInstalledThemes,
    updateToolbarForActiveTab,
    updateCursorAndCounts,
    beginWorkspaceMutation,
    applyWorkspace,
    flushPendingEdit,
    closeExportModal,
    closeThemeModal,
    applyLockedExportFormat,
    populateExportStyleSelect,
    refreshPreview,
    syncPreviewToEditor,
    updateSearchDialogPosition,
    scheduleRecoverySnapshot,
  });
  initMenubar({
    pickFolder,
    setFolderVisible,
    openQuickOpen,
    openFilePaths,
    handleNewTab,
    handleOpenFiles,
    handleSaveActive,
    handleSaveAsActive,
    handleSaveAll,
    openExportModal,
    setMermaidExportMode,
    handlePrintDocument,
    handleCloseTab,
    handleUndo,
    handleRedo,
    openSearchPanel,
    openGotoLineDialog,
    applyMarkdownFormat,
    setViewMode,
    toggleFocusMode,
    setOutlineOpen,
    setShowToolbar,
    setWordWrap,
    setSpellcheck,
    setScrollSync,
    adjustZoom,
    setZoomPercent,
    openDisplayModal,
    openThemeModal,
    openAboutModal,
    applyTheme,
    applyLeafmarkTheme,
    setAppLanguage,
    updateLanguageMenuChecks,
  });
  configureEditor({
    applySplitRatio,
    handleEditorInput,
    handleHistoryStateChange: updateUndoRedoButtons,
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
  restoreFolder();
  await setupTauriEvents();

  try {
    const seq = ++workspaceMutationSeq;
    const snapshot = await invoke("get_workspace");
    applyWorkspace(snapshot, { seq, preserveEditorFocus: true });
    const recovered = await invoke("consume_recovered_count");
    if (recovered > 0) {
      setStatusMessage(t("status.recoveredDrafts", { count: recovered }), false, 7000);
    }
  } catch (err) {
    setStatusMessage(t("status.initFailed", { err }), true, 0);
  }
}

if (typeof document !== "undefined") bootstrap();
