// leafmark — Pure Vanilla ES Modules Frontend (Zero node_modules)
// All document state, atomic saves, search/replace, and Markdown sanitization live in Rust.

const tauriApi = window.__TAURI__;
const invoke = tauriApi?.core?.invoke
  ? (cmd, args) => tauriApi.core.invoke(cmd, args)
  : async (cmd) => {
      throw new Error(`Tauri runtime unavailable (command: ${cmd})`);
    };
const listen = tauriApi?.event?.listen
  ? (event, handler) => tauriApi.event.listen(event, handler)
  : async () => () => {};

const state = {
  workspace: {
    tabs: [],
    activeTabId: null,
    activeTab: null,
  },
  viewMode: "split", // "edit" | "split" | "preview"
  theme: "light",
  splitRatio: 0.5,
  searchOpen: false,
  searchOptions: {
    query: "",
    caseSensitive: false,
    wholeWord: false,
    useRegex: false,
    scope: "currentTab", // "currentTab" | "allOpenTabs"
  },
  searchMatches: [],
  activeMatchIndex: -1,
  syncingScroll: false,
  replaceInFlight: false,
  historyInFlight: false,
  modalOpen: false,
  closeRequestInFlight: false,
  editFlushPromise: null,
  editDebounceTimer: null,
  previewDebounceTimer: null,
  searchDebounceTimer: null,
  statusClearTimer: null,
  renderSeq: 0,
};

const dom = {
  toolbar: document.getElementById("toolbar"),
  btnNew: document.getElementById("btn-new"),
  btnOpen: document.getElementById("btn-open"),
  btnSave: document.getElementById("btn-save"),
  btnSaveAs: document.getElementById("btn-save-as"),
  btnSaveAll: document.getElementById("btn-save-all"),
  btnUndo: document.getElementById("btn-undo"),
  btnRedo: document.getElementById("btn-redo"),
  btnSearch: document.getElementById("btn-search"),
  btnTheme: document.getElementById("btn-theme"),
  modeButtons: Array.from(document.querySelectorAll(".seg-btn[data-mode]")),

  tabList: document.getElementById("tab-list"),
  btnAddTab: document.getElementById("btn-add-tab"),

  searchPanel: document.getElementById("search-panel"),
  scopeCurrent: document.getElementById("scope-current"),
  scopeAll: document.getElementById("scope-all"),
  searchInput: document.getElementById("search-input"),
  replaceInput: document.getElementById("replace-input"),
  optCase: document.getElementById("opt-case"),
  optWord: document.getElementById("opt-word"),
  optRegex: document.getElementById("opt-regex"),
  btnSearchPrev: document.getElementById("btn-search-prev"),
  btnSearchNext: document.getElementById("btn-search-next"),
  searchSummary: document.getElementById("search-summary"),
  btnCloseSearch: document.getElementById("btn-close-search"),
  btnReplaceOne: document.getElementById("btn-replace-one"),
  btnReplaceAll: document.getElementById("btn-replace-all"),
  searchError: document.getElementById("search-error"),
  searchResults: document.getElementById("search-results"),

  workspace: document.getElementById("workspace"),
  emptyState: document.getElementById("empty-state"),
  btnEmptyNew: document.getElementById("btn-empty-new"),
  btnEmptyOpen: document.getElementById("btn-empty-open"),
  editorPane: document.getElementById("editor-pane"),
  lineNumbers: document.getElementById("line-numbers"),
  editor: document.getElementById("editor"),
  splitter: document.getElementById("splitter"),
  previewPane: document.getElementById("preview-pane"),
  preview: document.getElementById("preview"),

  statusPath: document.getElementById("status-path"),
  statusMessage: document.getElementById("status-message"),
  statusCursor: document.getElementById("status-cursor"),
  statusCounts: document.getElementById("status-counts"),
  statusEol: document.getElementById("status-eol"),

  dropOverlay: document.getElementById("drop-overlay"),
  modalBackdrop: document.getElementById("modal-backdrop"),
  modalTitle: document.getElementById("modal-title"),
  modalBody: document.getElementById("modal-body"),
  modalList: document.getElementById("modal-list"),
  modalActions: document.getElementById("modal-actions"),
};

function escapeHtml(text) {
  return String(text)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function setStatusMessage(msg, isError = false, autoClearMs = 4500) {
  if (state.statusClearTimer) {
    clearTimeout(state.statusClearTimer);
    state.statusClearTimer = null;
  }
  dom.statusMessage.textContent = msg;
  dom.statusMessage.classList.toggle("error", Boolean(isError));
  if (msg && autoClearMs > 0) {
    state.statusClearTimer = setTimeout(() => {
      dom.statusMessage.textContent = "";
      dom.statusMessage.classList.remove("error");
    }, autoClearMs);
  }
}

function applyTheme(theme) {
  state.theme = theme === "dark" ? "dark" : "light";
  document.documentElement.dataset.theme = state.theme;
  dom.btnTheme.textContent = state.theme === "dark" ? "☀️" : "🌙";
  try {
    localStorage.setItem("leafmark.theme", state.theme);
  } catch {
    // ignore storage errors
  }
}

function initTheme() {
  let saved = null;
  try {
    saved = localStorage.getItem("leafmark.theme");
  } catch {
    saved = null;
  }
  if (saved === "dark" || saved === "light") {
    applyTheme(saved);
  } else if (window.matchMedia?.("(prefers-color-scheme: dark)").matches) {
    applyTheme("dark");
  } else {
    applyTheme("light");
  }
}

function setViewMode(mode) {
  state.viewMode = mode;
  dom.workspace.classList.remove("mode-edit", "mode-split", "mode-preview");
  dom.workspace.classList.add(`mode-${mode}`);
  for (const btn of dom.modeButtons) {
    btn.classList.toggle("active", btn.dataset.mode === mode);
  }
  if (mode === "split") {
    applySplitRatio(state.splitRatio);
  }
}

function applySplitRatio(ratio) {
  const clamped = Math.max(0.2, Math.min(0.8, ratio));
  state.splitRatio = clamped;
  dom.editorPane.style.flexBasis = `${(clamped * 100).toFixed(2)}%`;
}

function updateLineNumbers(text) {
  const lineCount = text.length === 0 ? 1 : text.split("\n").length;
  const nums = new Array(lineCount);
  for (let i = 0; i < lineCount; i++) {
    nums[i] = String(i + 1);
  }
  dom.lineNumbers.textContent = nums.join("\n");
}

function updateCursorAndCounts() {
  const text = dom.editor.value;
  const pos = dom.editor.selectionStart || 0;
  const before = text.slice(0, pos);
  const lastNl = before.lastIndexOf("\n");
  const line = before.split("\n").length;
  const col = pos - lastNl;
  const totalLines = text.length === 0 ? 1 : text.split("\n").length;

  dom.statusCursor.textContent = `Ln ${line}, Col ${col}`;
  dom.statusCounts.textContent = `${totalLines} 行 · ${text.length} 字`;
}

async function refreshPreview(markdown) {
  const seq = ++state.renderSeq;
  try {
    const html = await invoke("render_markdown", { markdown });
    if (seq === state.renderSeq) {
      // Output is strictly sanitized by Rust ammonia::Builder
      dom.preview.innerHTML = html;
    }
  } catch (err) {
    if (seq === state.renderSeq) {
      setStatusMessage(`預覽渲染失敗：${err}`, true);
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
      dot.setAttribute("aria-label", "未儲存變更");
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
    closeBtn.title = `關閉 ${tab.title}`;
    closeBtn.setAttribute("aria-label", `關閉 ${tab.title}`);
    closeBtn.addEventListener("click", (e) => {
      e.stopPropagation();
      handleCloseTab(tab.id);
    });
    item.appendChild(closeBtn);

    item.addEventListener("click", () => handleSelectTab(tab.id));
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
  if (dom.btnUndo) {
    dom.btnUndo.disabled = !(active && active.canUndo);
  }
  if (dom.btnRedo) {
    dom.btnRedo.disabled = !(active && active.canRedo);
  }
}

function applyWorkspace(snapshot, { preserveEditorFocus = false } = {}) {
  const prevActiveId = state.workspace.activeTabId;
  state.workspace = snapshot;
  renderTabs();
  updateWindowTitle();
  updateUndoRedoButtons();

  const active = snapshot.activeTab;
  if (!active) {
    dom.emptyState.classList.remove("hidden");
    dom.editor.value = "";
    dom.preview.textContent = "";
    dom.statusPath.textContent = "無開啟文件";
    dom.statusPath.title = "";
    dom.statusEol.textContent = "-";
    updateLineNumbers("");
    updateCursorAndCounts();
    return;
  }

  dom.emptyState.classList.add("hidden");

  if (prevActiveId !== active.id || dom.editor.value !== active.content) {
    if (state.previewDebounceTimer) {
      clearTimeout(state.previewDebounceTimer);
      state.previewDebounceTimer = null;
    }
    dom.editor.value = active.content;
    if (prevActiveId !== active.id) {
      dom.editor.scrollTop = 0;
      dom.lineNumbers.scrollTop = 0;
      dom.previewPane.scrollTop = 0;
    }
  }

  dom.statusPath.textContent = active.path || `${active.title}（未儲存）`;
  dom.statusPath.title = active.path || active.title;
  dom.statusEol.textContent = active.lineEnding || "LF";

  updateLineNumbers(active.content);
  updateCursorAndCounts();
  refreshPreview(active.content);

  if (preserveEditorFocus) {
    dom.editor.focus();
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
  }
  updateUndoRedoButtons();
}

async function syncEditorContentNow(tabId, content) {
  const p = invoke("update_tab_content", { tabId, content }).then((res) => {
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
        await syncEditorContentNow(activeId, dom.editor.value);
      } catch (err) {
        setStatusMessage(`同步內容失敗：${err}`, true);
      }
    }
  } else if (state.editFlushPromise) {
    try {
      await state.editFlushPromise;
    } catch {
      // Error already surfaced by the initiating sync
    }
  }
}

async function handleUndo() {
  if (state.historyInFlight) return;
  const activeId = state.workspace.activeTabId;
  if (activeId == null) return;

  state.historyInFlight = true;
  try {
    await flushPendingEdit();
    const res = await invoke("undo_tab", { tabId: activeId });
    applyWorkspace(res.workspace, { preserveEditorFocus: true });
    if (res.changed && state.searchOpen) {
      await runSearch();
    }
  } catch (err) {
    setStatusMessage(`復原失敗：${err}`, true);
  } finally {
    state.historyInFlight = false;
  }
}

async function handleRedo() {
  if (state.historyInFlight) return;
  const activeId = state.workspace.activeTabId;
  if (activeId == null) return;

  state.historyInFlight = true;
  try {
    await flushPendingEdit();
    const res = await invoke("redo_tab", { tabId: activeId });
    applyWorkspace(res.workspace, { preserveEditorFocus: true });
    if (res.changed && state.searchOpen) {
      await runSearch();
    }
  } catch (err) {
    setStatusMessage(`重做失敗：${err}`, true);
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
    setStatusMessage("已建立新頁籤");
    if (state.searchOpen) {
      runSearch();
    }
  } catch (err) {
    setStatusMessage(`新增頁籤失敗：${err}`, true);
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
      setStatusMessage(`開啟失敗（${res.errors.length} 個檔案）：${firstErr.message}`, true, 7000);
    } else if (res.openedTabIds.length > 0) {
      setStatusMessage(`已開啟 ${res.openedTabIds.length} 個檔案`);
    }
    if (state.searchOpen) {
      runSearch();
    }
  } catch (err) {
    setStatusMessage(`開啟檔案失敗：${err}`, true);
  }
}

async function handleOpenFiles() {
  try {
    const paths = await invoke("pick_open_files");
    if (paths && paths.length > 0) {
      await openFilePaths(paths);
    }
  } catch (err) {
    setStatusMessage(`檔案選擇器失敗：${err}`, true);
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
    setStatusMessage(`切換頁籤失敗：${err}`, true);
  }
}

async function saveTabById(tabId, forceSaveAs = false) {
  await flushPendingEdit();
  const tabSummary = state.workspace.tabs.find((t) => t.id === tabId);
  if (!tabSummary) return false;

  try {
    if (!forceSaveAs && tabSummary.path) {
      const res = await invoke("save_tab", { tabId });
      applyWorkspace(res.workspace);
      setStatusMessage(`已儲存：${res.path}`);
      return true;
    }

    const defaultName = tabSummary.title.endsWith(".md")
      ? tabSummary.title
      : `${tabSummary.title}.md`;
    const chosenPath = await invoke("pick_save_path", { defaultName });
    if (!chosenPath) {
      setStatusMessage("已取消存檔");
      return false;
    }

    const res = await invoke("save_tab_as", { tabId, path: chosenPath });
    applyWorkspace(res.workspace);
    setStatusMessage(`已另存：${res.path}`);
    return true;
  } catch (err) {
    setStatusMessage(`存檔失敗：${err}`, true, 7000);
    return false;
  }
}

async function handleSaveActive() {
  if (state.workspace.activeTabId == null) return;
  await saveTabById(state.workspace.activeTabId, false);
}

async function handleSaveAsActive() {
  if (state.workspace.activeTabId == null) return;
  await saveTabById(state.workspace.activeTabId, true);
}

async function handleSaveAll() {
  await flushPendingEdit();
  try {
    const res = await invoke("save_all_tabs");
    applyWorkspace(res.workspace);

    const parts = [];
    if (res.saved.length > 0) {
      parts.push(`已儲存 ${res.saved.length} 個檔案`);
    }
    if (res.needsSaveAs.length > 0) {
      const names = res.needsSaveAs.map((t) => t.title).join("、");
      parts.push(`${res.needsSaveAs.length} 個未命名頁籤需另存新檔（${names}）`);
    }
    if (res.failed.length > 0) {
      parts.push(`${res.failed.length} 個檔案存檔失敗`);
    }

    if (parts.length === 0) {
      setStatusMessage("所有頁籤皆已儲存，無需變更");
    } else {
      setStatusMessage(parts.join("；"), res.failed.length > 0, 7000);
    }

    // If there are untitled dirty tabs, switch to the first one and offer Save As
    if (res.needsSaveAs.length > 0) {
      const firstUntitled = res.needsSaveAs[0];
      await handleSelectTab(firstUntitled.tabId);
      const shouldSaveAs = await showModal({
        title: "未命名頁籤需要另存新檔",
        body: "以下頁籤尚未指定檔案路徑，無法直接全部存檔。要逐一另存新檔嗎？",
        listItems: res.needsSaveAs.map((t) => t.title),
        buttons: [
          { label: "取消", value: "cancel" },
          { label: "逐一另存新檔", value: "save_each", variant: "primary" },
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
    setStatusMessage(`全部存檔失敗：${err}`, true, 7000);
    return null;
  }
}

async function handleCloseTab(tabId) {
  await flushPendingEdit();
  try {
    const res = await invoke("close_tab", { tabId, force: false });
    if (res.closed) {
      applyWorkspace(res.workspace, { preserveEditorFocus: true });
      if (state.searchOpen) runSearch();
      return;
    }

    if (res.needsConfirmation) {
      const choice = await showModal({
        title: "儲存變更？",
        body: `「${res.tabTitle}」有尚未儲存的變更。關閉前要儲存嗎？`,
        buttons: [
          { label: "取消", value: "cancel" },
          { label: "不儲存關閉", value: "discard", variant: "danger" },
          { label: "儲存並關閉", value: "save", variant: "primary" },
        ],
      });

      if (choice === "discard") {
        const forced = await invoke("close_tab", { tabId, force: true });
        applyWorkspace(forced.workspace, { preserveEditorFocus: true });
        if (state.searchOpen) runSearch();
      } else if (choice === "save") {
        const ok = await saveTabById(tabId, false);
        if (ok) {
          const closed = await invoke("close_tab", { tabId, force: false });
          applyWorkspace(closed.workspace, { preserveEditorFocus: true });
          if (state.searchOpen) runSearch();
        }
      }
    }
  } catch (err) {
    setStatusMessage(`關閉頁籤失敗：${err}`, true);
  }
}

// ---------- Modal Helper ----------

function showModal({ title, body, listItems = [], buttons = [] }) {
  if (state.modalOpen) {
    return Promise.resolve("cancel");
  }
  state.modalOpen = true;

  return new Promise((resolve) => {
    dom.modalTitle.textContent = title;
    dom.modalBody.textContent = body;

    dom.modalList.textContent = "";
    if (listItems.length > 0) {
      dom.modalList.classList.remove("hidden");
      for (const item of listItems) {
        const li = document.createElement("li");
        li.textContent = item;
        dom.modalList.appendChild(li);
      }
    } else {
      dom.modalList.classList.add("hidden");
    }

    dom.modalActions.textContent = "";
    let settled = false;
    const cleanup = (val) => {
      if (settled) return;
      settled = true;
      state.modalOpen = false;
      dom.modalBackdrop.classList.add("hidden");
      document.removeEventListener("keydown", onKey);
      resolve(val);
    };
    const onKey = (e) => {
      if (e.key === "Escape") {
        e.preventDefault();
        cleanup("cancel");
      }
    };
    document.addEventListener("keydown", onKey);

    for (const btnSpec of buttons) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "action-btn" + (btnSpec.variant ? ` ${btnSpec.variant}` : "");
      btn.textContent = btnSpec.label;
      btn.addEventListener("click", () => cleanup(btnSpec.value));
      dom.modalActions.appendChild(btn);
    }

    dom.modalBackdrop.classList.remove("hidden");
    const primaryBtn = dom.modalActions.querySelector(".primary") || dom.modalActions.firstChild;
    if (primaryBtn) primaryBtn.focus();
  });
}

// ---------- Multi-File Search & Replace ----------

function openSearchPanel(scope = null) {
  state.searchOpen = true;
  dom.searchPanel.classList.remove("hidden");
  dom.btnSearch.classList.add("active");

  if (scope) {
    setSearchScope(scope);
  }

  // Prefill selection if non-empty single-line selection exists
  const selStart = dom.editor.selectionStart;
  const selEnd = dom.editor.selectionEnd;
  if (selEnd > selStart) {
    const selected = dom.editor.value.slice(selStart, selEnd);
    if (!selected.includes("\n") && selected.length <= 120) {
      dom.searchInput.value = selected;
      state.searchOptions.query = selected;
    }
  }

  dom.searchInput.focus();
  dom.searchInput.select();
  runSearch();
}

function closeSearchPanel() {
  state.searchOpen = false;
  dom.searchPanel.classList.add("hidden");
  dom.btnSearch.classList.remove("active");
  dom.editor.focus();
}

function setSearchScope(scope) {
  state.searchOptions.scope = scope;
  dom.scopeCurrent.classList.toggle("active", scope === "currentTab");
  dom.scopeAll.classList.toggle("active", scope === "allOpenTabs");
}

function toggleSearchOption(key, buttonEl) {
  state.searchOptions[key] = !state.searchOptions[key];
  buttonEl.setAttribute("aria-pressed", String(state.searchOptions[key]));
  runSearch();
}

function renderSearchResults() {
  const matches = state.searchMatches;
  dom.searchResults.textContent = "";

  if (matches.length === 0) {
    dom.searchResults.classList.add("hidden");
    dom.searchSummary.textContent = state.searchOptions.query ? "0 筆結果" : "0 筆結果";
    return;
  }

  const tabCount = new Set(matches.map((m) => m.tabId)).size;
  const currentNum = state.activeMatchIndex >= 0 ? `${state.activeMatchIndex + 1} / ` : "";
  dom.searchSummary.textContent =
    state.searchOptions.scope === "allOpenTabs"
      ? `${currentNum}${matches.length} 筆（${tabCount} 個頁籤）`
      : `${currentNum}${matches.length} 筆`;

  // Group matches by tabId preserving tab order
  const groups = new Map();
  matches.forEach((m, index) => {
    if (!groups.has(m.tabId)) {
      groups.set(m.tabId, { title: m.tabTitle, items: [] });
    }
    groups.get(m.tabId).items.push({ match: m, index });
  });

  const frag = document.createDocumentFragment();
  for (const [, group] of groups) {
    const header = document.createElement("div");
    header.className = "result-group-header";

    const nameSpan = document.createElement("span");
    nameSpan.textContent = group.title;
    header.appendChild(nameSpan);

    const countSpan = document.createElement("span");
    countSpan.textContent = `${group.items.length} 筆`;
    header.appendChild(countSpan);

    frag.appendChild(header);

    for (const { match, index } of group.items) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "result-item" + (index === state.activeMatchIndex ? " active" : "");
      btn.dataset.index = String(index);

      const loc = document.createElement("span");
      loc.className = "result-loc";
      loc.textContent = `${match.line}:${match.column}`;
      btn.appendChild(loc);

      const snippet = document.createElement("span");
      snippet.className = "result-snippet";
      const lineText = match.lineText || " ";
      const matchLen = Math.max(0, match.utf16End - match.utf16Start);
      const colIdx = Math.max(0, match.column - 1);
      const chars = Array.from(lineText);
      const before = chars.slice(0, colIdx).join("");
      const rest = chars.slice(colIdx).join("");
      if (matchLen > 0 && rest.length >= matchLen) {
        const hit = rest.slice(0, matchLen);
        const after = rest.slice(matchLen);
        snippet.innerHTML =
          escapeHtml(before) +
          `<mark class="result-hit">${escapeHtml(hit)}</mark>` +
          escapeHtml(after);
      } else {
        snippet.textContent = lineText;
      }
      btn.appendChild(snippet);

      btn.addEventListener("click", () => jumpToMatch(index));
      frag.appendChild(btn);
    }
  }

  dom.searchResults.appendChild(frag);
  dom.searchResults.classList.remove("hidden");

  const activeEl = dom.searchResults.querySelector(".result-item.active");
  if (activeEl) {
    activeEl.scrollIntoView({ block: "nearest" });
  }
}

async function runSearch({ jumpFirst = false } = {}) {
  await flushPendingEdit();
  state.searchOptions.query = dom.searchInput.value;

  if (!state.searchOptions.query) {
    state.searchMatches = [];
    state.activeMatchIndex = -1;
    dom.searchError.classList.add("hidden");
    dom.searchError.textContent = "";
    renderSearchResults();
    return;
  }

  try {
    const matches = await invoke("search_documents", {
      options: { ...state.searchOptions },
    });
    dom.searchError.classList.add("hidden");
    dom.searchError.textContent = "";
    state.searchMatches = matches;
    state.activeMatchIndex = matches.length > 0 ? 0 : -1;
    renderSearchResults();
    if (jumpFirst && matches.length > 0) {
      await jumpToMatch(0, false);
    }
  } catch (err) {
    state.searchMatches = [];
    state.activeMatchIndex = -1;
    dom.searchError.textContent = String(err);
    dom.searchError.classList.remove("hidden");
    renderSearchResults();
  }
}

function scrollEditorToLine(lineNumber) {
  const style = window.getComputedStyle(dom.editor);
  const lineHeight = parseFloat(style.lineHeight) || 22;
  const targetTop = Math.max(0, (lineNumber - 1) * lineHeight - dom.editor.clientHeight * 0.35);
  dom.editor.scrollTop = targetTop;
  dom.lineNumbers.scrollTop = targetTop;
}

async function jumpToMatch(index, focusEditor = true) {
  const matches = state.searchMatches;
  if (matches.length === 0) return;

  const wrapped = ((index % matches.length) + matches.length) % matches.length;
  state.activeMatchIndex = wrapped;
  const match = matches[wrapped];

  if (match.tabId !== state.workspace.activeTabId) {
    await flushPendingEdit();
    const snapshot = await invoke("set_active_tab", { tabId: match.tabId });
    applyWorkspace(snapshot);
  }

  if (state.viewMode === "preview") {
    setViewMode("split");
  }

  dom.editor.setSelectionRange(match.utf16Start, match.utf16End);
  scrollEditorToLine(match.line);
  updateCursorAndCounts();
  if (focusEditor) {
    dom.editor.focus();
  }
  renderSearchResults();
}

async function handleReplaceOne() {
  if (state.replaceInFlight) return;
  state.replaceInFlight = true;

  try {
    const hadPendingEdit = Boolean(state.editDebounceTimer || state.editFlushPromise);
    const hadPendingSearch = Boolean(state.searchDebounceTimer);
    if (state.searchDebounceTimer) {
      clearTimeout(state.searchDebounceTimer);
      state.searchDebounceTimer = null;
    }

    await flushPendingEdit();

    const queryChanged = dom.searchInput.value !== state.searchOptions.query;
    if (hadPendingEdit || hadPendingSearch || queryChanged || state.searchMatches.length === 0) {
      await runSearch();
      if (state.searchMatches.length === 0) return;
    }

    let idx = state.activeMatchIndex >= 0 ? state.activeMatchIndex : 0;
    let match = state.searchMatches[idx];
    if (!match) return;

    const tabSummary = state.workspace.tabs.find((t) => t.id === match.tabId);
    if (tabSummary && tabSummary.revision !== match.tabRevision) {
      await runSearch();
      if (state.searchMatches.length === 0) return;
      idx = state.activeMatchIndex >= 0 ? state.activeMatchIndex : 0;
      match = state.searchMatches[idx];
      if (!match) return;
    }

    const res = await invoke("replace_single", {
      tabId: match.tabId,
      expectedRevision: match.tabRevision,
      byteStart: match.byteStart,
      byteEnd: match.byteEnd,
      options: { ...state.searchOptions },
      replacement: dom.replaceInput.value,
    });
    applyWorkspace(res.workspace);
    setStatusMessage(`已取代 1 處（${match.tabTitle} 第 ${match.line} 行）`);
    await runSearch();
    if (state.searchMatches.length > 0) {
      const nextIdx = Math.min(idx, state.searchMatches.length - 1);
      await jumpToMatch(nextIdx, false);
    }
  } catch (err) {
    setStatusMessage(`取代失敗：${err}`, true);
    await runSearch();
  } finally {
    state.replaceInFlight = false;
  }
}

async function handleReplaceAll() {
  if (state.replaceInFlight) return;
  state.replaceInFlight = true;

  try {
    if (state.searchDebounceTimer) {
      clearTimeout(state.searchDebounceTimer);
      state.searchDebounceTimer = null;
    }
    await flushPendingEdit();
    state.searchOptions.query = dom.searchInput.value;
    if (!state.searchOptions.query) return;

    const res = await invoke("replace_all_documents", {
      options: { ...state.searchOptions },
      replacement: dom.replaceInput.value,
    });
    dom.searchError.classList.add("hidden");
    dom.searchError.textContent = "";
    applyWorkspace(res.workspace);
    if (res.totalReplacements === 0) {
      setStatusMessage("找不到可取代的項目");
    } else {
      setStatusMessage(
        `已取代 ${res.affectedTabs} 個頁籤共 ${res.totalReplacements} 處（尚未寫入磁碟）`
      );
    }
    await runSearch();
  } catch (err) {
    dom.searchError.textContent = String(err);
    dom.searchError.classList.remove("hidden");
  } finally {
    state.replaceInFlight = false;
  }
}

// ---------- Editor Events ----------

function handleEditorInput() {
  const content = dom.editor.value;
  const activeId = state.workspace.activeTabId;
  if (activeId == null) return;

  updateLineNumbers(content);
  updateCursorAndCounts();

  if (state.editDebounceTimer) clearTimeout(state.editDebounceTimer);
  state.editDebounceTimer = setTimeout(async () => {
    state.editDebounceTimer = null;
    try {
      await syncEditorContentNow(activeId, dom.editor.value);
    } catch (err) {
      setStatusMessage(`更新失敗：${err}`, true);
    }
  }, 80);

  if (state.previewDebounceTimer) clearTimeout(state.previewDebounceTimer);
  state.previewDebounceTimer = setTimeout(() => {
    state.previewDebounceTimer = null;
    refreshPreview(dom.editor.value);
  }, 120);

  if (state.searchOpen && state.searchOptions.query) {
    if (state.searchDebounceTimer) clearTimeout(state.searchDebounceTimer);
    state.searchDebounceTimer = setTimeout(() => {
      state.searchDebounceTimer = null;
      runSearch();
    }, 250);
  }
}

function handleEditorKeydown(e) {
  const mod = e.ctrlKey || e.metaKey;
  const key = e.key.toLowerCase();

  if (mod && !e.altKey && key === "z") {
    e.preventDefault();
    if (e.shiftKey) {
      handleRedo();
    } else {
      handleUndo();
    }
    return;
  }

  if (mod && !e.shiftKey && !e.altKey && key === "y") {
    e.preventDefault();
    handleRedo();
    return;
  }

  if (e.key === "Tab") {
    e.preventDefault();
    const start = dom.editor.selectionStart;
    const end = dom.editor.selectionEnd;
    const val = dom.editor.value;

    if (!e.shiftKey) {
      const indent = "  ";
      dom.editor.value = val.slice(0, start) + indent + val.slice(end);
      dom.editor.setSelectionRange(start + indent.length, start + indent.length);
    } else {
      const lineStart = start === 0 ? 0 : val.lastIndexOf("\n", start - 1) + 1;
      if (val.slice(lineStart, lineStart + 2) === "  ") {
        dom.editor.value = val.slice(0, lineStart) + val.slice(lineStart + 2);
        const newStart = Math.max(lineStart, start - 2);
        const newEnd = Math.max(lineStart, end - 2);
        dom.editor.setSelectionRange(newStart, newEnd);
      } else if (val[lineStart] === "\t" || val[lineStart] === " ") {
        dom.editor.value = val.slice(0, lineStart) + val.slice(lineStart + 1);
        const newStart = Math.max(lineStart, start - 1);
        const newEnd = Math.max(lineStart, end - 1);
        dom.editor.setSelectionRange(newStart, newEnd);
      }
    }
    handleEditorInput();
  }
}

function setupScrollSync() {
  dom.editor.addEventListener("scroll", () => {
    dom.lineNumbers.scrollTop = dom.editor.scrollTop;
    if (state.viewMode !== "split" || state.syncingScroll) return;

    const maxEditor = dom.editor.scrollHeight - dom.editor.clientHeight;
    const maxPreview = dom.previewPane.scrollHeight - dom.previewPane.clientHeight;
    if (maxEditor <= 0 || maxPreview <= 0) return;

    state.syncingScroll = true;
    const ratio = dom.editor.scrollTop / maxEditor;
    dom.previewPane.scrollTop = ratio * maxPreview;
    requestAnimationFrame(() => {
      state.syncingScroll = false;
    });
  });

  dom.previewPane.addEventListener("scroll", () => {
    if (state.viewMode !== "split" || state.syncingScroll) return;

    const maxEditor = dom.editor.scrollHeight - dom.editor.clientHeight;
    const maxPreview = dom.previewPane.scrollHeight - dom.previewPane.clientHeight;
    if (maxEditor <= 0 || maxPreview <= 0) return;

    state.syncingScroll = true;
    const ratio = dom.previewPane.scrollTop / maxPreview;
    dom.editor.scrollTop = ratio * maxEditor;
    dom.lineNumbers.scrollTop = dom.editor.scrollTop;
    requestAnimationFrame(() => {
      state.syncingScroll = false;
    });
  });
}

function setupSplitter() {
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
    const rect = dom.workspace.getBoundingClientRect();
    if (rect.width <= 0) return;
    const ratio = (e.clientX - rect.left) / rect.width;
    applySplitRatio(ratio);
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

// ---------- Global Shortcuts & Tauri Events ----------

function setupShortcuts() {
  document.addEventListener("keydown", (e) => {
    const mod = e.ctrlKey || e.metaKey;
    const key = e.key.toLowerCase();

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
    } else if (mod && !e.shiftKey && !e.altKey && key === "f") {
      e.preventDefault();
      openSearchPanel("currentTab");
    } else if (mod && e.shiftKey && !e.altKey && key === "f") {
      e.preventDefault();
      openSearchPanel("allOpenTabs");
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
      e.target !== dom.editor &&
      e.target?.tagName !== "INPUT" &&
      e.target?.tagName !== "TEXTAREA"
    ) {
      e.preventDefault();
      if (key === "y" || e.shiftKey) {
        handleRedo();
      } else {
        handleUndo();
      }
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
  await listen("tauri://drag-drop", (event) => {
    dom.dropOverlay.classList.add("hidden");
    const paths = event?.payload?.paths;
    if (Array.isArray(paths) && paths.length > 0) {
      openFilePaths(paths);
    }
  });

  // Window close interception when unsaved tabs exist
  await listen("leafmark://close-requested", async (event) => {
    if (state.closeRequestInFlight || state.modalOpen) return;
    state.closeRequestInFlight = true;

    try {
      await flushPendingEdit();
      let dirtyTitles = Array.isArray(event?.payload) ? event.payload : [];
      try {
        const latest = await invoke("get_workspace");
        applyWorkspace(latest);
        dirtyTitles = latest.tabs.filter((t) => t.dirty).map((t) => t.title);
        if (dirtyTitles.length === 0) {
          await invoke("confirm_close_window");
          return;
        }
      } catch {
        // Fall back to event payload titles if refresh fails
      }

      const choice = await showModal({
        title: "尚有未儲存的檔案",
        body: "以下頁籤有尚未儲存的變更。關閉視窗前要如何處理？",
        listItems: dirtyTitles,
        buttons: [
          { label: "取消", value: "cancel" },
          { label: "捨棄變更並關閉", value: "discard", variant: "danger" },
          { label: "全部儲存並關閉", value: "save_all", variant: "primary" },
        ],
      });

      if (choice === "discard") {
        await invoke("confirm_close_window");
      } else if (choice === "save_all") {
        const report = await handleSaveAll();
        if (report && report.failed.length === 0) {
          const latest = await invoke("get_workspace");
          const remainingDirty = latest.tabs.filter((t) => t.dirty);
          if (remainingDirty.length === 0) {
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
  dom.btnNew.addEventListener("click", handleNewTab);
  dom.btnAddTab.addEventListener("click", handleNewTab);
  dom.btnEmptyNew.addEventListener("click", handleNewTab);

  dom.btnOpen.addEventListener("click", handleOpenFiles);
  dom.btnEmptyOpen.addEventListener("click", handleOpenFiles);

  dom.btnSave.addEventListener("click", handleSaveActive);
  dom.btnSaveAs.addEventListener("click", handleSaveAsActive);
  dom.btnSaveAll.addEventListener("click", handleSaveAll);
  dom.btnUndo.addEventListener("click", handleUndo);
  dom.btnRedo.addEventListener("click", handleRedo);

  dom.btnSearch.addEventListener("click", () => {
    if (state.searchOpen) {
      closeSearchPanel();
    } else {
      openSearchPanel();
    }
  });

  dom.btnTheme.addEventListener("click", () => {
    applyTheme(state.theme === "dark" ? "light" : "dark");
  });

  for (const btn of dom.modeButtons) {
    btn.addEventListener("click", () => setViewMode(btn.dataset.mode));
  }

  // Search panel controls
  dom.scopeCurrent.addEventListener("click", () => {
    setSearchScope("currentTab");
    runSearch();
  });
  dom.scopeAll.addEventListener("click", () => {
    setSearchScope("allOpenTabs");
    runSearch();
  });
  dom.optCase.addEventListener("click", () => toggleSearchOption("caseSensitive", dom.optCase));
  dom.optWord.addEventListener("click", () => toggleSearchOption("wholeWord", dom.optWord));
  dom.optRegex.addEventListener("click", () => toggleSearchOption("useRegex", dom.optRegex));

  dom.searchInput.addEventListener("input", () => {
    if (state.searchDebounceTimer) clearTimeout(state.searchDebounceTimer);
    state.searchDebounceTimer = setTimeout(() => {
      state.searchDebounceTimer = null;
      runSearch();
    }, 120);
  });

  dom.searchInput.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      if (state.searchMatches.length === 0) {
        runSearch({ jumpFirst: true });
      } else {
        jumpToMatch(state.activeMatchIndex + (e.shiftKey ? -1 : 1), false);
      }
    }
  });

  dom.btnSearchPrev.addEventListener("click", () =>
    jumpToMatch(state.activeMatchIndex - 1, false)
  );
  dom.btnSearchNext.addEventListener("click", () =>
    jumpToMatch(state.activeMatchIndex + 1, false)
  );
  dom.btnCloseSearch.addEventListener("click", closeSearchPanel);
  dom.btnReplaceOne.addEventListener("click", handleReplaceOne);
  dom.btnReplaceAll.addEventListener("click", handleReplaceAll);

  // Editor events
  dom.editor.addEventListener("input", handleEditorInput);
  dom.editor.addEventListener("keydown", handleEditorKeydown);
  dom.editor.addEventListener("keyup", updateCursorAndCounts);
  dom.editor.addEventListener("click", updateCursorAndCounts);

  // Prevent preview links from navigating the editor WebView away (left & middle click)
  const interceptPreviewLink = (e) => {
    const link = e.target.closest("a");
    if (link) {
      e.preventDefault();
      const href = link.getAttribute("href");
      if (href) {
        setStatusMessage(`連結：${href}`);
      }
    }
  };
  dom.preview.addEventListener("click", interceptPreviewLink);
  dom.preview.addEventListener("auxclick", interceptPreviewLink);

  // Prevent default browser file drop navigation
  window.addEventListener("dragover", (e) => e.preventDefault());
  window.addEventListener("drop", (e) => e.preventDefault());
}

async function bootstrap() {
  initTheme();
  bindUI();
  setupScrollSync();
  setupSplitter();
  setupShortcuts();
  await setupTauriEvents();

  try {
    const snapshot = await invoke("get_workspace");
    applyWorkspace(snapshot, { preserveEditorFocus: true });
  } catch (err) {
    setStatusMessage(`初始化工作區失敗：${err}`, true, 0);
  }
}

bootstrap();
