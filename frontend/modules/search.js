// leafmark — Multi-File Search & Replace Dialog (ES Module)
import { EditorView } from "../vendor/codemirror-bundle.js";
import { t } from "../i18n.js";
import { state, dom, invoke, escapeHtml, setStatusMessage } from "./state.js";

let hooks = {
  getEditorView: () => null,
  focusEditor: () => {},
  flushPendingEdit: async () => {},
  applyWorkspace: () => {},
  updateCursorAndCounts: () => {},
  setViewMode: () => {},
  scheduleRecoverySnapshot: () => {},
};

export function initSearch(deps = {}) {
  hooks = { ...hooks, ...deps };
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

  if (scope) {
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

export function closeSearchPanel() {
  state.searchOpen = false;
  dom.searchDialog.classList.add("hidden");
  dom.btnSearch.classList.remove("active");
  hooks.focusEditor();
}

export async function stepSearchMatch(delta) {
  if (state.searchDebounceTimer || dom.searchInput.value !== state.searchOptions.query) {
    if (state.searchDebounceTimer) {
      clearTimeout(state.searchDebounceTimer);
      state.searchDebounceTimer = null;
    }
    await runSearch({ jumpFirst: true });
    return;
  }
  if (state.searchMatches.length === 0) {
    if (dom.searchInput.value) {
      await runSearch({ jumpFirst: true });
    }
    return;
  }
  const shouldKeepSearchFocus =
    document.activeElement === dom.searchInput || document.activeElement === dom.replaceInput;
  jumpToMatch(state.activeMatchIndex + delta, !shouldKeepSearchFocus);
}

export function setSearchScope(scope) {
  state.searchOptions.scope = scope;
  dom.scopeCurrent.classList.toggle("active", scope === "currentTab");
  dom.scopeAll.classList.toggle("active", scope === "allOpenTabs");
}

export function toggleSearchOption(key, buttonEl) {
  state.searchOptions[key] = !state.searchOptions[key];
  buttonEl.setAttribute("aria-pressed", String(state.searchOptions[key]));
  runSearch();
}

export function renderSearchResults() {
  const matches = state.searchMatches;
  dom.searchResults.textContent = "";

  if (matches.length === 0) {
    dom.searchResults.classList.add("hidden");
    dom.searchSummary.textContent = "0 / 0";
    return;
  }

  const tabCount = new Set(matches.map((m) => m.tabId)).size;
  const currentNum = state.activeMatchIndex >= 0 ? state.activeMatchIndex + 1 : 0;
  dom.searchSummary.textContent =
    state.searchOptions.scope === "allOpenTabs"
      ? t("search.summaryAll", { current: currentNum, total: matches.length, tabs: tabCount })
      : `${currentNum} / ${matches.length}`;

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
      loc.textContent = `${match.line}:${match.column}`;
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
  await hooks.flushPendingEdit();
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

export async function jumpToMatch(index, shouldFocusEditor = true) {
  const matches = state.searchMatches;
  if (matches.length === 0) return;

  const wrapped = ((index % matches.length) + matches.length) % matches.length;
  state.activeMatchIndex = wrapped;
  const match = matches[wrapped];

  if (match.tabId !== state.workspace.activeTabId) {
    await hooks.flushPendingEdit();
    const seq = hooks.beginWorkspaceMutation();
    const snapshot = await invoke("set_active_tab", { tabId: match.tabId });
    if (!hooks.applyWorkspace(snapshot, { seq })) return;
  }

  if (state.viewMode === "preview") {
    hooks.setViewMode("split");
  }

  if (hooks.getEditorView()) {
    const docLen = hooks.getEditorView().state.doc.length;
    const anchor = Math.max(0, Math.min(docLen, match.utf16Start));
    const head = Math.max(0, Math.min(docLen, match.utf16End));
    hooks.getEditorView().dispatch({
      selection: { anchor, head },
      effects: EditorView.scrollIntoView(anchor, { y: "center" }),
    });
    hooks.updateCursorAndCounts();
    if (shouldFocusEditor) {
      hooks.getEditorView().focus();
    }
  }
  renderSearchResults();
}

export async function handleReplaceOne() {
  if (state.replaceInFlight) return;
  state.replaceInFlight = true;

  try {
    const hadPendingEdit = Boolean(state.editDebounceTimer || state.editFlushPromise);
    const hadPendingSearch = Boolean(state.searchDebounceTimer);
    if (state.searchDebounceTimer) {
      clearTimeout(state.searchDebounceTimer);
      state.searchDebounceTimer = null;
    }

    await hooks.flushPendingEdit();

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

    const seq = hooks.beginWorkspaceMutation();
    const res = await invoke("replace_single", {
      tabId: match.tabId,
      expectedRevision: match.tabRevision,
      byteStart: match.byteStart,
      byteEnd: match.byteEnd,
      options: { ...state.searchOptions },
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
  if (state.replaceInFlight) return;
  state.replaceInFlight = true;

  try {
    if (state.searchDebounceTimer) {
      clearTimeout(state.searchDebounceTimer);
      state.searchDebounceTimer = null;
    }
    await hooks.flushPendingEdit();
    state.searchOptions.query = dom.searchInput.value;
    if (!state.searchOptions.query) return;

    const seq = hooks.beginWorkspaceMutation();
    const res = await invoke("replace_all_documents", {
      options: { ...state.searchOptions },
      replacement: dom.replaceInput.value,
    });
    dom.searchError.classList.add("hidden");
    dom.searchError.textContent = "";
    if (!hooks.applyWorkspace(res.workspace, { seq })) return;
    hooks.scheduleRecoverySnapshot?.(300);
    if (res.totalReplacements === 0) {
      setStatusMessage(t("search.replaceAllNone"));
    } else {
      setStatusMessage(
        t("search.replaceAllDone", { tabs: res.affectedTabs, total: res.totalReplacements })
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


export function bindSearchEvents() {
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
      stepSearchMatch(e.shiftKey ? -1 : 1);
    }
  });

  dom.btnSearchPrev.addEventListener("click", () => stepSearchMatch(-1));
  dom.btnSearchNext.addEventListener("click", () => stepSearchMatch(1));
  dom.btnCloseSearch.addEventListener("click", closeSearchPanel);
  dom.btnReplaceOne.addEventListener("click", handleReplaceOne);
  dom.btnReplaceAll.addEventListener("click", handleReplaceAll);
}
