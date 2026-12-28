// leafmark — Modals, Go To Line, Display Settings & i18n Refresh (ES Module)
import { EditorView } from "../vendor/codemirror-bundle.js";
import { isPreviewableFilePath } from "./editor.js";
import { suspendExportDraft } from "./export.js";
import {
  normalizeLanguage,
  setLanguage,
  getLanguage,
  t,
  applyI18nToDom,
} from "../i18n.js";
import {
  state,
  invalidateMarkdownPreview,
  dom,
  invoke,
  DISPLAY_PREFS_KEY,
  DEFAULT_DISPLAY_PREFS,
  setStatusMessage,
  safeCssFontFamily,
  clampNumber,
  setMenuItemChecked,
} from "./state.js";

let hooks = {
  getEditorView: () => null,
  focusEditor: () => {},
  getEditorText: () => "",
  requestEditorMeasure: () => {},
  reconfigureWordWrap: () => {},
  reconfigureSpellcheck: () => {},
  reconfigurePlaceholder: () => {},
  renderOutline: () => {},
  renderFolder: () => {},
  renderTabs: () => {},
  renderLargeFileBanner: () => {},
  renderExternalChangeBanner: () => {},
  renderSearchResults: () => {},
  renderInstalledThemes: () => {},
  updateToolbarForActiveTab: () => {},
  updateCursorAndCounts: () => {},
  applyWorkspace: () => {},
  flushPendingEdit: async () => {},
  closeExportModal: () => {},
  closeThemeModal: () => {},
  applyLockedExportFormat: () => {},
  populateExportStyleSelect: () => {},
  refreshPreview: () => {},
  syncPreviewToEditor: () => {},
  updateSearchDialogPosition: () => {},
  scheduleRecoverySnapshot: () => {},
};

export function initModals(deps = {}) {
  hooks = { ...hooks, ...deps };
}

export function setViewMode(mode, { isUserAction = false } = {}) {
  if (state.viewMode !== mode) invalidateMarkdownPreview();
  state.viewMode = mode;
  if (isUserAction) {
    state.preferredViewMode = mode;
  }
  dom.workspace.classList.remove("mode-edit", "mode-split", "mode-preview");
  dom.workspace.classList.add(`mode-${mode}`);
  for (const btn of dom.modeButtons) {
    btn.classList.toggle("active", btn.dataset.mode === mode);
  }
  for (const item of dom.miModeButtons) {
    setMenuItemChecked(item, item.dataset.mode === mode);
  }
  if (mode === "split") {
    applySplitRatio(state.splitRatio);
    if (state.displayPrefs.scrollSync) {
      requestAnimationFrame(() => {
        if (state.viewMode === "split" && state.displayPrefs.scrollSync) {
          hooks.syncPreviewToEditor();
        }
      });
    }
  }
  const active = state.workspace.activeTab;
  if (active && active.isLargeFile && !active.readOnly && (mode === "split" || mode === "preview")) {
    hooks.refreshPreview(hooks.getEditorText());
  }
  hooks.requestEditorMeasure();
}

export function applySplitRatio(ratio) {
  const clamped = Math.max(0.2, Math.min(0.8, ratio));
  state.splitRatio = clamped;
  dom.editorPane.style.flexBasis = `${(clamped * 100).toFixed(2)}%`;
  hooks.requestEditorMeasure();
}


export function loadDisplayPrefs() {
  let raw = null;
  try {
    raw = localStorage.getItem(DISPLAY_PREFS_KEY);
  } catch {
    raw = null;
  }
  if (!raw) return { ...DEFAULT_DISPLAY_PREFS };
  try {
    const parsed = JSON.parse(raw);
    return {
      language: normalizeLanguage(parsed.language),
      wordWrap: typeof parsed.wordWrap === "boolean" ? parsed.wordWrap : DEFAULT_DISPLAY_PREFS.wordWrap,
      spellcheck: parsed.spellcheck === true,
      scrollSync: typeof parsed.scrollSync === "boolean" ? parsed.scrollSync : DEFAULT_DISPLAY_PREFS.scrollSync,
      outlineOpen: typeof parsed.outlineOpen === "boolean" ? parsed.outlineOpen : DEFAULT_DISPLAY_PREFS.outlineOpen,
      lastFolderPath: typeof parsed.lastFolderPath === "string" ? parsed.lastFolderPath : null,
      showFolderSidebar: parsed.showFolderSidebar === true,
      showToolbar: typeof parsed.showToolbar === "boolean" ? parsed.showToolbar : DEFAULT_DISPLAY_PREFS.showToolbar,
      restoreSession: typeof parsed.restoreSession === "boolean" ? parsed.restoreSession : DEFAULT_DISPLAY_PREFS.restoreSession,
      zoomPercent: Math.round(clampNumber(parsed.zoomPercent, 70, 220, DEFAULT_DISPLAY_PREFS.zoomPercent) / 10) * 10,
      editorFontFamily: safeCssFontFamily(parsed.editorFontFamily) || DEFAULT_DISPLAY_PREFS.editorFontFamily,
      editorFontSizePx: Math.round(clampNumber(parsed.editorFontSizePx, 11, 28, DEFAULT_DISPLAY_PREFS.editorFontSizePx)),
      editorLineHeight: clampNumber(parsed.editorLineHeight, 1.1, 2.5, DEFAULT_DISPLAY_PREFS.editorLineHeight),
      previewFontFamily: safeCssFontFamily(parsed.previewFontFamily) || DEFAULT_DISPLAY_PREFS.previewFontFamily,
      previewFontSizePx: Math.round(clampNumber(parsed.previewFontSizePx, 11, 28, DEFAULT_DISPLAY_PREFS.previewFontSizePx)),
      previewLineHeight: clampNumber(parsed.previewLineHeight, 1.1, 2.5, DEFAULT_DISPLAY_PREFS.previewLineHeight),
      previewParagraphSpacingEm: clampNumber(parsed.previewParagraphSpacingEm, 0.2, 2.5, DEFAULT_DISPLAY_PREFS.previewParagraphSpacingEm),
    };
  } catch {
    return { ...DEFAULT_DISPLAY_PREFS };
  }
}

let displayPrefsSaveTimer = null;

function toBackendFontValue(fontFamily, defaultStack) {
  if (typeof fontFamily !== "string") return "system";
  const trimmed = fontFamily.trim();
  if (!trimmed || trimmed === "system" || trimmed === defaultStack) return "system";
  return safeCssFontFamily(trimmed) || "system";
}

function fromBackendFontValue(fontValue, defaultStack) {
  if (typeof fontValue !== "string") return defaultStack;
  const trimmed = fontValue.trim();
  if (!trimmed || trimmed === "system") return defaultStack;
  return safeCssFontFamily(trimmed) || defaultStack;
}

function toBackendDisplayPrefs(prefs) {
  return {
    language: normalizeLanguage(prefs.language),
    wordWrap: Boolean(prefs.wordWrap),
    spellcheck: Boolean(prefs.spellcheck),
    scrollSync: Boolean(prefs.scrollSync),
    outlineOpen: Boolean(prefs.outlineOpen),
    showFolderSidebar: prefs.showFolderSidebar,
    showToolbar: typeof prefs.showToolbar === "boolean" ? prefs.showToolbar : DEFAULT_DISPLAY_PREFS.showToolbar,
    restoreSession: typeof prefs.restoreSession === "boolean" ? prefs.restoreSession : DEFAULT_DISPLAY_PREFS.restoreSession,
    zoom: Math.round(clampNumber(prefs.zoomPercent, 70, 220, DEFAULT_DISPLAY_PREFS.zoomPercent)),
    editorFont: toBackendFontValue(prefs.editorFontFamily, DEFAULT_DISPLAY_PREFS.editorFontFamily),
    editorFontSizePx: Math.round(clampNumber(prefs.editorFontSizePx, 11, 28, DEFAULT_DISPLAY_PREFS.editorFontSizePx)),
    editorLineHeight: clampNumber(prefs.editorLineHeight, 1.1, 2.5, DEFAULT_DISPLAY_PREFS.editorLineHeight),
    previewFont: toBackendFontValue(prefs.previewFontFamily, DEFAULT_DISPLAY_PREFS.previewFontFamily),
    previewFontSizePx: Math.round(clampNumber(prefs.previewFontSizePx, 11, 28, DEFAULT_DISPLAY_PREFS.previewFontSizePx)),
    previewLineHeight: clampNumber(prefs.previewLineHeight, 1.1, 2.5, DEFAULT_DISPLAY_PREFS.previewLineHeight),
    previewParagraphSpacingEm: clampNumber(prefs.previewParagraphSpacingEm, 0.2, 2.5, DEFAULT_DISPLAY_PREFS.previewParagraphSpacingEm),
  };
}

function fromBackendDisplayPrefs(backendPrefs, basePrefs = DEFAULT_DISPLAY_PREFS) {
  // Only omitted legacy fields inherit the cache. Invalid JSON values use factory defaults.
  const numeric = (key, min, max, value = backendPrefs[key]) =>
    clampNumber(value, min, max, value === undefined ? basePrefs[key] : DEFAULT_DISPLAY_PREFS[key]);
  return {
    language: normalizeLanguage(backendPrefs.language ?? basePrefs.language),
    wordWrap: typeof backendPrefs.wordWrap === "boolean" ? backendPrefs.wordWrap : basePrefs.wordWrap,
    spellcheck: backendPrefs.spellcheck === true,
    scrollSync: typeof backendPrefs.scrollSync === "boolean" ? backendPrefs.scrollSync : basePrefs.scrollSync,
    outlineOpen: typeof backendPrefs.outlineOpen === "boolean" ? backendPrefs.outlineOpen : basePrefs.outlineOpen,
    lastFolderPath: typeof backendPrefs.lastFolderPath === "string" ? backendPrefs.lastFolderPath : null,
    showFolderSidebar: backendPrefs.showFolderSidebar === true,
    showToolbar: typeof backendPrefs.showToolbar === "boolean" ? backendPrefs.showToolbar : basePrefs.showToolbar,
    restoreSession: typeof backendPrefs.restoreSession === "boolean" ? backendPrefs.restoreSession : basePrefs.restoreSession,
    zoomPercent: Math.round(numeric("zoomPercent", 70, 220, backendPrefs.zoom) / 10) * 10,
    editorFontFamily: fromBackendFontValue(backendPrefs.editorFont, DEFAULT_DISPLAY_PREFS.editorFontFamily),
    editorFontSizePx: Math.round(numeric("editorFontSizePx", 11, 28)),
    editorLineHeight: numeric("editorLineHeight", 1.1, 2.5),
    previewFontFamily: fromBackendFontValue(backendPrefs.previewFont, DEFAULT_DISPLAY_PREFS.previewFontFamily),
    previewFontSizePx: Math.round(numeric("previewFontSizePx", 11, 28)),
    previewLineHeight: numeric("previewLineHeight", 1.1, 2.5),
    previewParagraphSpacingEm: numeric("previewParagraphSpacingEm", 0.2, 2.5),
  };
}

export function saveDisplayPrefsCache() {
  try {
    localStorage.setItem(DISPLAY_PREFS_KEY, JSON.stringify(state.displayPrefs));
  } catch {
    // ignore storage errors
  }
}

export function persistDisplayPrefsToBackend(prefs, { immediate = false } = {}) {
  const send = () => {
    invoke("save_display_prefs", { prefs: toBackendDisplayPrefs(prefs) }).catch((err) => {
      console.warn("Failed to persist display prefs to preferences.json:", err);
    });
  };
  if (displayPrefsSaveTimer !== null) {
    clearTimeout(displayPrefsSaveTimer);
    displayPrefsSaveTimer = null;
  }
  if (immediate) {
    send();
    return;
  }
  displayPrefsSaveTimer = setTimeout(() => {
    displayPrefsSaveTimer = null;
    send();
  }, 150);
}

export async function syncDisplayPrefsFromBackend() {
  const seqBefore = state.displayPrefsUserMutationSeq;
  try {
    const res = await invoke("get_display_prefs");
    if (!res || typeof res !== "object") return;
    if (state.displayPrefsUserMutationSeq !== seqBefore) {
      persistDisplayPrefsToBackend(state.displayPrefs, { immediate: true });
      return;
    }
    if (res.exists && res.prefs) {
      state.displayPrefs = fromBackendDisplayPrefs(res.prefs, state.displayPrefs);
      saveDisplayPrefsCache();
      applyDisplayPrefs({ persist: false });
      if (state.displayModalOpen) {
        fillDisplaySettingsForm();
      }
    } else {
      persistDisplayPrefsToBackend(state.displayPrefs, { immediate: true });
    }
  } catch (err) {
    console.warn("Failed to sync display prefs from backend:", err);
  }
}

export function saveDisplayPrefs({ immediate = false } = {}) {
  state.displayPrefsUserMutationSeq += 1;
  saveDisplayPrefsCache();
  persistDisplayPrefsToBackend(state.displayPrefs, { immediate });
}

export function flushDisplayPrefsSave() {
  if (displayPrefsSaveTimer !== null) {
    clearTimeout(displayPrefsSaveTimer);
    displayPrefsSaveTimer = null;
    persistDisplayPrefsToBackend(state.displayPrefs, { immediate: true });
  }
}

export function updateLanguageMenuChecks(lang) {
  const normalized = normalizeLanguage(lang);
  for (const btn of dom.miLanguageButtons) {
    const active = btn.dataset.lang === normalized;
    btn.classList.toggle("checked", active);
    btn.setAttribute("aria-checked", String(active));
  }
  if (dom.dsLanguage && dom.dsLanguage.value !== normalized) {
    dom.dsLanguage.value = normalized;
  }
}

export function refreshHeadingInputTitles() {
  for (let level = 1; level <= 6; level += 1) {
    const sizeEl = dom[`esH${level}Size`];
    const colorEl = dom[`esH${level}Color`];
    if (sizeEl) sizeEl.title = t("export.hSizeTitle", { level });
    if (colorEl) colorEl.title = t("export.hColorTitle", { level });
  }
}

export function refreshDynamicI18n() {
  if (state.aboutModalOpen) renderAboutVersion();
  hooks.renderFolder();
  if (dom.miToggleThemeLabel) {
    dom.miToggleThemeLabel.textContent =
      state.theme === "dark" ? t("menu.settings.switchToLight") : t("menu.settings.switchToDark");
  }
  refreshHeadingInputTitles();
  if (hooks.getEditorView()) {
    hooks.reconfigurePlaceholder(t("editor.placeholder"));
    const contentEl = hooks.getEditorView().contentDOM;
    if (contentEl) {
      contentEl.setAttribute("aria-label", t("editor.aria"));
    }
  }
  hooks.renderTabs();
  const active = state.workspace.activeTab;
  hooks.updateToolbarForActiveTab(active);
  if (!active) {
    dom.statusPath.textContent = t("status.noOpenDoc");
  } else {
    dom.statusPath.textContent = active.path || t("status.unsavedSuffix", { title: active.title });
  }
  hooks.updateCursorAndCounts();
  if (active && (active.readOnly || active.isLargeFile)) {
    if (dom.outlineList) {
      dom.outlineList.textContent = "";
      const empty = document.createElement("div");
      empty.className = "outline-empty";
      empty.textContent = t("outline.paused");
      dom.outlineList.appendChild(empty);
    }
  } else {
    hooks.renderOutline(active ? state.outlineHeadings : []);
  }
  hooks.renderLargeFileBanner(active);
  hooks.renderExternalChangeBanner();
  hooks.renderSearchResults();
  if (state.themeModalOpen) {
    hooks.renderInstalledThemes();
  }
  if (state.exportModalOpen) {
    hooks.applyLockedExportFormat?.(state.exportFormat);
    hooks.populateExportStyleSelect({ preserveDraft: state.editingExportStyleId !== null });
    if (state.exportWarnings.length > 0 && dom.exportWarnings) {
      dom.exportWarnings.textContent = `${t("export.warningsPrefix")}\n${state.exportWarnings.join("\n")}`;
    }
    if (state.editingExportStyleId !== null && dom.exportEditorTitle) {
      if (state.editingExportStyleId === "") {
        dom.exportEditorTitle.textContent = t("export.editorTitleNew");
      } else {
        const cur = state.exportStyles.find((s) => s.id === state.editingExportStyleId);
        const file = cur?.fileName || `${state.editingExportStyleId}.json`;
        dom.exportEditorTitle.textContent = t("export.editorTitleEdit", { file });
      }
    }
  }
}

export function setAppLanguage(lang, { persist = true, immediate = true } = {}) {
  const normalized = normalizeLanguage(lang);
  state.displayPrefs.language = normalized;
  setLanguage(normalized);
  document.documentElement.lang = normalized;
  applyI18nToDom();
  updateLanguageMenuChecks(normalized);
  refreshDynamicI18n();
  if (persist) {
    saveDisplayPrefs({ immediate });
  }
}

export function applyDisplayPrefs({ persist = true, immediate = false, forceI18n = false } = {}) {
  const prefs = state.displayPrefs;
  const lang = normalizeLanguage(prefs.language);
  const langChanged = forceI18n || lang !== getLanguage();
  prefs.language = lang;
  if (langChanged) {
    setLanguage(lang);
    document.documentElement.lang = lang;
    applyI18nToDom();
    updateLanguageMenuChecks(lang);
  }

  const scale = prefs.zoomPercent / 100;
  const htmlRoot = dom.htmlPreviewFrame?.contentDocument?.documentElement;
  if (htmlRoot) htmlRoot.style.zoom = String(scale);
  const editorFontSize = `${(prefs.editorFontSizePx * scale).toFixed(2)}px`;
  const previewFontSize = `${(prefs.previewFontSizePx * scale).toFixed(2)}px`;

  const editorLineHeight = clampNumber(prefs.editorLineHeight, 1.1, 2.5, DEFAULT_DISPLAY_PREFS.editorLineHeight);
  const previewLineHeight = clampNumber(prefs.previewLineHeight, 1.1, 2.5, DEFAULT_DISPLAY_PREFS.previewLineHeight);
  const previewParagraphSpacingEm = clampNumber(
    prefs.previewParagraphSpacingEm,
    0.2,
    2.5,
    DEFAULT_DISPLAY_PREFS.previewParagraphSpacingEm
  );

  document.documentElement.style.setProperty("--editor-font-family", prefs.editorFontFamily);
  document.documentElement.style.setProperty("--editor-font-size", editorFontSize);
  document.documentElement.style.setProperty("--editor-line-height", String(editorLineHeight));
  document.documentElement.style.setProperty("--preview-font-family", prefs.previewFontFamily);
  document.documentElement.style.setProperty("--preview-font-size", previewFontSize);
  document.documentElement.style.setProperty("--preview-line-height", String(previewLineHeight));
  document.documentElement.style.setProperty("--preview-paragraph-spacing", `${previewParagraphSpacingEm}em`);

  dom.editorPane.classList.toggle("no-wrap", !prefs.wordWrap);
  dom.toolbar?.classList.toggle("hidden", !prefs.showToolbar);
  setMenuItemChecked(dom.miWordWrap, prefs.wordWrap);
  setMenuItemChecked(dom.miSpellcheck, prefs.spellcheck);
  dom.dsSpellcheck.checked = prefs.spellcheck;
  setMenuItemChecked(dom.miScrollSync, prefs.scrollSync);
  applyOutlineVisibility();
  setMenuItemChecked(dom.miFolderSidebar, prefs.showFolderSidebar);
  dom.folderSidebar.classList.toggle("hidden", !prefs.showFolderSidebar);
  setMenuItemChecked(dom.miShowToolbar, prefs.showToolbar);
  if (dom.statusZoom) {
    dom.statusZoom.textContent = `${prefs.zoomPercent}%`;
  }
  if (persist) {
    saveDisplayPrefs({ immediate });
  }
  if (hooks.getEditorView()) {
    hooks.reconfigureWordWrap(prefs.wordWrap);
    hooks.reconfigureSpellcheck(prefs.spellcheck);
    if (prefs.wordWrap) {
      hooks.getEditorView().scrollDOM.scrollLeft = 0;
    }
  }
  hooks.requestEditorMeasure();
  if (state.searchOpen) {
    hooks.updateSearchDialogPosition();
  }
  if (langChanged) {
    refreshDynamicI18n();
  }
}

export function setWordWrap(enabled) {
  state.displayPrefs.wordWrap = Boolean(enabled);
  if (dom.dsWordWrap) dom.dsWordWrap.checked = state.displayPrefs.wordWrap;
  applyDisplayPrefs({ immediate: true });
}

export function setSpellcheck(enabled) {
  state.displayPrefs.spellcheck = Boolean(enabled);
  applyDisplayPrefs({ immediate: true });
}

export function setScrollSync(enabled) {
  const prev = Boolean(state.displayPrefs.scrollSync);
  const next = Boolean(enabled);
  state.displayPrefs.scrollSync = next;
  if (dom.dsScrollSync) dom.dsScrollSync.checked = next;
  applyDisplayPrefs({ persist: true, immediate: true });
  if (!prev && next && state.viewMode === "split") {
    hooks.syncPreviewToEditor();
  }
}

export function applyOutlineVisibility(previewable = isPreviewableFilePath(state.workspace.activeTab?.path)) {
  const visible = state.displayPrefs.outlineOpen && previewable;
  dom.outlinePane?.classList.toggle("hidden", !visible);
  setMenuItemChecked(dom.miOutline, visible);
  if (dom.miOutline) dom.miOutline.disabled = !previewable;
  if (dom.btnOutline) {
    dom.btnOutline.disabled = !previewable;
    dom.btnOutline.classList.toggle("active", visible);
    dom.btnOutline.setAttribute("aria-pressed", String(visible));
  }
}

export function setOutlineOpen(enabled) {
  state.displayPrefs.outlineOpen = Boolean(enabled);
  applyDisplayPrefs({ persist: true, immediate: true });
  hooks.requestEditorMeasure();
  if (state.displayPrefs.outlineOpen) {
    hooks.renderOutline(state.outlineHeadings);
  }
}

export function setShowToolbar(enabled) {
  state.displayPrefs.showToolbar = Boolean(enabled);
  if (dom.dsShowToolbar) dom.dsShowToolbar.checked = state.displayPrefs.showToolbar;
  applyDisplayPrefs({ persist: true, immediate: true });
}

export function setZoomPercent(nextPercent, { immediate = false } = {}) {
  const clamped = Math.max(70, Math.min(220, Math.round(nextPercent / 10) * 10));
  state.displayPrefs.zoomPercent = clamped;
  if (dom.dsZoomPercent) dom.dsZoomPercent.value = String(clamped);
  applyDisplayPrefs({ immediate });
  setStatusMessage(t("status.zoomChanged", { percent: clamped }), false, 1800);
}

export function adjustZoom(delta) {
  setZoomPercent(state.displayPrefs.zoomPercent + delta);
}

export function setDisplayStatus(msg, isError = false) {
  if (!dom.displayStatus) return;
  if (!msg) {
    dom.displayStatus.textContent = "";
    dom.displayStatus.classList.add("hidden");
    dom.displayStatus.classList.remove("error");
    return;
  }
  dom.displayStatus.textContent = msg;
  dom.displayStatus.classList.toggle("error", Boolean(isError));
  dom.displayStatus.classList.remove("hidden");
}

export function fillDisplaySettingsForm() {
  const p = state.displayPrefs;
  if (dom.dsLanguage) dom.dsLanguage.value = normalizeLanguage(p.language);
  dom.dsEditorFont.value = p.editorFontFamily;
  dom.dsEditorSize.value = String(p.editorFontSizePx);
  if (dom.dsEditorLineHeight) dom.dsEditorLineHeight.value = String(p.editorLineHeight);
  dom.dsPreviewFont.value = p.previewFontFamily;
  dom.dsPreviewSize.value = String(p.previewFontSizePx);
  if (dom.dsPreviewLineHeight) dom.dsPreviewLineHeight.value = String(p.previewLineHeight);
  if (dom.dsPreviewParagraphSpacing) dom.dsPreviewParagraphSpacing.value = String(p.previewParagraphSpacingEm);
  dom.dsZoomPercent.value = String(p.zoomPercent);
  dom.dsWordWrap.checked = p.wordWrap;
  dom.dsSpellcheck.checked = p.spellcheck;
  if (dom.dsScrollSync) dom.dsScrollSync.checked = p.scrollSync;
  if (dom.dsShowToolbar) dom.dsShowToolbar.checked = Boolean(p.showToolbar);
  if (dom.dsRestoreSession) dom.dsRestoreSession.checked = Boolean(p.restoreSession);
}

export function openDisplayModal() {
  if (state.modalOpen || state.gotoLineOpen) return;
  if (state.themeModalOpen) hooks.closeThemeModal();
  hooks.closeExportModal();
  if (state.aboutModalOpen) closeAboutModal();
  state.displayModalOpen = true;
  setDisplayStatus("");
  fillDisplaySettingsForm();
  dom.displayModalBackdrop.classList.remove("hidden");
  dom.dsEditorFont.focus();
}

export function closeDisplayModal() {
  fillDisplaySettingsForm();
  flushDisplayPrefsSave();
  state.displayModalOpen = false;
  dom.displayModalBackdrop.classList.add("hidden");
  hooks.focusEditor();
}

let aboutVersionLoadSeq = 0;
let aboutVersion = { status: "loading" };
let previousActiveElement = null;

function cycleAboutFocus(event) {
  if (!state.aboutModalOpen || event.key !== "Tab") return;
  event.preventDefault();
  const buttons = [dom.btnCloseAboutModal, dom.btnAboutClose].filter(
    button => button && !button.disabled && !button.hidden
  );
  const index = buttons.indexOf(document.activeElement);
  const next = event.shiftKey
    ? (index <= 0 ? buttons.length - 1 : index - 1)
    : (index + 1) % buttons.length;
  buttons[next]?.focus();
}

function renderAboutVersion() {
  if (!dom.aboutVersion) return;
  dom.aboutVersion.textContent = aboutVersion.status === "available"
    ? `v${aboutVersion.value}`
    : t(aboutVersion.status === "loading" ? "about.versionLoading" : "about.versionUnavailable");
}

export async function openAboutModal() {
  if (state.modalOpen) return;
  if (!state.aboutModalOpen) previousActiveElement = document.activeElement;
  closeGotoLineDialog({ restoreFocus: false });
  if (state.themeModalOpen) hooks.closeThemeModal();
  hooks.closeExportModal();
  if (state.displayModalOpen) closeDisplayModal();
  const seq = ++aboutVersionLoadSeq;
  state.aboutModalOpen = true;
  aboutVersion = { status: "loading" };
  renderAboutVersion();
  dom.aboutModalBackdrop?.classList.remove("hidden");
  dom.btnAboutClose?.focus();
  const version = await invoke("get_app_version").catch(() => null);
  if (seq !== aboutVersionLoadSeq || !state.aboutModalOpen) return;
  const value = typeof version === "string" ? version.trim() : "";
  aboutVersion = value ? { status: "available", value } : { status: "unavailable" };
  renderAboutVersion();
}

export function closeAboutModal() {
  if (!state.aboutModalOpen) return;
  aboutVersionLoadSeq += 1;
  state.aboutModalOpen = false;
  dom.aboutModalBackdrop?.classList.add("hidden");
  const target = previousActiveElement === dom.miAbout
    ? dom.menuTriggers.find(button => button.dataset.menu === "help")
    : previousActiveElement;
  previousActiveElement = null;
  if (target?.isConnected && target !== document.body && !target.disabled && !target.hidden) {
    target.focus();
    if (document.activeElement === target) return;
  }
  if (state.workspace.activeTabId != null && state.viewMode !== "preview") hooks.focusEditor();
}


// ---------- Modal Helper ----------

export function showModal({ title, body, listItems = [], buttons = [] }) {
  if (state.modalOpen) {
    return Promise.resolve("cancel");
  }
  const draft = suspendExportDraft();
  // A hidden, mounted draft belongs to an outer flow (e.g. quit → Save As).
  if (!draft && state.editingExportStyleId === null) hooks.closeExportModal();
  if (state.aboutModalOpen) closeAboutModal();
  closeGotoLineDialog({ restoreFocus: false });
  if (state.themeModalOpen) hooks.closeThemeModal();
  if (state.displayModalOpen) closeDisplayModal();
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
      document.removeEventListener("keydown", onKey, true);
      if (val === "cancel") draft?.resume();
      else draft?.discard();
      resolve(val);
    };
    const onKey = (e) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopImmediatePropagation();
        cleanup("cancel");
      }
    };
    // Consume Escape before the document's Quick Open shortcut handler.
    document.addEventListener("keydown", onKey, true);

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

// ---------- Go To Line & Line Ending Toggle (Issue #22) ----------

export function openGotoLineDialog() {
  if (!hooks.getEditorView() || state.workspace.activeTabId == null) return;
  if (state.modalOpen || state.exportModalOpen || state.themeModalOpen || state.displayModalOpen || state.aboutModalOpen) {
    return;
  }
  hooks.closeExportModal();
  const doc = hooks.getEditorView().state.doc;
  const currentLine = doc.lineAt(hooks.getEditorView().state.selection.main.head).number;
  state.gotoLineOpen = true;
  dom.gotoLineLabel.textContent = t("goto.label", { max: doc.lines });
  dom.gotoLineInput.max = String(doc.lines);
  dom.gotoLineInput.value = String(currentLine);
  dom.gotoLineBackdrop.classList.remove("hidden");
  dom.gotoLineInput.focus();
  dom.gotoLineInput.select();
}

export function closeGotoLineDialog({ restoreFocus = true } = {}) {
  if (!state.gotoLineOpen) return;
  state.gotoLineOpen = false;
  dom.gotoLineBackdrop.classList.add("hidden");
  if (restoreFocus) {
    hooks.focusEditor();
  }
}

export function handleGotoLineSubmit(e) {
  e.preventDefault();
  if (!hooks.getEditorView()) {
    closeGotoLineDialog({ restoreFocus: false });
    return;
  }
  const raw = parseInt(dom.gotoLineInput.value, 10);
  if (!Number.isFinite(raw)) {
    dom.gotoLineInput.focus();
    dom.gotoLineInput.select();
    return;
  }
  const totalLines = hooks.getEditorView().state.doc.lines;
  const targetLine = Math.max(1, Math.min(totalLines, raw));
  const line = hooks.getEditorView().state.doc.line(targetLine);
  if (state.viewMode === "preview") {
    setViewMode("split");
  }
  closeGotoLineDialog({ restoreFocus: false });
  hooks.getEditorView().dispatch({
    selection: { anchor: line.from },
    effects: EditorView.scrollIntoView(line.from, { y: "center" }),
  });
  hooks.getEditorView().focus();
  hooks.updateCursorAndCounts();
}

export async function handleToggleLineEnding() {
  const active = state.workspace.activeTab;
  if (!active) return;
  if (active.readOnly) {
    setStatusMessage(t("largeFile.readOnlyNoEol"), true, 3500);
    return;
  }
  if (!(await hooks.flushPendingEdit())) return;
  const nextEol = active.lineEnding === "CRLF" ? "LF" : "CRLF";
  try {
    const seq = hooks.beginWorkspaceMutation();
    const snapshot = await invoke("set_tab_line_ending", {
      tabId: active.id,
      lineEnding: nextEol,
    });
    hooks.applyWorkspace(snapshot, { seq, preserveEditorFocus: true });
    hooks.scheduleRecoverySnapshot?.(300);
    setStatusMessage(t("status.eolChanged", { eol: nextEol }));
  } catch (err) {
    setStatusMessage(t("status.eolChangeFailed", { err }), true);
  }
}


function bindDisplayNumber(input, key, min, max, step = null) {
  if (!input) return;
  input.addEventListener("input", () => {
    if (!input.value.trim()) return;
    const value = Number(input.value);
    if (!Number.isFinite(value)) return;
    const bounded = clampNumber(value, min, max, state.displayPrefs[key]);
    state.displayPrefs[key] = step ? Math.round(bounded / step) * step : bounded;
    applyDisplayPrefs();
  });
  const normalize = () => { input.value = String(state.displayPrefs[key]); };
  input.addEventListener("change", normalize);
  input.addEventListener("blur", normalize);
}

export function bindDisplayAndGotoEvents() {
  dom.btnCloseDisplayModal.addEventListener("click", closeDisplayModal);
  dom.btnDisplayClose.addEventListener("click", closeDisplayModal);
  dom.btnDisplayReset.addEventListener("click", () => {
    state.displayPrefs = { ...DEFAULT_DISPLAY_PREFS, lastFolderPath: state.displayPrefs.lastFolderPath };
    fillDisplaySettingsForm();
    applyDisplayPrefs({ immediate: true });
    setDisplayStatus(t("display.resetDone"));
  });
  dom.dsLanguage?.addEventListener("change", () => {
    setAppLanguage(dom.dsLanguage.value, { persist: true, immediate: true });
  });
  dom.dsEditorFont.addEventListener("input", () => {
    const safe = safeCssFontFamily(dom.dsEditorFont.value);
    if (!safe) {
      setDisplayStatus(t("display.invalidEditorFont"), true);
      return;
    }
    setDisplayStatus("");
    state.displayPrefs.editorFontFamily = safe;
    applyDisplayPrefs();
  });
  bindDisplayNumber(dom.dsEditorSize, "editorFontSizePx", 11, 28, 1);
  bindDisplayNumber(dom.dsEditorLineHeight, "editorLineHeight", 1.1, 2.5);
  dom.dsPreviewFont.addEventListener("input", () => {
    const safe = safeCssFontFamily(dom.dsPreviewFont.value);
    if (!safe) {
      setDisplayStatus(t("display.invalidPreviewFont"), true);
      return;
    }
    setDisplayStatus("");
    state.displayPrefs.previewFontFamily = safe;
    applyDisplayPrefs();
  });
  bindDisplayNumber(dom.dsPreviewSize, "previewFontSizePx", 11, 28, 1);
  bindDisplayNumber(dom.dsPreviewLineHeight, "previewLineHeight", 1.1, 2.5);
  bindDisplayNumber(dom.dsPreviewParagraphSpacing, "previewParagraphSpacingEm", 0.2, 2.5);
  bindDisplayNumber(dom.dsZoomPercent, "zoomPercent", 70, 220, 10);
  dom.dsWordWrap.addEventListener("change", () => setWordWrap(dom.dsWordWrap.checked));
  dom.dsSpellcheck.addEventListener("change", () => setSpellcheck(dom.dsSpellcheck.checked));
  dom.dsScrollSync.addEventListener("change", () => setScrollSync(dom.dsScrollSync.checked));
  dom.dsShowToolbar?.addEventListener("change", () => setShowToolbar(dom.dsShowToolbar.checked));
  dom.dsRestoreSession?.addEventListener("change", () => {
    state.displayPrefs.restoreSession = Boolean(dom.dsRestoreSession.checked);
    saveDisplayPrefs({ immediate: true });
  });
  dom.statusZoom.addEventListener("click", () => setZoomPercent(100, { immediate: true }));
  dom.statusCursor?.addEventListener("click", openGotoLineDialog);
  dom.statusEol?.addEventListener("click", handleToggleLineEnding);
  dom.gotoLineForm?.addEventListener("submit", handleGotoLineSubmit);
  dom.btnGotoCancel?.addEventListener("click", () => closeGotoLineDialog());
  document.addEventListener("keydown", cycleAboutFocus, true);
  dom.btnCloseAboutModal?.addEventListener("click", closeAboutModal);
  dom.btnAboutClose?.addEventListener("click", closeAboutModal);
  dom.aboutModalBackdrop?.addEventListener("click", (e) => {
    if (e.target === dom.aboutModalBackdrop) {
      closeAboutModal();
    }
  });
  dom.gotoLineBackdrop?.addEventListener("click", (e) => {
    if (e.target === dom.gotoLineBackdrop) {
      closeGotoLineDialog();
    }
  });
}
