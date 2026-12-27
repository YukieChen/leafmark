// leafmark — Multi-File Search & Replace Dialog (ES Module)
import { EditorView } from "../vendor/codemirror-bundle.js";
import { t } from "../i18n.js";
import { state, dom, invoke, escapeHtml, setStatusMessage } from "./state.js";

let hooks = {
  getEditorView: () => null,
  focusEditor: () => {},
  flushPendingEdit: async () => true,
  applyWorkspace: () => {},
  updateCursorAndCounts: () => {},
  setViewMode: () => {},
  scheduleRecoverySnapshot: () => {},
};

export function initSearch(deps = {}) {
  hooks = { ...hooks, ...deps };
}

let searchSeq = 0;
let navInFlight = false;
let requestedMatchIndex = null;
let pendingNav = null;
let navSeq = 0;
let navCancelledByClose = false;
let completedSearchSeq = 0;
let completedOptions = null;
let lastSearchActiveTabId;
let folderRoot;

export function updateFolderScope(root) {
  if (root === folderRoot) return;
  folderRoot = root;
  dom.scopeFolder.disabled = !root;
  if (!root && state.searchOptions.scope === "folder") {
    setSearchScope("currentTab");
    if (state.searchOpen) runSearch();
  }
}

// ---------- Multi-File Search & Replace ----------

export function getSearchDialogMinTop() {
  const toolbarRect = dom.toolbar ? dom.toolbar.getBoundingClientRect() : null;
  const toolbarVisible =
    Boolean(dom.toolbar) &&
    !dom.toolbar.classList.contains("hidden") &&
    Boolean(toolbarRect) &&
    toolbarRect.height > 0;
  const anchorBottom = toolbarVisible
    ? toolbarRect.bottom
    : dom.menubar
      ? dom.menubar.getBoundingClientRect().bottom
      : 0;
  return Math.max(8, Math.ceil(anchorBottom) + 6);
}

export function updateSearchDialogPosition() {
  if (!state.searchOpen || !dom.searchDialog) return;
  if (state.searchDialogPos) {
    applySearchDialogPosition(state.searchDialogPos);
  } else {
    dom.searchDialog.style.top = `${getSearchDialogMinTop()}px`;
  }
}

export function clampSearchDialogPosition(left, top) {
  if (!dom.searchDialog) return { left, top };
  const rect = dom.searchDialog.getBoundingClientRect();
  const width = rect.width || 460;
  const height = rect.height || 180;
  const minTop = getSearchDialogMinTop();
  const maxLeft = Math.max(8, window.innerWidth - width - 8);
  const maxTop = Math.max(minTop, window.innerHeight - height - 8);
  return {
    left: Math.max(8, Math.min(maxLeft, left)),
    top: Math.max(minTop, Math.min(maxTop, top)),
  };
}

export function applySearchDialogPosition(pos) {
  if (!dom.searchDialog || !pos) return;
  const clamped = clampSearchDialogPosition(pos.left, pos.top);
  state.searchDialogPos = clamped;
  dom.searchDialog.style.left = `${clamped.left}px`;
  dom.searchDialog.style.top = `${clamped.top}px`;
  dom.searchDialog.style.right = "auto";
}

export function setupSearchDialogDrag() {
  if (!dom.searchDialog || !dom.searchDialogHeader) return;
  let dragging = false;
  let offsetX = 0;
  let offsetY = 0;

  dom.searchDialogHeader.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    if (e.target.closest("button, input, .scope-switch")) return;
    const rect = dom.searchDialog.getBoundingClientRect();
    dragging = true;
    offsetX = e.clientX - rect.left;
    offsetY = e.clientY - rect.top;
    dom.searchDialogHeader.setPointerCapture(e.pointerId);
    e.preventDefault();
  });

  dom.searchDialogHeader.addEventListener("pointermove", (e) => {
    if (!dragging) return;
    applySearchDialogPosition({
      left: e.clientX - offsetX,
      top: e.clientY - offsetY,
    });
  });

  const endDrag = (e) => {
    if (!dragging) return;
    dragging = false;
    try {
      dom.searchDialogHeader.releasePointerCapture(e.pointerId);
    } catch {
      // ignore
    }
  };

  dom.searchDialogHeader.addEventListener("pointerup", endDrag);
  dom.searchDialogHeader.addEventListener("pointercancel", endDrag);

  window.addEventListener("resize", updateSearchDialogPosition);
}

function readSingleLineSelection() {
  if (!hooks.getEditorView()) return null;
  const sel = hooks.getEditorView().state.selection.main;
  if (sel.empty) return null;
  const selected = hooks.getEditorView().state.sliceDoc(sel.from, sel.to);
  if (selected.includes("\n") || selected.length > 120) return null;
  return selected;
}

export function openSearchPanel(scope = null, focusTarget = "search") {
  state.searchOpen = true;
  dom.searchDialog.classList.remove("hidden");
  dom.btnSearch.classList.add("active");

  updateSearchDialogPosition();

  if (focusTarget === "replace" && state.searchOptions.scope === "folder") {
    setSearchScope("currentTab");
  } else if (scope) {
    setSearchScope(scope);
  }

  const selected = readSingleLineSelection();
  if (focusTarget === "replace") {
    if (selected && !dom.searchInput.value) {
      dom.searchInput.value = selected;
      state.searchOptions.query = selected;
    }
    dom.replaceInput.focus();
    dom.replaceInput.select();
  } else {
    if (selected) {
      dom.searchInput.value = selected;
      state.searchOptions.query = selected;
    }
    dom.searchInput.focus();
    dom.searchInput.select();
  }

  if (dom.searchInput.value) {
    runSearch();
  }
}

function clearSearchDebounce() {
  clearTimeout(state.searchDebounceTimer);
  state.searchDebounceTimer = null;
}

function cancelFolderSearch() {
  clearSearchDebounce();
  invoke("cancel_folder_search").catch(() => {});
}

function cancelNavigation() {
  navSeq++;
  pendingNav = null;
  requestedMatchIndex = null;
}

export function closeSearchPanel() {
  navCancelledByClose = true;
  cancelNavigation();
  const searchPending = completedSearchSeq !== searchSeq;
  if (searchPending) searchSeq++;
  if (searchPending && state.searchOptions.scope === "folder") cancelFolderSearch();
  else clearSearchDebounce();
  state.searchOpen = false;
  dom.searchDialog.classList.add("hidden");
  dom.btnSearch.classList.remove("active");
  hooks.focusEditor();
}

function optionsAreCurrent(options) {
  const current = state.searchOptions;
  return options !== null && options.query === dom.searchInput.value &&
    options.query === current.query && options.scope === current.scope &&
    options.caseSensitive === current.caseSensitive && options.wholeWord === current.wholeWord &&
    options.useRegex === current.useRegex;
}

function resultsAreCurrent() {
  return completedSearchSeq === searchSeq && optionsAreCurrent(completedOptions) &&
    (completedOptions.scope !== "currentTab" || state.workspace.activeTabId === lastSearchActiveTabId);
}

export async function stepSearchMatch(delta) {
  if (state.searchDebounceTimer || !resultsAreCurrent()) {
    clearSearchDebounce();
    await runSearch({ jumpFirst: true });
    return;
  }
  const matches = state.searchMatches;
  if (matches.length === 0) {
    if (dom.searchInput.value) {
      await runSearch({ jumpFirst: true });
    }
    return;
  }
  const base = navInFlight && requestedMatchIndex !== null ? requestedMatchIndex : state.activeMatchIndex;
  const next = base < 0 ? (delta > 0 ? 0 : matches.length - 1) : base + delta;
  await jumpToMatch(next, true);
}

function invalidateResults() {
  cancelNavigation();
  searchSeq++;
  state.searchMatches = [];
  state.activeMatchIndex = -1;
  state.searchTruncated = false;
  state.searchTotalMatches = 0;
  if (dom.searchResults) renderSearchResults();
}

export function onActiveTabChanged() {
  if (state.searchOptions.scope === "currentTab") invalidateResults();
}

export function setSearchScope(scope) {
  if (scope === "folder" && dom.scopeFolder.disabled) return;
  if (scope !== state.searchOptions.scope) {
    if (state.searchOptions.scope === "folder") cancelFolderSearch();
    invalidateResults();
  }
  state.searchOptions.scope = scope;
  dom.scopeCurrent.classList.toggle("active", scope === "currentTab");
  dom.scopeAll.classList.toggle("active", scope === "allOpenTabs");
  dom.scopeFolder.classList.toggle("active", scope === "folder");
  dom.replaceRow.classList.toggle("hidden", scope === "folder");
  dom.btnReplaceOne.disabled = dom.btnReplaceAll.disabled = scope === "folder";
}

export function toggleSearchOption(key, buttonEl) {
  state.searchOptions[key] = !state.searchOptions[key];
  buttonEl.setAttribute("aria-pressed", String(state.searchOptions[key]));
  runSearch();
}

export function renderSearchResults() {
  const matches = state.searchMatches;
  dom.searchResults.textContent = "";
  dom.searchTruncated.classList.toggle("hidden", !state.searchTruncated);
  const total = state.searchTruncated && state.searchTotalMatches > matches.length
    ? `${matches.length} (${state.searchTotalMatches})`
    : matches.length;

  if (matches.length === 0) {
    dom.searchResults.classList.add("hidden");
    dom.searchSummary.textContent = `0 / ${total}`;
    return;
  }

  const tabCount = new Set(matches.map((m) => m.tabId)).size;
  const currentNum = state.activeMatchIndex >= 0 ? state.activeMatchIndex + 1 : 0;
  dom.searchSummary.textContent =
    state.searchOptions.scope === "allOpenTabs"
      ? t("search.summaryAll", { current: currentNum, total, tabs: tabCount })
      : `${currentNum} / ${total}`;

  // Unopened files all have null tab IDs.
  const groups = new Map();
  matches.forEach((m, index) => {
    const key = m.filePath ?? m.tabId;
    if (!groups.has(key)) {
      groups.set(key, { title: m.relPath ?? m.tabTitle, items: [] });
    }
    groups.get(key).items.push({ match: m, index });
  });

  const frag = document.createDocumentFragment();
  for (const [, group] of groups) {
    const header = document.createElement("div");
    header.className = "result-group-header";

    const nameSpan = document.createElement("span");
    nameSpan.textContent = group.title;
    nameSpan.title = group.title;
    header.appendChild(nameSpan);

    const countSpan = document.createElement("span");
    countSpan.textContent = t("search.groupCount", { count: group.items.length });
    header.appendChild(countSpan);

    frag.appendChild(header);

    for (const { match, index } of group.items) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "result-item" + (index === state.activeMatchIndex ? " active" : "");
      btn.dataset.index = String(index);

      const loc = document.createElement("span");
      loc.className = "result-loc";
      loc.textContent = `${match.line}:${match.col ?? match.column}`;
      btn.appendChild(loc);

      const snippet = document.createElement("span");
      snippet.className = "result-snippet";
      const lineText = match.lineText || " ";
      const lineStart = Number.isInteger(match.lineUtf16Start)
        ? match.lineUtf16Start
        : -1;
      const lineEnd = Number.isInteger(match.lineUtf16End)
        ? match.lineUtf16End
        : -1;
      if (lineStart >= 0 && lineEnd > lineStart && lineEnd <= lineText.length) {
        const before = lineText.slice(0, lineStart);
        const hit = lineText.slice(lineStart, lineEnd);
        const after = lineText.slice(lineEnd);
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
  updateSearchDialogPosition();

  const activeEl = dom.searchResults.querySelector(".result-item.active");
  if (activeEl) {
    activeEl.scrollIntoView({ block: "nearest" });
  }
}

export async function runSearch({ jumpFirst = false } = {}) {
  cancelNavigation();
  const seq = ++searchSeq;
  if (dom.searchInput.value) {
    if (!(await hooks.flushPendingEdit()) || seq !== searchSeq) return;
  }
  state.searchOptions.query = dom.searchInput.value;
  const options = { ...state.searchOptions };
  const { scope, query, caseSensitive, wholeWord, useRegex } = options;
  const activeTabId = state.workspace.activeTabId;
  const stillCurrent = () => seq === searchSeq && optionsAreCurrent(options) &&
    (scope !== "currentTab" || activeTabId === state.workspace.activeTabId);
  state.searchTruncated = false;
  state.searchTotalMatches = 0;

  if (!state.searchOptions.query) {
    if (scope === "folder") cancelFolderSearch();
    state.searchMatches = [];
    state.activeMatchIndex = -1;
    completedSearchSeq = seq;
    completedOptions = options;
    lastSearchActiveTabId = activeTabId;
    dom.searchError.classList.add("hidden");
    dom.searchError.textContent = "";
    renderSearchResults();
    return;
  }

  try {
    const result = scope === "folder"
      ? await invoke("search_in_folder", { query, caseSensitive, wholeWord, useRegex })
      : await invoke("search_documents", { options });
    if (!stillCurrent()) return;
    const { matches, totalMatches, truncated } = result;
    if (scope === "currentTab" && matches.some(match => match.tabId !== activeTabId)) return;
    state.searchTruncated = Boolean(truncated);
    state.searchTotalMatches = totalMatches ?? matches.length;
    dom.searchError.classList.add("hidden");
    dom.searchError.textContent = "";
    state.searchMatches = matches;
    state.activeMatchIndex = jumpFirst ? -1 : (matches.length > 0 ? 0 : -1);
    completedSearchSeq = seq;
    completedOptions = options;
    lastSearchActiveTabId = activeTabId;
    renderSearchResults();
    if (jumpFirst && matches.length > 0) {
      await jumpToMatch(0, false);
    }
  } catch (err) {
    if (!stillCurrent()) return;
    state.searchMatches = [];
    state.activeMatchIndex = -1;
    dom.searchError.textContent = String(err);
    dom.searchError.classList.remove("hidden");
    renderSearchResults();
  }
}

function hashUtf16(text) {
  let hash = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) {
    hash = Math.imul(hash ^ text.charCodeAt(i), 0x01000193);
  }
  return hash >>> 0;
}

function isUtf16Boundary(text, offset) {
  if (!Number.isInteger(offset) || offset < 0 || offset > text.length) return false;
  const prev = text.charCodeAt(offset - 1);
  const next = text.charCodeAt(offset);
  return !(prev >= 0xd800 && prev <= 0xdbff && next >= 0xdc00 && next <= 0xdfff);
}

function sameFilePath(a, b) {
  const windows = /^(?:\\\\\?\\|[A-Za-z]:[\\/]|\\\\)/;
  if (!windows.test(a) || !windows.test(b)) return a === b;
  function norm(path) {
    return path.replace(/^\\\\\?\\/, "").replace(/\\/g, "/").toLowerCase();
  }
  return norm(a) === norm(b);
}

export async function jumpToMatch(index, shouldFocusEditor = true) {
  const matches = state.searchMatches;
  if (!matches.length) return;
  const wrapped = ((index % matches.length) + matches.length) % matches.length;
  requestedMatchIndex = wrapped;
  const token = ++navSeq;
  navCancelledByClose = false;
  pendingNav = { wrapped, shouldFocusEditor, matches, token };
  if (navInFlight) return;

  navInFlight = true;
  try {
    while (pendingNav && !navCancelledByClose) {
      const target = pendingNav;
      const { matches, token } = target;
      pendingNav = null;
      if (!resultsAreCurrent() || matches !== state.searchMatches) break;
      const match = matches[target.wrapped];
      const prevActiveTabId = state.workspace.activeTabId;

      try {
        if (match.tabId != null) {
          const tab = state.workspace.tabs.find((t) => t.id === match.tabId);
          if (!tab || (match.filePath && !sameFilePath(tab.path, match.filePath))) {
            if (!match.filePath) {
              await runSearch();
              break;
            }
            for (const item of matches) {
              if (item.filePath === match.filePath) item.tabId = null;
            }
          }
        }
        if (match.tabId == null) {
          if (!(await hooks.flushPendingEdit())) return;
          if (token !== navSeq || !resultsAreCurrent()) continue;
          const seq = hooks.beginWorkspaceMutation();
          const ws = await invoke("open_folder_file", { targetPath: match.filePath });
          for (const item of matches) {
            if (item.filePath === match.filePath) item.tabId = ws.activeTabId;
          }
          // A queued jump must start from the backend's complete post-open workspace.
          if (pendingNav) {
            hooks.applyWorkspace(ws, { seq });
            continue;
          }
          if (token !== navSeq && prevActiveTabId != null && ws.activeTabId !== prevActiveTabId &&
              ws.tabs.some(tab => tab.id === prevActiveTabId)) {
            await restoreActiveTab(prevActiveTabId);
            continue;
          }
          if (!hooks.applyWorkspace(ws, { seq })) continue;
        } else if (match.tabId !== prevActiveTabId) {
          const ok = await hooks.handleSelectTab(match.tabId, { fromSearch: true });
          if (!ok || pendingNav) continue;
          if (token !== navSeq && prevActiveTabId != null && state.workspace.activeTabId !== prevActiveTabId) {
            await restoreActiveTab(prevActiveTabId);
            continue;
          }
        }
      } catch (err) {
        setStatusMessage(t("folder.error", { err }), true);
        continue;
      }

      if (token !== navSeq || pendingNav || matches !== state.searchMatches || !resultsAreCurrent()) continue;
      state.activeMatchIndex = target.wrapped;
      await selectMatch(match, target.shouldFocusEditor);
    }
  } finally {
    navInFlight = false;
    requestedMatchIndex = null;
  }
}

async function restoreActiveTab(tabId) {
  if (!(await hooks.flushPendingEdit())) return;
  const seq = hooks.beginWorkspaceMutation();
  const restored = await invoke("set_active_tab", { tabId });
  hooks.applyWorkspace(restored, { seq });
}

function selectMatch(match, shouldFocusEditor) {
  if (state.viewMode === "preview") {
    hooks.setViewMode("split");
  }

  const view = hooks.getEditorView();
  if (view) {
    const doc = view.state.doc;
    let anchor = Math.max(0, Math.min(doc.length, match.utf16Start));
    let head = Math.max(0, Math.min(doc.length, match.utf16End));
    let stale = false;
    if (state.searchOptions.scope === "folder") {
      const editorText = hooks.getEditorText();
      stale = editorText.length !== match.docUtf16Len ||
        hashUtf16(editorText) !== match.docHash ||
        !isUtf16Boundary(editorText, match.utf16Start) ||
        !isUtf16Boundary(editorText, match.utf16End) ||
        match.utf16Start > match.utf16End;
      if (stale) {
        const line = Number.isInteger(match.line) ? match.line : 1;
        anchor = doc.line(Math.max(1, Math.min(doc.lines, line))).from;
        head = anchor;
      }
    }
    view.dispatch({
      selection: { anchor, head },
      effects: EditorView.scrollIntoView(anchor, { y: "center" }),
    });
    hooks.updateCursorAndCounts();
    if (shouldFocusEditor) {
      view.focus();
    }
    if (stale) return runSearch();
  }
  renderSearchResults();
}

export async function handleReplaceOne() {
  if (state.replaceInFlight || state.searchOptions.scope === "folder") return;
  state.replaceInFlight = true;

  try {
    const hadPendingEdit = Boolean(state.editDebounceTimer || state.editFlushPromise);
    const hadPendingSearch = Boolean(state.searchDebounceTimer);
    if (state.searchDebounceTimer) {
      clearTimeout(state.searchDebounceTimer);
      state.searchDebounceTimer = null;
    }

    if (!(await hooks.flushPendingEdit())) return;

    if (hadPendingEdit || hadPendingSearch || !resultsAreCurrent() || state.searchMatches.length === 0) {
      await runSearch();
      if (!resultsAreCurrent() || state.searchMatches.length === 0) return;
    }

    let idx = state.activeMatchIndex >= 0 ? state.activeMatchIndex : 0;
    let match = state.searchMatches[idx];
    if (!match) return;

    const tabSummary = state.workspace.tabs.find((t) => t.id === match.tabId);
    if (tabSummary && tabSummary.revision !== match.tabRevision) {
      await runSearch();
      if (!resultsAreCurrent() || state.searchMatches.length === 0) return;
      idx = state.activeMatchIndex >= 0 ? state.activeMatchIndex : 0;
      match = state.searchMatches[idx];
      if (!match) return;
    }

    if (!resultsAreCurrent() || state.searchOptions.scope === "folder" || match.filePath) return;
    const seq = hooks.beginWorkspaceMutation();
    const res = await invoke("replace_single", {
      tabId: match.tabId,
      expectedRevision: match.tabRevision,
      byteStart: match.byteStart,
      byteEnd: match.byteEnd,
      options: completedOptions,
      replacement: dom.replaceInput.value,
    });
    if (!hooks.applyWorkspace(res.workspace, { seq })) return;
    hooks.scheduleRecoverySnapshot?.(300);
    setStatusMessage(t("search.replacedOne", { title: match.tabTitle, line: match.line }));
    await runSearch();
    if (state.searchMatches.length > 0) {
      const nextIdx = Math.min(idx, state.searchMatches.length - 1);
      await jumpToMatch(nextIdx, false);
    }
  } catch (err) {
    setStatusMessage(t("search.replaceFailed", { err }), true);
    await runSearch();
  } finally {
    state.replaceInFlight = false;
  }
}

export async function handleReplaceAll() {
  if (state.replaceInFlight || state.searchOptions.scope === "folder") return;
  state.replaceInFlight = true;

  try {
    if (state.searchDebounceTimer) {
      clearTimeout(state.searchDebounceTimer);
      state.searchDebounceTimer = null;
    }
    if (!(await hooks.flushPendingEdit())) return;
    state.searchOptions.query = dom.searchInput.value;
    if (!state.searchOptions.query || state.searchOptions.scope === "folder") return;

    const seq = hooks.beginWorkspaceMutation();
    const res = await invoke("replace_all_documents", {
      options: { ...state.searchOptions },
      replacement: dom.replaceInput.value,
    });
    dom.searchError.classList.add("hidden");
    dom.searchError.textContent = "";
    const applied = hooks.applyWorkspace(res.workspace, { seq });
    if (res.totalReplacements > 0) hooks.scheduleRecoverySnapshot?.(300);
    if (Array.isArray(res.skippedTabs) && res.skippedTabs.length > 0) {
      setStatusMessage(t("search.replaceAllSkipped", {
        total: res.totalReplacements, skipped: res.skippedTabs.length,
      }), true, 7000);
    } else if (!applied) {
      return;
    } else if (res.totalReplacements === 0) {
      setStatusMessage(t("search.replaceAllNone"));
    } else {
      setStatusMessage(
        t("search.replaceAllDone", { tabs: res.affectedTabs, total: res.totalReplacements })
      );
    }
    if (applied) await runSearch();
  } catch (err) {
    dom.searchError.textContent = String(err);
    dom.searchError.classList.remove("hidden");
  } finally {
    state.replaceInFlight = false;
  }
}


export function bindSearchEvents() {
  dom.scopeCurrent.addEventListener("click", () => {
    setSearchScope("currentTab");
    runSearch();
  });
  dom.scopeAll.addEventListener("click", () => {
    setSearchScope("allOpenTabs");
    runSearch();
  });
  dom.scopeFolder.addEventListener("click", () => {
    setSearchScope("folder");
    runSearch();
  });
  dom.optCase.addEventListener("click", () => toggleSearchOption("caseSensitive", dom.optCase));
  dom.optWord.addEventListener("click", () => toggleSearchOption("wholeWord", dom.optWord));
  dom.optRegex.addEventListener("click", () => toggleSearchOption("useRegex", dom.optRegex));

  dom.searchInput.addEventListener("input", () => {
    if (!dom.searchInput.value && state.searchOptions.scope === "folder") {
      runSearch();
      return;
    }
    if (state.searchDebounceTimer) clearTimeout(state.searchDebounceTimer);
    state.searchDebounceTimer = setTimeout(() => {
      state.searchDebounceTimer = null;
      runSearch();
    }, 120);
  });

  dom.searchInput.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      stepSearchMatch(e.shiftKey ? -1 : 1);
    }
  });

  dom.btnSearchPrev.addEventListener("click", () => stepSearchMatch(-1));
  dom.btnSearchNext.addEventListener("click", () => stepSearchMatch(1));
  dom.btnCloseSearch.addEventListener("click", closeSearchPanel);
  dom.btnReplaceOne.addEventListener("click", handleReplaceOne);
  dom.btnReplaceAll.addEventListener("click", handleReplaceAll);
}
