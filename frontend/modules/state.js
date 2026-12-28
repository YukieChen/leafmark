// leafmark — Shared State, DOM References & Pure Helpers (ES Module)
import { DEFAULT_LANGUAGE } from "../i18n.js";
import { createEditBuffer } from "./edit-buffer.js";

const tauriApi = window.__TAURI__;
const invoke = tauriApi?.core?.invoke
  ? (cmd, args) => tauriApi.core.invoke(cmd, args)
  : async (cmd) => {
      throw new Error(`Tauri runtime unavailable (command: ${cmd})`);
    };
const listen = tauriApi?.event?.listen
  ? (event, handler) => tauriApi.event.listen(event, handler)
  : async () => () => {};

const DISPLAY_PREFS_KEY = "leafmark.displayPrefs.v1";
export const MERMAID_EXPORT_MODE_KEY = "leafmark.mermaidExportMode";

function loadMermaidExportMode() {
  try {
    return localStorage.getItem(MERMAID_EXPORT_MODE_KEY) === "source" ? "source" : "rendered";
  } catch {
    return "rendered";
  }
}

const DEFAULT_DISPLAY_PREFS = {
  language: DEFAULT_LANGUAGE,
  wordWrap: true,
  spellcheck: false,
  scrollSync: true,
  outlineOpen: false,
  lastFolderPath: null,
  showFolderSidebar: false,
  showToolbar: true,
  restoreSession: true,
  zoomPercent: 100,
  editorFontFamily: '"Cascadia Mono", "Consolas", "Noto Sans Mono", monospace',
  editorFontSizePx: 14,
  editorLineHeight: 1.65,
  previewFontFamily: '"Microsoft JhengHei", "Noto Sans TC", "PingFang TC", sans-serif',
  previewFontSizePx: 15,
  previewLineHeight: 1.7,
  previewParagraphSpacingEm: 0.7,
};
const DEFAULT_PRINT_FONT_FAMILY = '"Microsoft JhengHei", "Noto Sans TC", "PingFang TC", sans-serif';
const DEFAULT_PRINT_CODE_FONT_FAMILY = '"Cascadia Mono", "Consolas", "Noto Sans Mono", monospace';
const MAX_IMAGE_BYTES = 15 * 1024 * 1024;
const IMAGE_EXT_RE = /\.(png|jpe?g|gif|webp)$/i;

export const editBuffer = createEditBuffer(() => state.workspace.activeTabId);

// Invalidate reuse without detaching pending work from the mounted DOM.
export function invalidateMarkdownPreview() {
  if (state.markdownPreview) state.markdownPreview.stale = true;
}

const state = {
  workspace: {
    tabs: [],
    activeTabId: null,
    activeTab: null,
  },
  viewMode: "split", // "edit" | "split" | "preview"
  preferredViewMode: "split",
  focusMode: false,
  chunkLoadSeq: 0,
  theme: "light",
  themes: [],
  activeTheme: null,
  themeModalOpen: false,
  exportModalOpen: false,
  exportFormat: "pdf",
  displayModalOpen: false,
  aboutModalOpen: false,
  displayPrefs: { ...DEFAULT_DISPLAY_PREFS },
  displayPrefsUserMutationSeq: 0,
  exportStyles: [],
  mermaidExportMode: loadMermaidExportMode(),
  activeExportStyleId: "default",
  printStyleId: "print-bw",
  exportStylesDir: "",
  exportWarnings: [],
  editingExportStyleId: null,
  splitRatio: 0.5,
  searchOpen: false,
  searchDialogPos: null,
  outlineHeadings: [],
  activeOutlineLine: -1,
  gotoLineOpen: false,
  searchOptions: {
    query: "",
    caseSensitive: false,
    wholeWord: false,
    useRegex: false,
    scope: "currentTab", // "currentTab" | "allOpenTabs" | "folder"
  },
  searchMatches: [],
  searchTruncated: false,
  searchTotalMatches: 0,
  activeMatchIndex: -1,
  replaceInFlight: false,
  modalOpen: false,
  closeRequestInFlight: false,
  // Compatibility views for callers that snapshot and restore shared state.
  get editFlushPromise() { return editBuffer.inFlight; },
  set editFlushPromise(value) { editBuffer.inFlight = value; },
  get editFlushByTab() { return editBuffer.flushByTab; },
  set editFlushByTab(value) { editBuffer.flushByTab = value; },
  get editDebounceTimer() { return editBuffer.debounceTimer; },
  set editDebounceTimer(value) { editBuffer.debounceTimer = value; },
  previewDebounceTimer: null,
  searchDebounceTimer: null,
  recoveryScheduler: null,
  get recoveryDebounceTimer() { return state.recoveryScheduler?.timer ?? null; },
  set recoveryDebounceTimer(value) {
    if (value === null) state.recoveryScheduler?.cancel();
  },
  get recoveryMaxTimer() { return state.recoveryScheduler?.deadline ?? null; },
  set recoveryMaxTimer(value) {
    if (value === null && state.recoveryScheduler?.deadline != null) state.recoveryScheduler.cancel();
  },
  statusClearTimer: null,
  renderSeq: 0,
  markdownPreview: null,
  externalChanges: new Map(),
  lastExternalCheckAt: 0,
  activeMenu: null,
  contextTabId: null,
  recentMenuOpen: false,
  recentMenuSeq: 0,
  languageMenuOpen: false,
  editorReadOnly: false,
  editorSyntaxDisabled: false,
};


const dom = {
  menubar: document.getElementById("menubar"),
  menuTriggers: Array.from(document.querySelectorAll(".menubar-trigger[data-menu]")),
  menuDropdowns: Array.from(document.querySelectorAll(".menubar-dropdown[data-menu]")),
  miNew: document.getElementById("mi-new"),
  miOpen: document.getElementById("mi-open"),
  miOpenFolder: document.getElementById("mi-open-folder"),
  miFolderSidebar: document.getElementById("mi-folder-sidebar"),
  miQuickOpen: document.getElementById("mi-quick-open"),
  folderSidebar: document.getElementById("folder-sidebar"),
  folderTitle: document.getElementById("folder-title"),
  folderTree: document.getElementById("folder-tree"),
  folderNotice: document.getElementById("folder-notice"),
  folderNew: document.getElementById("folder-new"),
  folderRefresh: document.getElementById("folder-refresh"),
  folderOpen: document.getElementById("folder-open"),
  folderCollapse: document.getElementById("folder-collapse"),
  folderActions: document.getElementById("folder-actions"),
  folderActionTitle: document.getElementById("folder-action-title"),
  folderOptions: document.getElementById("folder-options"),
  folderForm: document.getElementById("folder-form"),
  folderName: document.getElementById("folder-name"),
  folderSubmit: document.getElementById("folder-submit"),
  folderCancel: document.getElementById("folder-cancel"),
  quickOpen: document.getElementById("quick-open"),
  quickInput: document.getElementById("quick-input"),
  quickResults: document.getElementById("quick-results"),
  recentSubmenuWrap: document.getElementById("recent-submenu-wrap"),
  miRecentFiles: document.getElementById("mi-recent-files"),
  recentFilesMenu: document.getElementById("recent-files-menu"),
  miSave: document.getElementById("mi-save"),
  miSaveAs: document.getElementById("mi-save-as"),
  miSaveAll: document.getElementById("mi-save-all"),
  miExportPdf: document.getElementById("mi-export-pdf"),
  miExportDocx: document.getElementById("mi-export-docx"),
  miExportHtml: document.getElementById("mi-export-html"),
  miExportMermaidRendered: document.getElementById("mi-export-mermaid-rendered"),
  miPrint: document.getElementById("mi-print"),
  miCloseTab: document.getElementById("mi-close-tab"),
  miUndo: document.getElementById("mi-undo"),
  miRedo: document.getElementById("mi-redo"),
  miFind: document.getElementById("mi-find"),
  miReplace: document.getElementById("mi-replace"),
  miFindAll: document.getElementById("mi-find-all"),
  miGotoLine: document.getElementById("mi-goto-line"),
  miFmtBold: document.getElementById("mi-fmt-bold"),
  miFmtItalic: document.getElementById("mi-fmt-italic"),
  miFmtCode: document.getElementById("mi-fmt-code"),
  miFmtLink: document.getElementById("mi-fmt-link"),
  miModeButtons: Array.from(document.querySelectorAll(".menu-item[data-mode]")),
  miFocusMode: document.getElementById("mi-focus-mode"),
  btnExitFocus: document.getElementById("btn-exit-focus"),
  miOutline: document.getElementById("mi-outline"),
  miShowToolbar: document.getElementById("mi-show-toolbar"),
  miWordWrap: document.getElementById("mi-word-wrap"),
  miSpellcheck: document.getElementById("mi-spellcheck"),
  miScrollSync: document.getElementById("mi-scroll-sync"),
  miZoomIn: document.getElementById("mi-zoom-in"),
  miZoomOut: document.getElementById("mi-zoom-out"),
  miZoomReset: document.getElementById("mi-zoom-reset"),
  miDisplaySettings: document.getElementById("mi-display-settings"),
  miThemeManager: document.getElementById("mi-theme-manager"),
  miToggleTheme: document.getElementById("mi-toggle-theme"),
  miToggleThemeLabel: document.getElementById("mi-toggle-theme-label"),
  languageSubmenuWrap: document.getElementById("language-submenu-wrap"),
  miLanguage: document.getElementById("mi-language"),
  languageMenu: document.getElementById("language-menu"),
  miLanguageButtons: Array.from(document.querySelectorAll("#language-menu .menu-item[data-lang]")),
  miAbout: document.getElementById("mi-about"),

  toolbar: document.getElementById("toolbar"),
  btnNew: document.getElementById("btn-new"),
  btnOpen: document.getElementById("btn-open"),
  btnSave: document.getElementById("btn-save"),
  btnUndo: document.getElementById("btn-undo"),
  btnRedo: document.getElementById("btn-redo"),
  btnSearch: document.getElementById("btn-search"),
  btnOutline: document.getElementById("btn-outline"),
  modeButtons: Array.from(document.querySelectorAll(".seg-btn[data-mode]")),

  tabList: document.getElementById("tab-list"),
  tabContextMenu: document.getElementById("tab-context-menu"),
  btnAddTab: document.getElementById("btn-add-tab"),

  searchDialog: document.getElementById("search-dialog"),
  searchDialogHeader: document.getElementById("search-dialog-header"),
  scopeCurrent: document.getElementById("scope-current"),
  scopeAll: document.getElementById("scope-all"),
  scopeFolder: document.getElementById("scope-folder"),
  replaceRow: document.getElementById("replace-row"),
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
  searchTruncated: document.getElementById("search-truncated"),
  searchResults: document.getElementById("search-results"),

  outlinePane: document.getElementById("outline-pane"),
  btnCloseOutline: document.getElementById("btn-close-outline"),
  outlineList: document.getElementById("outline-list"),

  gotoLineBackdrop: document.getElementById("goto-line-backdrop"),
  gotoLineForm: document.getElementById("goto-line-form"),
  gotoLineLabel: document.getElementById("goto-line-label"),
  gotoLineInput: document.getElementById("goto-line-input"),
  btnGotoCancel: document.getElementById("btn-goto-cancel"),

  workspace: document.getElementById("workspace"),
  emptyState: document.getElementById("empty-state"),
  btnEmptyNew: document.getElementById("btn-empty-new"),
  btnEmptyOpen: document.getElementById("btn-empty-open"),
  editorSplitWrap: document.getElementById("editor-split-wrap"),
  editorPane: document.getElementById("editor-pane"),
  externalChangeBanner: document.getElementById("external-change-banner"),
  externalChangeText: document.getElementById("external-change-text"),
  externalChangeActions: document.getElementById("external-change-actions"),
  largeFileBanner: document.getElementById("large-file-banner"),
  largeFileText: document.getElementById("large-file-text"),
  largeFileControls: document.getElementById("large-file-controls"),
  editorHost: document.getElementById("editor-host"),
  splitter: document.getElementById("splitter"),
  previewPane: document.getElementById("preview-pane"),
  htmlPreviewFrame: document.getElementById("html-preview-frame"),
  preview: document.getElementById("preview"),

  statusPath: document.getElementById("status-path"),
  statusReadonly: document.getElementById("status-readonly"),
  statusFileSize: document.getElementById("status-file-size"),
  statusMessage: document.getElementById("status-message"),
  statusZoom: document.getElementById("status-zoom"),
  statusCursor: document.getElementById("status-cursor"),
  statusCounts: document.getElementById("status-counts"),
  statusEol: document.getElementById("status-eol"),

  dropOverlay: document.getElementById("drop-overlay"),
  themeModalBackdrop: document.getElementById("theme-modal-backdrop"),
  btnCloseThemeModal: document.getElementById("btn-close-theme-modal"),
  btnThemeDone: document.getElementById("btn-theme-done"),
  themeInstalledList: document.getElementById("theme-installed-list"),
  themeStatus: document.getElementById("theme-status"),
  btnImportThemeFile: document.getElementById("btn-import-theme-file"),

  exportModalBackdrop: document.getElementById("export-modal-backdrop"),
  exportModalTitle: document.getElementById("export-modal-title"),
  btnCloseExportModal: document.getElementById("btn-close-export-modal"),
  exportStylesDir: document.getElementById("export-styles-dir"),
  btnExportOpenDir: document.getElementById("btn-export-open-dir"),
  btnExportReloadStyles: document.getElementById("btn-export-reload-styles"),
  exportWarnings: document.getElementById("export-warnings"),
  exportStyleSelect: document.getElementById("export-style-select"),
  exportMermaidMode: document.getElementById("export-mermaid-mode"),
  btnExportNewStyle: document.getElementById("btn-export-new-style"),
  btnExportEditStyle: document.getElementById("btn-export-edit-style"),
  btnExportDeleteStyle: document.getElementById("btn-export-delete-style"),
  exportPreviewBox: document.getElementById("export-preview-box"),
  epH1: document.getElementById("ep-h1"),
  epH2: document.getElementById("ep-h2"),
  epH3: document.getElementById("ep-h3"),
  epP: document.getElementById("ep-p"),
  epLink: document.getElementById("ep-link"),
  epInlineCode: document.getElementById("ep-inline-code"),
  epBlockquote: document.getElementById("ep-blockquote"),
  epPre: document.getElementById("ep-pre"),
  epCode: document.getElementById("ep-code"),
  exportEditorPanel: document.getElementById("export-editor-panel"),
  exportEditorTitle: document.getElementById("export-editor-title"),
  esId: document.getElementById("es-id"),
  esName: document.getElementById("es-name"),
  esH1Size: document.getElementById("es-h1-size"),
  esH1Color: document.getElementById("es-h1-color"),
  esH2Size: document.getElementById("es-h2-size"),
  esH2Color: document.getElementById("es-h2-color"),
  esH3Size: document.getElementById("es-h3-size"),
  esH3Color: document.getElementById("es-h3-color"),
  esH4Size: document.getElementById("es-h4-size"),
  esH4Color: document.getElementById("es-h4-color"),
  esH5Size: document.getElementById("es-h5-size"),
  esH5Color: document.getElementById("es-h5-color"),
  esH6Size: document.getElementById("es-h6-size"),
  esH6Color: document.getElementById("es-h6-color"),
  esPageBg: document.getElementById("es-page-bg"),
  esText: document.getElementById("es-text"),
  esLink: document.getElementById("es-link"),
  esCodeBg: document.getElementById("es-code-bg"),
  esCodeText: document.getElementById("es-code-text"),
  esCodeBorder: document.getElementById("es-code-border"),
  esBqBorder: document.getElementById("es-bq-border"),
  esBqText: document.getElementById("es-bq-text"),
  esFontSize: document.getElementById("es-font-size"),
  esLineHeight: document.getElementById("es-line-height"),
  esMargin: document.getElementById("es-margin"),
  esFontFamily: document.getElementById("es-font-family"),
  esCodeFontFamily: document.getElementById("es-code-font-family"),
  esGrayscale: document.getElementById("es-grayscale"),
  btnExportCancelEdit: document.getElementById("btn-export-cancel-edit"),
  btnExportSaveAsNew: document.getElementById("btn-export-save-as-new"),
  btnExportSaveStyle: document.getElementById("btn-export-save-style"),
  exportStatus: document.getElementById("export-status"),
  btnExportPrintWithStyle: document.getElementById("btn-export-print-with-style"),
  btnExportCancel: document.getElementById("btn-export-cancel"),
  btnExportRunHtml: document.getElementById("btn-export-html-run"),
  btnExportRunDocx: document.getElementById("btn-export-docx-run"),
  btnExportRunPdf: document.getElementById("btn-export-run-pdf"),
  printSheet: document.getElementById("print-sheet"),

  displayModalBackdrop: document.getElementById("display-modal-backdrop"),
  btnCloseDisplayModal: document.getElementById("btn-close-display-modal"),
  btnDisplayClose: document.getElementById("btn-display-close"),
  btnDisplayReset: document.getElementById("btn-display-reset"),
  dsLanguage: document.getElementById("ds-language"),
  dsEditorFont: document.getElementById("ds-editor-font"),
  dsEditorSize: document.getElementById("ds-editor-size"),
  dsEditorLineHeight: document.getElementById("ds-editor-line-height"),
  dsPreviewFont: document.getElementById("ds-preview-font"),
  dsPreviewSize: document.getElementById("ds-preview-size"),
  dsPreviewLineHeight: document.getElementById("ds-preview-line-height"),
  dsPreviewParagraphSpacing: document.getElementById("ds-preview-paragraph-spacing"),
  dsZoomPercent: document.getElementById("ds-zoom-percent"),
  dsWordWrap: document.getElementById("ds-word-wrap"),
  dsSpellcheck: document.getElementById("ds-spellcheck"),
  dsScrollSync: document.getElementById("ds-scroll-sync"),
  dsShowToolbar: document.getElementById("ds-show-toolbar"),
  dsRestoreSession: document.getElementById("ds-restore-session"),
  displayStatus: document.getElementById("display-status"),

  aboutModalBackdrop: document.getElementById("about-modal-backdrop"),
  btnCloseAboutModal: document.getElementById("btn-close-about-modal"),
  btnAboutClose: document.getElementById("btn-about-close"),
  aboutVersion: document.getElementById("about-version"),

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

const SAFE_HEX_RE = /^#(?:[0-9a-f]{3}|[0-9a-f]{4}|[0-9a-f]{6}|[0-9a-f]{8})$/i;

function safeCssColor(val) {
  return typeof val === "string" && SAFE_HEX_RE.test(val) ? val : null;
}

function safeCssFontFamily(raw) {
  if (typeof raw !== "string") return null;
  const trimmed = raw.trim();
  if (!trimmed || trimmed.length > 256) return null;
  if (/[\\()@!;{}<>\x00-\x1f\x7f]/.test(trimmed)) return null;
  if (trimmed.includes("/*") || trimmed.includes("*/")) return null;
  let openQuote = null;
  for (const ch of trimmed) {
    if (ch === "'" || ch === '"') {
      if (openQuote === null) {
        openQuote = ch;
      } else if (openQuote === ch) {
        openQuote = null;
      } else {
        return null;
      }
    }
  }
  if (openQuote !== null) return null;
  return trimmed;
}


function setMenuItemChecked(el, checked) {
  if (!el) return;
  const val = Boolean(checked);
  el.classList.toggle("checked", val);
  el.setAttribute("aria-checked", String(val));
}


function clampNumber(val, min, max, fallback) {
  if (!Number.isFinite(val)) return fallback;
  return Math.max(min, Math.min(max, val));
}


function formatBytes(bytes) {
  const n = Number(bytes) || 0;
  if (n >= 1024 * 1024) {
    return `${(n / (1024 * 1024)).toFixed(1)} MB`;
  }
  if (n >= 1024) {
    return `${(n / 1024).toFixed(1)} KB`;
  }
  return `${n} B`;
}


export {
  tauriApi,
  invoke,
  listen,
  DISPLAY_PREFS_KEY,
  DEFAULT_DISPLAY_PREFS,
  DEFAULT_PRINT_FONT_FAMILY,
  DEFAULT_PRINT_CODE_FONT_FAMILY,
  MAX_IMAGE_BYTES,
  IMAGE_EXT_RE,
  SAFE_HEX_RE,
  state,
  dom,
  escapeHtml,
  setStatusMessage,
  safeCssColor,
  safeCssFontFamily,
  setMenuItemChecked,
  clampNumber,
  formatBytes,
};
