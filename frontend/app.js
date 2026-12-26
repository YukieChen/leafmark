// leafmark — Pure Vanilla ES Modules Frontend (Zero node_modules)
// All document state, atomic saves, search/replace, and Markdown sanitization live in Rust.

import {
  EditorState,
  Compartment,
  Prec,
  EditorView,
  keymap,
  defaultKeymap,
  lineNumbers,
  highlightActiveLine,
  highlightActiveLineGutter,
  drawSelection,
  rectangularSelection,
  placeholder,
  HighlightStyle,
  syntaxHighlighting,
  bracketMatching,
  indentUnit,
  markdown,
  markdownLanguage,
  tags,
  styleTags,
  Tag,
  codeLanguages,
} from "./vendor/codemirror-bundle.js";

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
const DEFAULT_DISPLAY_PREFS = {
  wordWrap: true,
  scrollSync: false,
  outlineOpen: false,
  restoreSession: true,
  zoomPercent: 100,
  editorFontFamily: '"Cascadia Mono", "Consolas", "Noto Sans Mono", monospace',
  editorFontSizePx: 14,
  previewFontFamily: '"Microsoft JhengHei", "Noto Sans TC", "PingFang TC", sans-serif',
  previewFontSizePx: 15,
};
const DEFAULT_PRINT_FONT_FAMILY = '"Microsoft JhengHei", "Noto Sans TC", "PingFang TC", sans-serif';
const DEFAULT_PRINT_CODE_FONT_FAMILY = '"Cascadia Mono", "Consolas", "Noto Sans Mono", monospace';
const MAX_IMAGE_BYTES = 15 * 1024 * 1024;
const IMAGE_EXT_RE = /\.(png|jpe?g|gif|webp)$/i;

const state = {
  workspace: {
    tabs: [],
    activeTabId: null,
    activeTab: null,
  },
  viewMode: "split", // "edit" | "split" | "preview"
  preferredViewMode: "split",
  chunkLoadSeq: 0,
  theme: "light",
  themes: [],
  activeTheme: null,
  themeModalOpen: false,
  exportModalOpen: false,
  displayModalOpen: false,
  displayPrefs: { ...DEFAULT_DISPLAY_PREFS },
  displayPrefsUserMutationSeq: 0,
  exportStyles: [],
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
  externalChanges: new Map(),
  lastExternalCheckAt: 0,
  activeMenu: null,
  recentMenuOpen: false,
  recentMenuSeq: 0,
  editorReadOnly: false,
  editorSyntaxDisabled: false,
};

let editorView = null;
let measureRafId = null;
const lineWrapCompartment = new Compartment();
const readOnlyCompartment = new Compartment();
const syntaxHighlightCompartment = new Compartment();
let suppressEditorChange = false;

const dom = {
  menubar: document.getElementById("menubar"),
  menuTriggers: Array.from(document.querySelectorAll(".menubar-trigger[data-menu]")),
  menuDropdowns: Array.from(document.querySelectorAll(".menubar-dropdown[data-menu]")),
  miNew: document.getElementById("mi-new"),
  miOpen: document.getElementById("mi-open"),
  recentSubmenuWrap: document.getElementById("recent-submenu-wrap"),
  miRecentFiles: document.getElementById("mi-recent-files"),
  recentFilesMenu: document.getElementById("recent-files-menu"),
  miSave: document.getElementById("mi-save"),
  miSaveAs: document.getElementById("mi-save-as"),
  miSaveAll: document.getElementById("mi-save-all"),
  miExportPdf: document.getElementById("mi-export-pdf"),
  miPrint: document.getElementById("mi-print"),
  miCloseTab: document.getElementById("mi-close-tab"),
  miUndo: document.getElementById("mi-undo"),
  miRedo: document.getElementById("mi-redo"),
  miFind: document.getElementById("mi-find"),
  miReplace: document.getElementById("mi-replace"),
  miFindAll: document.getElementById("mi-find-all"),
  miGotoLine: document.getElementById("mi-goto-line"),
  miModeButtons: Array.from(document.querySelectorAll(".menu-item[data-mode]")),
  miOutline: document.getElementById("mi-outline"),
  miWordWrap: document.getElementById("mi-word-wrap"),
  miScrollSync: document.getElementById("mi-scroll-sync"),
  miZoomIn: document.getElementById("mi-zoom-in"),
  miZoomOut: document.getElementById("mi-zoom-out"),
  miZoomReset: document.getElementById("mi-zoom-reset"),
  miDisplaySettings: document.getElementById("mi-display-settings"),
  miThemeManager: document.getElementById("mi-theme-manager"),
  miToggleTheme: document.getElementById("mi-toggle-theme"),
  miToggleThemeLabel: document.getElementById("mi-toggle-theme-label"),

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
  btnAddTab: document.getElementById("btn-add-tab"),

  searchDialog: document.getElementById("search-dialog"),
  searchDialogHeader: document.getElementById("search-dialog-header"),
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
  btnInstallBear: document.getElementById("btn-install-bear"),
  themeMarketQuery: document.getElementById("theme-market-query"),
  btnThemeSearch: document.getElementById("btn-theme-search"),
  btnThemeDirectInstall: document.getElementById("btn-theme-direct-install"),
  themeStatus: document.getElementById("theme-status"),
  themeMarketResults: document.getElementById("theme-market-results"),
  btnImportThemeFile: document.getElementById("btn-import-theme-file"),

  exportModalBackdrop: document.getElementById("export-modal-backdrop"),
  btnCloseExportModal: document.getElementById("btn-close-export-modal"),
  exportStylesDir: document.getElementById("export-styles-dir"),
  btnExportOpenDir: document.getElementById("btn-export-open-dir"),
  btnExportReloadStyles: document.getElementById("btn-export-reload-styles"),
  exportWarnings: document.getElementById("export-warnings"),
  exportStyleSelect: document.getElementById("export-style-select"),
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
  btnExportRunPdf: document.getElementById("btn-export-run-pdf"),
  printSheet: document.getElementById("print-sheet"),

  displayModalBackdrop: document.getElementById("display-modal-backdrop"),
  btnCloseDisplayModal: document.getElementById("btn-close-display-modal"),
  btnDisplayClose: document.getElementById("btn-display-close"),
  btnDisplayReset: document.getElementById("btn-display-reset"),
  dsEditorFont: document.getElementById("ds-editor-font"),
  dsEditorSize: document.getElementById("ds-editor-size"),
  dsPreviewFont: document.getElementById("ds-preview-font"),
  dsPreviewSize: document.getElementById("ds-preview-size"),
  dsZoomPercent: document.getElementById("ds-zoom-percent"),
  dsWordWrap: document.getElementById("ds-word-wrap"),
  dsScrollSync: document.getElementById("ds-scroll-sync"),
  dsRestoreSession: document.getElementById("ds-restore-session"),
  displayStatus: document.getElementById("display-status"),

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

const MIN_ACCENT_ALPHA = 0.85;

function parseHexRgba(raw) {
  const valid = safeCssColor(raw);
  if (!valid) return null;
  const hex = valid.slice(1).toLowerCase();
  if (hex.length === 3) {
    return [
      parseInt(hex[0], 16) * 17,
      parseInt(hex[1], 16) * 17,
      parseInt(hex[2], 16) * 17,
      1.0,
    ];
  }
  if (hex.length === 4) {
    return [
      parseInt(hex[0], 16) * 17,
      parseInt(hex[1], 16) * 17,
      parseInt(hex[2], 16) * 17,
      (parseInt(hex[3], 16) * 17) / 255,
    ];
  }
  if (hex.length === 6) {
    return [
      parseInt(hex.slice(0, 2), 16),
      parseInt(hex.slice(2, 4), 16),
      parseInt(hex.slice(4, 6), 16),
      1.0,
    ];
  }
  if (hex.length === 8) {
    return [
      parseInt(hex.slice(0, 2), 16),
      parseInt(hex.slice(2, 4), 16),
      parseInt(hex.slice(4, 6), 16),
      parseInt(hex.slice(6, 8), 16) / 255,
    ];
  }
  return null;
}

function compositeRgbaOver(fg, bgRgb) {
  const a = Math.max(0, Math.min(1, fg[3]));
  const inv = 1 - a;
  return [
    Math.max(0, Math.min(255, Math.round(fg[0] * a + bgRgb[0] * inv))),
    Math.max(0, Math.min(255, Math.round(fg[1] * a + bgRgb[1] * inv))),
    Math.max(0, Math.min(255, Math.round(fg[2] * a + bgRgb[2] * inv))),
  ];
}

function isSolidAccentHex(hex) {
  const rgba = parseHexRgba(hex);
  return Boolean(rgba && rgba[3] >= MIN_ACCENT_ALPHA);
}

function srgbToLinear(channel) {
  const c = channel / 255;
  return c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
}

function relativeLuminance(rgb) {
  return (
    0.2126 * srgbToLinear(rgb[0]) +
    0.7152 * srgbToLinear(rgb[1]) +
    0.0722 * srgbToLinear(rgb[2])
  );
}

function contrastRatio(hex1, hex2) {
  const rgba1 = parseHexRgba(hex1);
  const rgba2 = parseHexRgba(hex2);
  if (!rgba1 || !rgba2) return null;
  const bgRgb = [rgba2[0], rgba2[1], rgba2[2]];
  const fgRgb = compositeRgbaOver(rgba1, bgRgb);
  const l1 = relativeLuminance(fgRgb);
  const l2 = relativeLuminance(bgRgb);
  const hi = Math.max(l1, l2);
  const lo = Math.min(l1, l2);
  return (hi + 0.05) / (lo + 0.05);
}

function ensureAccessibleAccent(u, isDark) {
  const bgElevated = safeCssColor(u.bgElevated) || (isDark ? "#1c222b" : "#f6f8fa");
  let accent = safeCssColor(u.accent) || (isDark ? "#2dd4bf" : "#0f766e");
  if (!isSolidAccentHex(accent) || (contrastRatio(accent, bgElevated) ?? 0) < 1.8) {
    const fallback = isDark ? "#2dd4bf" : "#0f766e";
    accent =
      isSolidAccentHex(fallback) && (contrastRatio(fallback, bgElevated) ?? 0) >= 1.8
        ? fallback
        : "#3b82f6";
  }
  let accentFg = safeCssColor(u.accentFg) || (isDark ? "#0b1414" : "#ffffff");
  if ((contrastRatio(accentFg, accent) ?? 0) < 4.5) {
    const whiteRatio = contrastRatio("#ffffff", accent) ?? 0;
    const darkRatio = contrastRatio("#111827", accent) ?? 0;
    accentFg = whiteRatio >= darkRatio ? "#ffffff" : "#111827";
  }
  return { accent, accentFg };
}

const THEME_CSS_VARS = [
  "--bg",
  "--bg-editor",
  "--bg-elevated",
  "--bg-gutter",
  "--bg-tab-bar",
  "--bg-tab-active",
  "--bg-active",
  "--bg-hover",
  "--border",
  "--border-subtle",
  "--text",
  "--fg",
  "--text-muted",
  "--text-subtle",
  "--fg-gutter",
  "--accent",
  "--accent-hover",
  "--accent-fg",
  "--selection-bg",
  "--match-bg",
  "--match-active-bg",
  "--code-bg",
  "--tok-md-heading",
  "--tok-md-bold-weight",
  "--tok-md-bold",
  "--tok-md-italic",
  "--tok-md-inline-code",
  "--tok-md-code-block",
  "--tok-md-quote",
  "--tok-md-list",
  "--tok-md-link",
  "--tok-md-link-url",
  "--tok-md-punct",
  "--tok-md-strike",
  "--tok-code-comment",
  "--tok-code-string",
  "--tok-code-keyword",
  "--tok-code-function",
  "--tok-code-number",
  "--tok-code-type",
  "--tok-code-variable",
  "--tok-code-operator",
  "--tok-code-tag",
  "--tok-code-attr",
  "--tok-code-prop",
];

function setCssVar(name, val) {
  const safe = safeCssColor(val);
  if (safe) {
    document.documentElement.style.setProperty(name, safe);
  } else {
    document.documentElement.style.removeProperty(name);
  }
}

function toTranslucentSelection(val) {
  const safe = safeCssColor(val);
  if (!safe) return null;
  let hex = safe.slice(1);
  if (hex.length === 3) {
    hex = hex
      .split("")
      .map((c) => c + c)
      .join("");
  } else if (hex.length === 4) {
    hex = hex
      .split("")
      .map((c) => c + c)
      .join("");
  }
  if (hex.length === 6) {
    return `#${hex}5c`;
  }
  if (hex.length === 8) {
    const alpha = parseInt(hex.slice(6, 8), 16);
    if (alpha > 0x73) {
      return `#${hex.slice(0, 6)}66`;
    }
    return `#${hex}`;
  }
  return safe;
}

function applyLeafmarkTheme(theme) {
  if (!theme || !theme.ui || !theme.syntax) return;
  state.activeTheme = theme;
  state.theme = theme.isDark ? "dark" : "light";
  document.documentElement.dataset.theme = state.theme;
  if (dom.miToggleThemeLabel) {
    dom.miToggleThemeLabel.textContent =
      state.theme === "dark" ? "切換淺色主題" : "切換深色主題";
  }

  const u = theme.ui;
  setCssVar("--bg", u.bg);
  setCssVar("--bg-editor", u.bg);
  setCssVar("--bg-elevated", u.bgElevated);
  setCssVar("--bg-gutter", u.bgElevated);
  setCssVar("--bg-tab-bar", u.bgTabBar);
  setCssVar("--bg-tab-active", u.bgTabActive);
  setCssVar("--bg-active", u.bgTabActive);
  setCssVar("--bg-hover", u.bgHover);
  setCssVar("--border", u.border);
  setCssVar("--border-subtle", u.border);
  setCssVar("--text", u.fg);
  setCssVar("--fg", u.fg);
  setCssVar("--text-muted", u.fgMuted);
  setCssVar("--text-subtle", u.fgGutter);
  setCssVar("--fg-gutter", u.fgGutter);
  const { accent, accentFg } = ensureAccessibleAccent(u, Boolean(theme.isDark));
  setCssVar("--accent", accent);
  setCssVar("--accent-hover", accent);
  setCssVar("--accent-fg", accentFg);
  setCssVar("--selection-bg", toTranslucentSelection(u.selection));
  setCssVar("--match-bg", u.matchBg);
  setCssVar("--match-active-bg", u.matchActiveBg);
  setCssVar("--code-bg", u.codeBg);

  const s = theme.syntax;
  setCssVar("--tok-md-heading", s.heading?.foreground);
  document.documentElement.style.setProperty(
    "--tok-md-bold-weight",
    s.heading?.bold ? "700" : "600"
  );
  setCssVar("--tok-md-bold", s.bold?.foreground);
  setCssVar("--tok-md-italic", s.italic?.foreground);
  setCssVar("--tok-md-inline-code", s.inlineCode?.foreground);
  setCssVar("--tok-md-code-block", s.codeBlock?.foreground);
  setCssVar("--tok-md-quote", s.quote?.foreground);
  setCssVar("--tok-md-list", s.listMarker?.foreground);
  setCssVar("--tok-md-link", s.link?.foreground);
  setCssVar("--tok-md-link-url", s.linkUrl?.foreground);
  setCssVar("--tok-md-punct", s.punctuation?.foreground);
  setCssVar("--tok-md-strike", s.strikethrough?.foreground);

  setCssVar("--tok-code-comment", s.comment?.foreground);
  setCssVar("--tok-code-string", s.string?.foreground);
  setCssVar("--tok-code-keyword", s.keyword?.foreground);
  setCssVar("--tok-code-function", s.function?.foreground);
  setCssVar("--tok-code-number", s.number?.foreground);
  setCssVar("--tok-code-type", s.typeName?.foreground);
  setCssVar("--tok-code-variable", s.variable?.foreground);
  setCssVar("--tok-code-operator", s.operator?.foreground);
  setCssVar("--tok-code-tag", s.tag?.foreground);
  setCssVar("--tok-code-attr", s.attribute?.foreground);
  setCssVar("--tok-code-prop", s.property?.foreground);
}

function applyTheme(theme) {
  for (const name of THEME_CSS_VARS) {
    document.documentElement.style.removeProperty(name);
  }
  state.theme = theme === "dark" ? "dark" : "light";
  document.documentElement.dataset.theme = state.theme;
  if (dom.miToggleThemeLabel) {
    dom.miToggleThemeLabel.textContent =
      state.theme === "dark" ? "切換淺色主題" : "切換深色主題";
  }
  try {
    localStorage.setItem("leafmark.theme", state.theme);
  } catch {
    // ignore storage errors
  }
}

async function initTheme() {
  try {
    const [themes, active] = await Promise.all([
      invoke("list_themes"),
      invoke("get_active_theme"),
    ]);
    state.themes = Array.isArray(themes) ? themes : [];
    if (active) {
      applyLeafmarkTheme(active);
      return;
    }
  } catch {
    // Fall back to local preference if backend unavailable
  }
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

function setThemeStatus(msg, isError = false) {
  if (!msg) {
    dom.themeStatus.textContent = "";
    dom.themeStatus.classList.add("hidden");
    dom.themeStatus.classList.remove("error");
    return;
  }
  dom.themeStatus.textContent = msg;
  dom.themeStatus.classList.toggle("error", Boolean(isError));
  dom.themeStatus.classList.remove("hidden");
}

function renderInstalledThemes() {
  dom.themeInstalledList.textContent = "";
  const activeId = state.activeTheme?.id;
  for (const theme of state.themes) {
    const card = document.createElement("div");
    card.className = "theme-card" + (theme.id === activeId ? " active" : "");
    card.title = theme.extensionId ? `${theme.label} (${theme.extensionId})` : theme.label;

    const swatch = document.createElement("span");
    swatch.className = "theme-swatch";
    const bg = safeCssColor(theme.ui?.bg) || "#ffffff";
    const accent = safeCssColor(theme.ui?.accent) || "#0f766e";
    swatch.style.background = `linear-gradient(135deg, ${bg} 50%, ${accent} 50%)`;
    card.appendChild(swatch);

    const info = document.createElement("div");
    info.className = "theme-card-info";
    const nameEl = document.createElement("div");
    nameEl.className = "theme-card-name";
    nameEl.textContent = theme.label;
    info.appendChild(nameEl);
    const srcEl = document.createElement("div");
    srcEl.className = "theme-card-source";
    srcEl.textContent =
      theme.source === "builtin"
        ? "內建"
        : theme.source === "marketplace"
          ? "Marketplace"
          : "本機匯入";
    info.appendChild(srcEl);
    card.appendChild(info);

    if (theme.source !== "builtin") {
      const delBtn = document.createElement("button");
      delBtn.type = "button";
      delBtn.className = "theme-del-btn";
      delBtn.textContent = "×";
      delBtn.title = `刪除 ${theme.label}`;
      delBtn.setAttribute("aria-label", `刪除 ${theme.label}`);
      delBtn.addEventListener("click", async (e) => {
        e.stopPropagation();
        try {
          const res = await invoke("delete_theme", { themeId: theme.id });
          state.themes = res.themes;
          applyLeafmarkTheme(res.activeTheme);
          renderInstalledThemes();
          setThemeStatus(`已刪除主題「${theme.label}」`);
        } catch (err) {
          setThemeStatus(`刪除失敗：${err}`, true);
        }
      });
      card.appendChild(delBtn);
    }

    card.addEventListener("click", async () => {
      try {
        const applied = await invoke("set_active_theme", { themeId: theme.id });
        applyLeafmarkTheme(applied);
        renderInstalledThemes();
        setThemeStatus(`已套用主題「${applied.label}」`);
      } catch (err) {
        setThemeStatus(`套用主題失敗：${err}`, true);
      }
    });

    dom.themeInstalledList.appendChild(card);
  }
}

async function openThemeModal() {
  if (state.exportModalOpen) {
    closeExportModal();
  }
  if (state.displayModalOpen) {
    closeDisplayModal();
  }
  state.themeModalOpen = true;
  setThemeStatus("");
  dom.themeModalBackdrop.classList.remove("hidden");
  try {
    state.themes = await invoke("list_themes");
  } catch {
    // keep existing list
  }
  renderInstalledThemes();
  dom.themeMarketQuery.focus();
}

function closeThemeModal() {
  state.themeModalOpen = false;
  dom.themeModalBackdrop.classList.add("hidden");
  focusEditor();
}

async function installMarketplaceExtension(input, labelHint = null) {
  const target = (input || "").trim();
  if (!target) {
    setThemeStatus("請輸入擴充套件 ID 或 Marketplace 網址", true);
    return;
  }
  setThemeStatus(`正在下載並解析 ${labelHint || target}...`);
  try {
    const res = await invoke("install_marketplace_theme", { input: target });
    state.themes = res.themes;
    applyLeafmarkTheme(res.activeTheme);
    renderInstalledThemes();
    setThemeStatus(
      `已安裝 ${res.installed.length} 套主題，並套用「${res.activeTheme.label}」`
    );
  } catch (err) {
    setThemeStatus(`安裝失敗：${err}`, true);
  }
}

function formatInstalls(count) {
  if (!count) return "";
  if (count >= 1000000) return `${(count / 1000000).toFixed(1)}M`;
  if (count >= 1000) return `${(count / 1000).toFixed(1)}K`;
  return String(count);
}

async function handleThemeSearch() {
  const query = dom.themeMarketQuery.value.trim();
  setThemeStatus("搜尋 VS Code Marketplace 中...");
  dom.themeMarketResults.textContent = "";
  dom.themeMarketResults.classList.add("hidden");
  try {
    const results = await invoke("search_marketplace_themes", { query });
    if (!results || results.length === 0) {
      setThemeStatus("找不到符合的主題套件");
      return;
    }
    setThemeStatus(`找到 ${results.length} 個主題套件`);
    const frag = document.createDocumentFragment();
    for (const item of results) {
      const row = document.createElement("div");
      row.className = "market-item";

      const info = document.createElement("div");
      info.className = "market-item-info";
      const title = document.createElement("div");
      title.className = "market-item-title";
      const installs = formatInstalls(item.installCount);
      title.textContent = `${item.displayName} (${item.publisher})${installs ? " · " + installs : ""}`;
      info.appendChild(title);

      const desc = document.createElement("div");
      desc.className = "market-item-desc";
      desc.textContent = item.shortDescription || item.extensionId;
      info.appendChild(desc);
      row.appendChild(info);

      const installBtn = document.createElement("button");
      installBtn.type = "button";
      installBtn.className = "action-btn primary";
      installBtn.textContent = "安裝";
      installBtn.addEventListener("click", () =>
        installMarketplaceExtension(item.extensionId, item.displayName)
      );
      row.appendChild(installBtn);

      frag.appendChild(row);
    }
    dom.themeMarketResults.appendChild(frag);
    dom.themeMarketResults.classList.remove("hidden");
  } catch (err) {
    setThemeStatus(`搜尋失敗：${err}`, true);
  }
}

async function handleImportThemeFile() {
  try {
    const path = await invoke("pick_theme_file");
    if (!path) return;
    setThemeStatus("正在匯入主題檔案...");
    const res = await invoke("import_theme_file", { path });
    state.themes = res.themes;
    applyLeafmarkTheme(res.activeTheme);
    renderInstalledThemes();
    setThemeStatus(
      `已匯入 ${res.installed.length} 套主題，並套用「${res.activeTheme.label}」`
    );
  } catch (err) {
    setThemeStatus(`匯入失敗：${err}`, true);
  }
}

// ---------- CodeMirror 6 Editor Setup ----------

const leafmarkEditorTheme = EditorView.theme({
  "&": {
    backgroundColor: "var(--bg-editor, var(--bg))",
    color: "var(--fg, var(--text))",
    fontFamily: "var(--editor-font-family)",
    fontSize: "var(--editor-font-size)",
    height: "100%",
  },
  ".cm-scroller": {
    fontFamily: "var(--editor-font-family)",
    fontSize: "var(--editor-font-size)",
    lineHeight: "var(--editor-line-height)",
    overflow: "auto",
  },
  ".cm-content": {
    padding: "14px 0",
    caretColor: "var(--fg, var(--text))",
  },
  ".cm-cursor, .cm-dropCursor": {
    borderLeftColor: "var(--fg, var(--text))",
  },
  "&.cm-focused .cm-selectionBackground, .cm-selectionBackground": {
    backgroundColor: "var(--selection-bg)",
  },
  ".cm-activeLine": {
    backgroundColor: "color-mix(in srgb, var(--accent) 7%, transparent)",
  },
  ".cm-gutters": {
    backgroundColor: "var(--bg-gutter, var(--bg-elevated))",
    color: "var(--fg-gutter, var(--text-subtle))",
    borderRight: "1px solid var(--border-subtle)",
  },
  ".cm-activeLineGutter": {
    backgroundColor: "color-mix(in srgb, var(--accent) 12%, transparent)",
    color: "var(--fg, var(--text))",
  },
  ".cm-matchingBracket": {
    backgroundColor: "color-mix(in srgb, var(--accent) 22%, transparent)",
    outline: "1px solid var(--accent)",
  },
  ".cm-placeholder": {
    color: "var(--fg-gutter, var(--text-subtle))",
  },
});

const mdHeaderMarkTag = Tag.define();
const mdListMarkTag = Tag.define();
const mdQuoteMarkTag = Tag.define();
// Intentionally unstyled in leafmarkHighlightStyle so EmphasisMark inherits Strong/Emphasis color.
const mdEmphasisMarkTag = Tag.define();
const mdCodeMarkTag = Tag.define();

// Override @lezer/markdown's default grouping of HeaderMark/ListMark/QuoteMark/
// EmphasisMark/CodeMark under tags.processingInstruction (which washes them out
// to --tok-md-punct).
const leafmarkMarkdownStyleExt = {
  props: [
    styleTags({
      HeaderMark: mdHeaderMarkTag,
      ListMark: mdListMarkTag,
      QuoteMark: mdQuoteMarkTag,
      EmphasisMark: mdEmphasisMarkTag,
      CodeMark: mdCodeMarkTag,
    }),
  ],
};

const leafmarkHighlightStyle = HighlightStyle.define([
  { tag: tags.quote, color: "var(--tok-md-quote)", fontStyle: "italic" },
  { tag: tags.heading1, color: "var(--tok-md-heading)", fontWeight: "var(--tok-md-bold-weight, 700)" },
  { tag: tags.heading2, color: "var(--tok-md-heading)", fontWeight: "var(--tok-md-bold-weight, 700)" },
  { tag: tags.heading3, color: "var(--tok-md-heading)", fontWeight: "var(--tok-md-bold-weight, 700)" },
  { tag: tags.heading4, color: "var(--tok-md-heading)", fontWeight: "var(--tok-md-bold-weight, 700)" },
  { tag: tags.heading5, color: "var(--tok-md-heading)", fontWeight: "var(--tok-md-bold-weight, 700)" },
  { tag: tags.heading6, color: "var(--tok-md-heading)", fontWeight: "var(--tok-md-bold-weight, 700)" },
  { tag: tags.heading, color: "var(--tok-md-heading)", fontWeight: "var(--tok-md-bold-weight, 700)" },
  { tag: mdHeaderMarkTag, color: "var(--tok-md-heading)", fontWeight: "var(--tok-md-bold-weight, 700)" },
  { tag: mdListMarkTag, color: "var(--tok-md-list)" },
  { tag: mdQuoteMarkTag, color: "var(--tok-md-quote)" },
  { tag: mdCodeMarkTag, color: "var(--tok-md-inline-code)" },
  { tag: tags.strong, color: "var(--tok-md-bold)", fontWeight: "700" },
  { tag: tags.emphasis, color: "var(--tok-md-italic)", fontStyle: "italic" },
  { tag: tags.strikethrough, color: "var(--tok-md-strike)", textDecoration: "line-through" },
  { tag: tags.link, color: "var(--tok-md-link)", textDecoration: "underline" },
  { tag: tags.url, color: "var(--tok-md-link-url)" },
  { tag: tags.monospace, color: "var(--tok-md-inline-code)" },
  { tag: tags.processingInstruction, color: "var(--tok-md-punct)" },
  { tag: tags.contentSeparator, color: "var(--tok-md-punct)" },
  { tag: tags.comment, color: "var(--tok-code-comment)", fontStyle: "italic" },
  { tag: tags.keyword, color: "var(--tok-code-keyword)" },
  { tag: tags.string, color: "var(--tok-code-string)" },
  { tag: tags.number, color: "var(--tok-code-number)" },
  { tag: tags.bool, color: "var(--tok-code-keyword)" },
  { tag: tags.null, color: "var(--tok-code-keyword)" },
  { tag: tags.variableName, color: "var(--tok-code-variable)" },
  { tag: [tags.function(tags.variableName), tags.function(tags.propertyName)], color: "var(--tok-code-function)" },
  { tag: [tags.typeName, tags.className, tags.namespace], color: "var(--tok-code-type)" },
  { tag: tags.operator, color: "var(--tok-code-operator)" },
  { tag: tags.punctuation, color: "var(--tok-md-punct)" },
  { tag: tags.tagName, color: "var(--tok-code-tag)" },
  { tag: tags.attributeName, color: "var(--tok-code-attr)" },
  { tag: tags.propertyName, color: "var(--tok-code-prop)" },
]);

function getEditorText() {
  return editorView ? editorView.state.doc.toString() : "";
}

function focusEditor() {
  if (editorView) {
    editorView.focus();
  }
}

function requestEditorMeasure() {
  if (!editorView) return;
  editorView.requestMeasure();
  if (measureRafId !== null) {
    cancelAnimationFrame(measureRafId);
  }
  measureRafId = requestAnimationFrame(() => {
    measureRafId = null;
    if (editorView) {
      editorView.requestMeasure();
    }
  });
}

function setEditorContent(text, { resetScroll = false } = {}) {
  if (!editorView) return;
  const docLen = editorView.state.doc.length;
  const sel = editorView.state.selection.main;
  const nextAnchor = resetScroll ? 0 : Math.min(sel.anchor, text.length);
  const nextHead = resetScroll ? 0 : Math.min(sel.head, text.length);

  suppressEditorChange = true;
  try {
    editorView.dispatch({
      changes: { from: 0, to: docLen, insert: text },
      selection: { anchor: nextAnchor, head: nextHead },
    });
  } finally {
    suppressEditorChange = false;
  }

  if (resetScroll) {
    editorView.scrollDOM.scrollTop = 0;
    editorView.scrollDOM.scrollLeft = 0;
  }
  requestEditorMeasure();
}

function flushPreEnterEdit(currentText) {
  const activeId = state.workspace.activeTabId;
  if (state.editDebounceTimer && activeId != null) {
    clearTimeout(state.editDebounceTimer);
    state.editDebounceTimer = null;
    syncEditorContentNow(activeId, currentText).catch(() => {});
  }
}

function handleListEnterCommand(view) {
  if (view.state.readOnly) return false;
  if (view.composing) return false;
  const { state: edState } = view;
  if (edState.selection.ranges.length !== 1) return false;
  const sel = edState.selection.main;
  if (!sel.empty) return false;

  const line = edState.doc.lineAt(sel.head);
  const headOffset = sel.head - line.from;
  const beforeCursor = line.text.slice(0, headOffset);
  const afterCursor = line.text.slice(headOffset);

  // Unordered / task list: ^([ \t]*)([-*+])(\s+\[[ xX]\])?([ \t]+)(.*)$
  const unordered = /^([ \t]*)([-*+])(\s+\[[ xX]\])?([ \t]+)(.*)$/.exec(beforeCursor);
  if (unordered) {
    const [, indent, marker, taskBox, space, itemText] = unordered;
    flushPreEnterEdit(edState.doc.toString());
    if (itemText.trim() === "" && afterCursor.trim() === "") {
      view.dispatch({
        changes: { from: line.from, to: line.to, insert: "" },
        selection: { anchor: line.from },
        scrollIntoView: true,
      });
      return true;
    }
    const nextTask = taskBox ? " [ ]" : "";
    const insertion = `\n${indent}${marker}${nextTask}${space}`;
    view.dispatch({
      changes: { from: sel.head, to: sel.head, insert: insertion },
      selection: { anchor: sel.head + insertion.length },
      scrollIntoView: true,
    });
    return true;
  }

  // Ordered list: ^(\s*)(\d+)([.)])(\s+)(.*)$ — always continue with fixed `1. ` / `1) `
  const ordered = /^(\s*)(\d+)([.)])(\s+)(.*)$/.exec(beforeCursor);
  if (ordered) {
    const [, indent, , sep, , itemText] = ordered;
    flushPreEnterEdit(edState.doc.toString());
    if (itemText.trim() === "" && afterCursor.trim() === "") {
      view.dispatch({
        changes: { from: line.from, to: line.to, insert: "" },
        selection: { anchor: line.from },
        scrollIntoView: true,
      });
      return true;
    }
    const insertion = `\n${indent}1${sep} `;
    view.dispatch({
      changes: { from: sel.head, to: sel.head, insert: insertion },
      selection: { anchor: sel.head + insertion.length },
      scrollIntoView: true,
    });
    return true;
  }

  return false;
}

function handleTabIndent(view) {
  if (view.state.readOnly) return false;
  if (view.composing) return false;
  const sel = view.state.selection.main;
  const indent = "  ";
  view.dispatch({
    changes: { from: sel.from, to: sel.to, insert: indent },
    selection: { anchor: sel.from + indent.length },
    scrollIntoView: true,
  });
  return true;
}

function handleShiftTabOutdent(view) {
  if (view.state.readOnly) return false;
  if (view.composing) return false;
  const { state: edState } = view;
  const sel = edState.selection.main;
  const line = edState.doc.lineAt(sel.from);
  let removeLen = 0;
  if (line.text.startsWith("  ")) {
    removeLen = 2;
  } else if (line.text.startsWith("\t") || line.text.startsWith(" ")) {
    removeLen = 1;
  }
  if (removeLen === 0) return true;

  const newFrom = Math.max(line.from, sel.from - removeLen);
  const newTo = Math.max(line.from, sel.to - removeLen);
  view.dispatch({
    changes: { from: line.from, to: line.from + removeLen, insert: "" },
    selection: { anchor: newFrom, head: newTo },
    scrollIntoView: true,
  });
  return true;
}

function formatMarkdownImage(relPath) {
  const path = /[\s()]/.test(relPath) ? `<${relPath}>` : relPath;
  return `![](${path})`;
}

function readFileAsBase64(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      const commaIdx = result.indexOf(",");
      if (commaIdx === -1) {
        reject(new Error("無法解析圖片 Base64 資料"));
        return;
      }
      resolve(result.slice(commaIdx + 1));
    };
    reader.onerror = () => {
      reject(reader.error || new Error("讀取剪貼簿圖片失敗"));
    };
    reader.readAsDataURL(file);
  });
}

function insertTextAtCursor(view, text) {
  if (!view || !text) return;
  const { from, to } = view.state.selection.main;
  view.dispatch({
    changes: { from, to, insert: text },
    selection: { anchor: from + text.length },
    scrollIntoView: true,
  });
  view.focus();
}

async function handleImagePaste(file, view) {
  if (state.workspace.activeTab?.readOnly) {
    setStatusMessage("唯讀大檔模式無法貼上圖片", true);
    return;
  }
  const tabId = state.workspace.activeTabId;
  if (tabId == null) {
    setStatusMessage("請先開啟或建立頁籤後再貼上圖片", true);
    return;
  }
  if (!state.workspace.activeTab?.path) {
    setStatusMessage("請先存檔（Ctrl+S）後再貼上圖片", true);
    return;
  }
  if (file.size > MAX_IMAGE_BYTES) {
    setStatusMessage("圖片大小超過 15 MB 上限", true);
    return;
  }
  try {
    const dataBase64 = await readFileAsBase64(file);
    const relPath = await invoke("save_clipboard_image", {
      tabId,
      dataBase64,
      originalName: file.name || null,
    });
    if (state.workspace.activeTabId !== tabId) {
      setStatusMessage(`圖片已存至 ${relPath}，但目前頁籤已切換`);
      return;
    }
    insertTextAtCursor(view, formatMarkdownImage(relPath));
    setStatusMessage(`已儲存圖片：${relPath}`);
  } catch (err) {
    const msg = String(err);
    if (msg.includes("UNTITLED_TAB:")) {
      setStatusMessage("請先存檔（Ctrl+S）後再貼上圖片", true);
    } else {
      setStatusMessage(`貼上圖片失敗：${msg}`, true);
    }
  }
}

async function handleDroppedImages(imagePaths) {
  if (!imagePaths || imagePaths.length === 0) return;
  if (state.workspace.activeTab?.readOnly) {
    setStatusMessage("唯讀大檔模式無法拖放圖片", true);
    return;
  }
  const tabId = state.workspace.activeTabId;
  if (tabId == null) {
    setStatusMessage("請先開啟或建立頁籤後再拖放圖片", true);
    return;
  }
  if (!state.workspace.activeTab?.path) {
    setStatusMessage("請先存檔（Ctrl+S）後再拖放圖片", true);
    return;
  }
  const inserted = [];
  const errors = [];
  for (const sourcePath of imagePaths) {
    try {
      const relPath = await invoke("import_dropped_image", {
        tabId,
        sourcePath,
      });
      inserted.push(formatMarkdownImage(relPath));
    } catch (err) {
      const msg = String(err);
      if (msg.includes("UNTITLED_TAB:")) {
        setStatusMessage("請先存檔（Ctrl+S）後再拖放圖片", true);
        return;
      }
      errors.push(msg);
    }
  }
  const tabSwitched = state.workspace.activeTabId !== tabId;
  if (inserted.length > 0 && !tabSwitched) {
    insertTextAtCursor(editorView, inserted.join("\n"));
  }
  if (errors.length > 0) {
    setStatusMessage(`部分圖片匯入失敗：${errors[0]}`, true);
  } else if (inserted.length > 0) {
    if (tabSwitched) {
      setStatusMessage("圖片已存至 assets/，但目前頁籤已切換");
    } else {
      setStatusMessage(`已插入 ${inserted.length} 張圖片`);
    }
  }
}

function initEditor() {
  if (editorView || !dom.editorHost) return;

  const leafmarkKeymap = Prec.high(
    keymap.of([
      {
        key: "Enter",
        run: handleListEnterCommand,
      },
      {
        key: "Tab",
        run: handleTabIndent,
      },
      {
        key: "Shift-Tab",
        run: handleShiftTabOutdent,
      },
      {
        key: "Mod-z",
        run: () => {
          handleUndo();
          return true;
        },
      },
      {
        key: "Mod-Shift-z",
        run: () => {
          handleRedo();
          return true;
        },
      },
      {
        key: "Mod-y",
        run: () => {
          handleRedo();
          return true;
        },
      },
    ])
  );

  const extensions = [
    leafmarkKeymap,
    keymap.of(defaultKeymap),
    lineNumbers(),
    highlightActiveLine(),
    highlightActiveLineGutter(),
    drawSelection(),
    rectangularSelection(),
    bracketMatching(),
    indentUnit.of("  "),
    EditorState.tabSize.of(2),
    placeholder("在此輸入 Markdown 內容..."),
    syntaxHighlightCompartment.of([
      markdown({ base: markdownLanguage, codeLanguages, extensions: [leafmarkMarkdownStyleExt] }),
      syntaxHighlighting(leafmarkHighlightStyle),
    ]),
    readOnlyCompartment.of([]),
    leafmarkEditorTheme,
    lineWrapCompartment.of(state.displayPrefs.wordWrap ? EditorView.lineWrapping : []),
    EditorView.updateListener.of((update) => {
      if (update.docChanged && !suppressEditorChange) {
        handleEditorInput();
      } else if (update.selectionSet && !suppressEditorChange) {
        updateCursorAndCounts();
      }
    }),
    EditorView.domEventHandlers({
      paste(event, view) {
        const items = event.clipboardData?.items;
        if (!items) return false;
        for (const item of items) {
          if (item.kind === "file" && item.type.startsWith("image/")) {
            const file = item.getAsFile();
            if (!file) continue;
            event.preventDefault();
            handleImagePaste(file, view);
            return true;
          }
        }
        return false;
      },
    }),
    EditorView.contentAttributes.of({
      spellcheck: "false",
      autocapitalize: "off",
      autocomplete: "off",
      autocorrect: "off",
      "aria-label": "Markdown 編輯器",
    }),
  ];

  editorView = new EditorView({
    state: EditorState.create({
      doc: "",
      extensions,
    }),
    parent: dom.editorHost,
  });
}

function setMenuItemChecked(el, checked) {
  if (!el) return;
  const val = Boolean(checked);
  el.classList.toggle("checked", val);
  el.setAttribute("aria-checked", String(val));
}

function setViewMode(mode, { isUserAction = false } = {}) {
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
  }
  const active = state.workspace.activeTab;
  if (active && active.isLargeFile && !active.readOnly && (mode === "split" || mode === "preview")) {
    refreshPreview(getEditorText());
  }
  requestEditorMeasure();
}

function applySplitRatio(ratio) {
  const clamped = Math.max(0.2, Math.min(0.8, ratio));
  state.splitRatio = clamped;
  dom.editorPane.style.flexBasis = `${(clamped * 100).toFixed(2)}%`;
  requestEditorMeasure();
}

function clampNumber(val, min, max, fallback) {
  const num = Number(val);
  if (!Number.isFinite(num)) return fallback;
  return Math.max(min, Math.min(max, num));
}

function loadDisplayPrefs() {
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
      wordWrap: typeof parsed.wordWrap === "boolean" ? parsed.wordWrap : DEFAULT_DISPLAY_PREFS.wordWrap,
      scrollSync: typeof parsed.scrollSync === "boolean" ? parsed.scrollSync : DEFAULT_DISPLAY_PREFS.scrollSync,
      outlineOpen: typeof parsed.outlineOpen === "boolean" ? parsed.outlineOpen : DEFAULT_DISPLAY_PREFS.outlineOpen,
      restoreSession: typeof parsed.restoreSession === "boolean" ? parsed.restoreSession : DEFAULT_DISPLAY_PREFS.restoreSession,
      zoomPercent: Math.round(clampNumber(parsed.zoomPercent, 70, 220, DEFAULT_DISPLAY_PREFS.zoomPercent) / 10) * 10,
      editorFontFamily: safeCssFontFamily(parsed.editorFontFamily) || DEFAULT_DISPLAY_PREFS.editorFontFamily,
      editorFontSizePx: Math.round(clampNumber(parsed.editorFontSizePx, 11, 28, DEFAULT_DISPLAY_PREFS.editorFontSizePx)),
      previewFontFamily: safeCssFontFamily(parsed.previewFontFamily) || DEFAULT_DISPLAY_PREFS.previewFontFamily,
      previewFontSizePx: Math.round(clampNumber(parsed.previewFontSizePx, 11, 28, DEFAULT_DISPLAY_PREFS.previewFontSizePx)),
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
    wordWrap: Boolean(prefs.wordWrap),
    scrollSync: Boolean(prefs.scrollSync),
    outlineOpen: Boolean(prefs.outlineOpen),
    restoreSession: typeof prefs.restoreSession === "boolean" ? prefs.restoreSession : DEFAULT_DISPLAY_PREFS.restoreSession,
    zoom: Math.round(clampNumber(prefs.zoomPercent, 70, 220, DEFAULT_DISPLAY_PREFS.zoomPercent)),
    editorFont: toBackendFontValue(prefs.editorFontFamily, DEFAULT_DISPLAY_PREFS.editorFontFamily),
    editorFontSizePx: Math.round(clampNumber(prefs.editorFontSizePx, 11, 28, DEFAULT_DISPLAY_PREFS.editorFontSizePx)),
    previewFont: toBackendFontValue(prefs.previewFontFamily, DEFAULT_DISPLAY_PREFS.previewFontFamily),
    previewFontSizePx: Math.round(clampNumber(prefs.previewFontSizePx, 11, 28, DEFAULT_DISPLAY_PREFS.previewFontSizePx)),
  };
}

function fromBackendDisplayPrefs(backendPrefs, basePrefs = DEFAULT_DISPLAY_PREFS) {
  return {
    wordWrap: typeof backendPrefs.wordWrap === "boolean" ? backendPrefs.wordWrap : basePrefs.wordWrap,
    scrollSync: typeof backendPrefs.scrollSync === "boolean" ? backendPrefs.scrollSync : basePrefs.scrollSync,
    outlineOpen: typeof backendPrefs.outlineOpen === "boolean" ? backendPrefs.outlineOpen : basePrefs.outlineOpen,
    restoreSession: typeof backendPrefs.restoreSession === "boolean" ? backendPrefs.restoreSession : basePrefs.restoreSession,
    zoomPercent: Math.round(clampNumber(backendPrefs.zoom, 70, 220, basePrefs.zoomPercent) / 10) * 10,
    editorFontFamily: fromBackendFontValue(backendPrefs.editorFont, DEFAULT_DISPLAY_PREFS.editorFontFamily),
    editorFontSizePx: Math.round(clampNumber(backendPrefs.editorFontSizePx, 11, 28, basePrefs.editorFontSizePx)),
    previewFontFamily: fromBackendFontValue(backendPrefs.previewFont, DEFAULT_DISPLAY_PREFS.previewFontFamily),
    previewFontSizePx: Math.round(clampNumber(backendPrefs.previewFontSizePx, 11, 28, basePrefs.previewFontSizePx)),
  };
}

function saveDisplayPrefsCache() {
  try {
    localStorage.setItem(DISPLAY_PREFS_KEY, JSON.stringify(state.displayPrefs));
  } catch {
    // ignore storage errors
  }
}

function persistDisplayPrefsToBackend(prefs, { immediate = false } = {}) {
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

async function syncDisplayPrefsFromBackend() {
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

function saveDisplayPrefs({ immediate = false } = {}) {
  state.displayPrefsUserMutationSeq += 1;
  saveDisplayPrefsCache();
  persistDisplayPrefsToBackend(state.displayPrefs, { immediate });
}

function flushDisplayPrefsSave() {
  if (displayPrefsSaveTimer !== null) {
    clearTimeout(displayPrefsSaveTimer);
    displayPrefsSaveTimer = null;
    persistDisplayPrefsToBackend(state.displayPrefs, { immediate: true });
  }
}

function applyDisplayPrefs({ persist = true, immediate = false } = {}) {
  const prefs = state.displayPrefs;
  const scale = prefs.zoomPercent / 100;
  const editorFontSize = `${(prefs.editorFontSizePx * scale).toFixed(2)}px`;
  const previewFontSize = `${(prefs.previewFontSizePx * scale).toFixed(2)}px`;

  document.documentElement.style.setProperty("--editor-font-family", prefs.editorFontFamily);
  document.documentElement.style.setProperty("--editor-font-size", editorFontSize);
  document.documentElement.style.setProperty("--preview-font-family", prefs.previewFontFamily);
  document.documentElement.style.setProperty("--preview-font-size", previewFontSize);

  dom.editorPane.classList.toggle("no-wrap", !prefs.wordWrap);
  setMenuItemChecked(dom.miWordWrap, prefs.wordWrap);
  setMenuItemChecked(dom.miScrollSync, prefs.scrollSync);
  setMenuItemChecked(dom.miOutline, prefs.outlineOpen);
  if (dom.btnOutline) {
    dom.btnOutline.classList.toggle("active", prefs.outlineOpen);
    dom.btnOutline.setAttribute("aria-pressed", String(prefs.outlineOpen));
  }
  if (dom.outlinePane) {
    dom.outlinePane.classList.toggle("hidden", !prefs.outlineOpen);
  }
  if (dom.statusZoom) {
    dom.statusZoom.textContent = `${prefs.zoomPercent}%`;
  }
  if (persist) {
    saveDisplayPrefs({ immediate });
  }
  if (editorView) {
    editorView.dispatch({
      effects: lineWrapCompartment.reconfigure(prefs.wordWrap ? EditorView.lineWrapping : []),
    });
    if (prefs.wordWrap) {
      editorView.scrollDOM.scrollLeft = 0;
    }
    requestEditorMeasure();
  }
}

function setWordWrap(enabled) {
  state.displayPrefs.wordWrap = Boolean(enabled);
  if (dom.dsWordWrap) dom.dsWordWrap.checked = state.displayPrefs.wordWrap;
  applyDisplayPrefs({ immediate: true });
}

function setScrollSync(enabled) {
  state.displayPrefs.scrollSync = Boolean(enabled);
  if (dom.dsScrollSync) dom.dsScrollSync.checked = state.displayPrefs.scrollSync;
  applyDisplayPrefs({ persist: true, immediate: true });
}

function setOutlineOpen(enabled) {
  state.displayPrefs.outlineOpen = Boolean(enabled);
  applyDisplayPrefs({ persist: true, immediate: true });
  requestEditorMeasure();
  if (state.displayPrefs.outlineOpen) {
    renderOutline(getEditorText());
  }
}

function setZoomPercent(nextPercent, { immediate = false } = {}) {
  const clamped = Math.max(70, Math.min(220, Math.round(nextPercent / 10) * 10));
  state.displayPrefs.zoomPercent = clamped;
  if (dom.dsZoomPercent) dom.dsZoomPercent.value = String(clamped);
  applyDisplayPrefs({ immediate });
  setStatusMessage(`縮放：${clamped}%`, false, 1800);
}

function adjustZoom(delta) {
  setZoomPercent(state.displayPrefs.zoomPercent + delta);
}

function setDisplayStatus(msg, isError = false) {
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

function fillDisplaySettingsForm() {
  const p = state.displayPrefs;
  dom.dsEditorFont.value = p.editorFontFamily;
  dom.dsEditorSize.value = String(p.editorFontSizePx);
  dom.dsPreviewFont.value = p.previewFontFamily;
  dom.dsPreviewSize.value = String(p.previewFontSizePx);
  dom.dsZoomPercent.value = String(p.zoomPercent);
  dom.dsWordWrap.checked = p.wordWrap;
  if (dom.dsScrollSync) dom.dsScrollSync.checked = p.scrollSync;
  if (dom.dsRestoreSession) dom.dsRestoreSession.checked = Boolean(p.restoreSession);
}

function openDisplayModal() {
  if (state.themeModalOpen) closeThemeModal();
  if (state.exportModalOpen) closeExportModal();
  state.displayModalOpen = true;
  setDisplayStatus("");
  fillDisplaySettingsForm();
  dom.displayModalBackdrop.classList.remove("hidden");
  dom.dsEditorFont.focus();
}

function closeDisplayModal() {
  flushDisplayPrefsSave();
  state.displayModalOpen = false;
  dom.displayModalBackdrop.classList.add("hidden");
  focusEditor();
}

function updateCursorAndCounts() {
  if (!editorView) {
    dom.statusCursor.textContent = "Ln 1, Col 1";
    dom.statusCounts.textContent = "1 行 · 0 字";
    updateActiveOutlineItem(-1);
    return;
  }
  const doc = editorView.state.doc;
  const pos = editorView.state.selection.main.head;
  const line = doc.lineAt(pos);
  const col = pos - line.from + 1;

  dom.statusCursor.textContent = `Ln ${line.number}, Col ${col}`;
  dom.statusCounts.textContent = `${doc.lines} 行 · ${doc.length} 字`;
  updateActiveOutlineItem(line.number);
}

// ---------- Markdown Outline / TOC (Issue #20) ----------

function cleanInlineMarkdown(raw) {
  let text = String(raw).trim();
  let prev = "";
  while (text !== prev) {
    prev = text;
    text = text
      .replace(/`([^`]+)`/g, "$1")
      .replace(/\*\*([^*]+)\*\*/g, "$1")
      .replace(/__([^_]+)__/g, "$1")
      .replace(/\*([^*]+)\*/g, "$1")
      .replace(/(^|\s)_([^_]+)_($|\s)/g, "$1$2$3");
  }
  return text.trim();
}

export function extractMarkdownHeadings(text) {
  const src = typeof text === "string" ? text : "";
  const headings = [];
  let offset = 0;
  let lfOffset = 0;
  let lineNumber = 1;
  let fenceChar = null;
  let fenceLen = 0;

  while (offset <= src.length) {
    const nextLf = src.indexOf("\n", offset);
    const lineEnd = nextLf === -1 ? src.length : nextLf;
    const rawLine = src.slice(offset, lineEnd);
    const line = rawLine.endsWith("\r") ? rawLine.slice(0, -1) : rawLine;

    if (fenceChar) {
      const closeMatch = new RegExp(`^ {0,3}${fenceChar}{${fenceLen},}[ \\t]*$`).exec(line);
      if (closeMatch) {
        fenceChar = null;
        fenceLen = 0;
      }
    } else {
      const openMatch = /^ {0,3}(`{3,}|~{3,})/.exec(line);
      if (
        openMatch &&
        !(openMatch[1][0] === "`" && line.slice(openMatch[0].length).includes("`"))
      ) {
        fenceChar = openMatch[1][0];
        fenceLen = openMatch[1].length;
      } else {
        const headingMatch = /^ {0,3}(#{1,6})[ \t]+(.+?)(?:[ \t]+#+[ \t]*)?$/.exec(line);
        if (headingMatch) {
          const level = headingMatch[1].length;
          const cleaned = cleanInlineMarkdown(headingMatch[2]);
          if (cleaned) {
            headings.push({
              level,
              text: cleaned,
              lineNumber,
              from: lfOffset,
            });
          }
        }
      }
    }

    if (nextLf === -1) break;
    offset = nextLf + 1;
    lfOffset += line.length + 1;
    lineNumber += 1;
  }

  return headings;
}

function updateActiveOutlineItem(currentLine) {
  if (!dom.outlineList || state.outlineHeadings.length === 0) {
    state.activeOutlineLine = -1;
    return;
  }
  let activeLine = -1;
  for (const h of state.outlineHeadings) {
    if (h.lineNumber <= currentLine) {
      activeLine = h.lineNumber;
    } else {
      break;
    }
  }
  if (activeLine === state.activeOutlineLine) return;
  state.activeOutlineLine = activeLine;
  const items = dom.outlineList.querySelectorAll(".outline-item");
  for (const el of items) {
    el.classList.toggle("active", Number(el.dataset.lineNumber) === activeLine);
  }
}

function jumpToHeading(heading) {
  if (!editorView) return;
  if (state.viewMode === "preview") {
    setViewMode("split");
  }
  const doc = editorView.state.doc;
  const targetLine = Math.max(1, Math.min(doc.lines, heading.lineNumber));
  const pos = doc.line(targetLine).from;
  editorView.dispatch({
    selection: { anchor: pos },
    effects: EditorView.scrollIntoView(pos, { y: "start" }),
  });
  editorView.focus();
  updateCursorAndCounts();
}

function renderOutline(text) {
  if (!dom.outlineList) return;
  const headings = extractMarkdownHeadings(text);
  state.outlineHeadings = headings;
  state.activeOutlineLine = -1;
  dom.outlineList.textContent = "";

  if (headings.length === 0) {
    const empty = document.createElement("div");
    empty.className = "outline-empty";
    empty.textContent = "此文件尚無標題";
    dom.outlineList.appendChild(empty);
    return;
  }

  const frag = document.createDocumentFragment();
  for (const heading of headings) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "outline-item";
    btn.setAttribute("role", "listitem");
    btn.dataset.lineNumber = String(heading.lineNumber);
    btn.style.setProperty("--heading-level", String(heading.level));
    btn.textContent = heading.text;
    btn.title = `H${heading.level} · 第 ${heading.lineNumber} 行：${heading.text}`;
    btn.addEventListener("click", () => jumpToHeading(heading));
    frag.appendChild(btn);
  }
  dom.outlineList.appendChild(frag);

  if (editorView) {
    const pos = editorView.state.selection.main.head;
    const line = editorView.state.doc.lineAt(pos);
    updateActiveOutlineItem(line.number);
  }
}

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

function applyEditorPerformanceMode(active) {
  if (!editorView) return;
  const wantReadOnly = Boolean(active?.readOnly);
  const wantDisableSyntax = Boolean(active?.readOnly || active?.isLargeFile);
  const effects = [];

  if (wantReadOnly !== state.editorReadOnly) {
    state.editorReadOnly = wantReadOnly;
    effects.push(
      readOnlyCompartment.reconfigure(
        wantReadOnly ? [EditorState.readOnly.of(true), EditorView.editable.of(false)] : []
      )
    );
  }

  if (wantDisableSyntax !== state.editorSyntaxDisabled) {
    state.editorSyntaxDisabled = wantDisableSyntax;
    effects.push(
      syntaxHighlightCompartment.reconfigure(
        wantDisableSyntax
          ? []
          : [
              markdown({ base: markdownLanguage, codeLanguages, extensions: [leafmarkMarkdownStyleExt] }),
              syntaxHighlighting(leafmarkHighlightStyle),
            ]
      )
    );
  }

  if (effects.length > 0) {
    editorView.dispatch({ effects });
    requestEditorMeasure();
  }
}

function updateToolbarForActiveTab(active) {
  const isReadOnly = Boolean(active?.readOnly);
  const roTitle = "此檔案超過 20 MB，僅供唯讀分段檢視";
  if (dom.btnSave) {
    dom.btnSave.disabled = isReadOnly;
    dom.btnSave.title = isReadOnly ? roTitle : "存檔 (Ctrl+S)";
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
  if (dom.miPrint) {
    dom.miPrint.disabled = isReadOnly;
    dom.miPrint.title = isReadOnly ? roTitle : "";
  }
  for (const btn of dom.modeButtons) {
    if (btn.dataset.mode === "split" || btn.dataset.mode === "preview") {
      btn.disabled = isReadOnly;
      btn.title = isReadOnly
        ? roTitle
        : btn.dataset.mode === "split"
          ? "雙欄即時預覽"
          : "純預覽模式";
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
    setStatusMessage(`已載入第 ${loadedPage} / ${loadedCount} 頁`, false, 2000);
  } catch (err) {
    if (seq !== state.chunkLoadSeq || state.workspace.activeTabId !== tabId) return;
    setStatusMessage(`切換區段失敗：${err}`, true, 6000);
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
    dom.largeFileText.textContent =
      `唯讀分段檢視（${sizeText}）：超過 20 MB 僅供唯讀分段檢視，不可編輯或存檔（第 ${currentPage} / ${chunkCount} 頁）`;

    const prevBtn = document.createElement("button");
    prevBtn.type = "button";
    prevBtn.className = "action-btn";
    prevBtn.textContent = "上一頁";
    prevBtn.disabled = chunkIndex <= 0;
    prevBtn.addEventListener("click", () => loadTabChunk(chunkIndex - 1));

    const pageInput = document.createElement("input");
    pageInput.type = "number";
    pageInput.className = "chunk-page-input";
    pageInput.min = "1";
    pageInput.max = String(chunkCount);
    pageInput.value = String(currentPage);
    pageInput.setAttribute("aria-label", "跳轉頁碼");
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
    totalLabel.textContent = `/ ${chunkCount} 頁`;

    const nextBtn = document.createElement("button");
    nextBtn.type = "button";
    nextBtn.className = "action-btn";
    nextBtn.textContent = "下一頁";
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
  dom.largeFileText.textContent =
    `大檔模式（${sizeText}）：已暫停即時預覽、語法高亮與自動大綱以維持流暢（保留自動折行）`;

  const refreshBtn = document.createElement("button");
  refreshBtn.type = "button";
  refreshBtn.className = "action-btn";
  refreshBtn.textContent = "手動更新預覽";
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
    dom.statusPath.textContent = "無開啟文件";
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

  dom.statusPath.textContent = active.path || `${active.title}（未儲存）`;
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
      empty.textContent = "大檔／唯讀模式已暫停自動大綱";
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
        setStatusMessage(`同步內容失敗：${err}`, true);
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
    setStatusMessage("此檔案超過 20 MB，僅供唯讀分段檢視", true, 3000);
    return;
  }
  const activeId = active.id;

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
  const active = state.workspace.activeTab;
  if (!active) return;
  if (active.readOnly) {
    setStatusMessage("此檔案超過 20 MB，僅供唯讀分段檢視", true, 3000);
    return;
  }
  const activeId = active.id;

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

async function saveTabById(tabId, forceSaveAs = false, forceOverwrite = false) {
  await flushPendingEdit();
  const tabSummary = state.workspace.tabs.find((t) => t.id === tabId);
  if (!tabSummary) return false;

  try {
    if (!forceSaveAs && tabSummary.path) {
      const res = await invoke("save_tab", { tabId, forceOverwrite });
      state.externalChanges.delete(tabId);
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
    state.externalChanges.delete(tabId);
    applyWorkspace(res.workspace);
    setStatusMessage(`已另存：${res.path}`);
    return true;
  } catch (err) {
    const msg = String(err);
    if (!forceSaveAs && !forceOverwrite && msg.includes("EXTERNAL_CONFLICT")) {
      checkExternalChanges({ force: true });
      const choice = await showModal({
        title: "檔案外部修改衝突",
        body: `「${tabSummary.title}」已在外部被其他程式修改。直接存檔將覆蓋外部變更，請問要如何處理？`,
        buttons: [
          { label: "取消", value: "cancel" },
          { label: "另存新檔", value: "save_as" },
          { label: "重新載入（放棄本地）", value: "reload" },
          { label: "覆蓋寫入", value: "overwrite", variant: "danger" },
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
      setStatusMessage("已取消覆蓋寫入");
      return false;
    }
    setStatusMessage(`存檔失敗：${msg}`, true, 7000);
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
    setStatusMessage("已從磁碟重新載入（可按 Ctrl+Z 復原）");
    if (state.searchOpen) {
      runSearch();
    }
  } catch (err) {
    setStatusMessage(`重新載入失敗：${err}`, true, 7000);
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
    dom.externalChangeText.textContent = `「${active.title}」已在外部被刪除或移動。`;
    const resaveBtn = document.createElement("button");
    resaveBtn.type = "button";
    resaveBtn.className = "action-btn primary";
    resaveBtn.textContent = "重新存檔";
    resaveBtn.addEventListener("click", () => saveTabById(active.id, false, true));

    const ignoreBtn = document.createElement("button");
    ignoreBtn.type = "button";
    ignoreBtn.className = "action-btn";
    ignoreBtn.textContent = "忽略";
    ignoreBtn.addEventListener("click", () => handleDismissExternalChange(active.id));

    dom.externalChangeActions.appendChild(resaveBtn);
    dom.externalChangeActions.appendChild(ignoreBtn);
  } else if (isDirty) {
    dom.externalChangeText.textContent = `「${active.title}」已在外部被修改，且您有未儲存的本地變更。`;
    const reloadBtn = document.createElement("button");
    reloadBtn.type = "button";
    reloadBtn.className = "action-btn danger";
    reloadBtn.textContent = "重新載入（放棄本地）";
    reloadBtn.addEventListener("click", () => handleReloadTabFromDisk(active.id));

    const keepBtn = document.createElement("button");
    keepBtn.type = "button";
    keepBtn.className = "action-btn";
    keepBtn.textContent = "保留本地";
    keepBtn.addEventListener("click", () => handleDismissExternalChange(active.id));

    dom.externalChangeActions.appendChild(reloadBtn);
    dom.externalChangeActions.appendChild(keepBtn);
  } else {
    dom.externalChangeText.textContent = `「${active.title}」已在外部被修改。`;
    const reloadBtn = document.createElement("button");
    reloadBtn.type = "button";
    reloadBtn.className = "action-btn primary";
    reloadBtn.textContent = "重新載入";
    reloadBtn.addEventListener("click", () => handleReloadTabFromDisk(active.id));

    const ignoreBtn = document.createElement("button");
    ignoreBtn.type = "button";
    ignoreBtn.className = "action-btn";
    ignoreBtn.textContent = "忽略";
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

// ---------- Desktop Menubar & Recent Files Submenu ----------

function closeRecentFilesMenu() {
  state.recentMenuSeq += 1;
  if (!state.recentMenuOpen) return;
  state.recentMenuOpen = false;
  if (dom.recentFilesMenu) {
    dom.recentFilesMenu.classList.add("hidden");
  }
  if (dom.miRecentFiles) {
    dom.miRecentFiles.setAttribute("aria-expanded", "false");
  }
}

function closeMenubar() {
  closeRecentFilesMenu();
  if (!state.activeMenu) return;
  state.activeMenu = null;
  for (const dd of dom.menuDropdowns) {
    dd.classList.add("hidden");
  }
  for (const tr of dom.menuTriggers) {
    tr.setAttribute("aria-expanded", "false");
  }
}

function openMenubarMenu(name) {
  if (!name) {
    closeMenubar();
    return;
  }
  closeRecentFilesMenu();
  state.activeMenu = name;
  for (const dd of dom.menuDropdowns) {
    dd.classList.toggle("hidden", dd.dataset.menu !== name);
  }
  for (const tr of dom.menuTriggers) {
    tr.setAttribute("aria-expanded", String(tr.dataset.menu === name));
  }
}

function runMenuAction(fn) {
  closeMenubar();
  fn();
}

function splitFileDisplay(fullPath) {
  const raw = String(fullPath || "");
  const lastSep = Math.max(raw.lastIndexOf("/"), raw.lastIndexOf("\\"));
  if (lastSep === -1) {
    return { name: raw, dir: "" };
  }
  const name = raw.slice(lastSep + 1) || raw;
  const dir = raw.slice(0, lastSep);
  return { name, dir };
}

function shortenPathForDisplay(dirPath, maxLen = 48) {
  if (!dirPath || dirPath.length <= maxLen) return dirPath;
  return "…" + dirPath.slice(-(maxLen - 1));
}

async function renderRecentFilesMenu(seq) {
  if (!dom.recentFilesMenu) return false;

  let files = [];
  try {
    const res = await invoke("get_recent_files");
    files = Array.isArray(res) ? res : [];
  } catch {
    files = [];
  }

  if (seq !== state.recentMenuSeq || !state.recentMenuOpen || state.activeMenu !== "file") {
    return false;
  }

  dom.recentFilesMenu.textContent = "";

  if (files.length === 0) {
    const empty = document.createElement("div");
    empty.className = "recent-menu-empty";
    empty.textContent = "尚無近期檔案";
    dom.recentFilesMenu.appendChild(empty);
    return true;
  }

  const frag = document.createDocumentFragment();
  for (const fullPath of files.slice(0, 15)) {
    const { name, dir } = splitFileDisplay(fullPath);
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "recent-file-item";
    btn.setAttribute("role", "menuitem");
    btn.title = fullPath;

    const nameEl = document.createElement("span");
    nameEl.className = "recent-file-name";
    nameEl.textContent = name;
    btn.appendChild(nameEl);

    if (dir) {
      const pathEl = document.createElement("span");
      pathEl.className = "recent-file-path";
      pathEl.textContent = shortenPathForDisplay(dir);
      btn.appendChild(pathEl);
    }

    btn.addEventListener("click", () => {
      closeMenubar();
      openFilePaths([fullPath]);
    });
    frag.appendChild(btn);
  }

  const sep = document.createElement("div");
  sep.className = "recent-menu-sep";
  frag.appendChild(sep);

  const clearBtn = document.createElement("button");
  clearBtn.type = "button";
  clearBtn.className = "recent-menu-clear";
  clearBtn.setAttribute("role", "menuitem");
  clearBtn.textContent = "清除近期紀錄";
  clearBtn.addEventListener("click", async () => {
    try {
      await invoke("clear_recent_files");
      setStatusMessage("已清除近期檔案紀錄");
    } catch (err) {
      setStatusMessage(`清除失敗：${err}`, true);
    }
    closeMenubar();
  });
  frag.appendChild(clearBtn);

  dom.recentFilesMenu.appendChild(frag);
  return true;
}

async function openRecentFilesSubmenu() {
  if (state.recentMenuOpen) return;
  const seq = ++state.recentMenuSeq;
  state.recentMenuOpen = true;
  const rendered = await renderRecentFilesMenu(seq);
  if (!rendered || seq !== state.recentMenuSeq || !state.recentMenuOpen || state.activeMenu !== "file") {
    return;
  }
  if (dom.recentFilesMenu) {
    dom.recentFilesMenu.classList.remove("hidden");
  }
  if (dom.miRecentFiles) {
    dom.miRecentFiles.setAttribute("aria-expanded", "true");
  }
}

async function handleSaveActive() {
  const active = state.workspace.activeTab;
  if (!active) return;
  if (active.readOnly) {
    setStatusMessage("此檔案超過 20 MB，僅供唯讀分段檢視，不可存檔", true, 3500);
    return;
  }
  await saveTabById(active.id, false);
}

async function handleSaveAsActive() {
  const active = state.workspace.activeTab;
  if (!active) return;
  if (active.readOnly) {
    setStatusMessage("此檔案超過 20 MB，僅供唯讀分段檢視，不可另存", true, 3500);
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

    const conflictEntries = (res.failed || []).filter((f) =>
      String(f.error || "").includes("EXTERNAL_CONFLICT")
    );
    const parts = [];
    if (res.saved.length > 0) {
      parts.push(`已儲存 ${res.saved.length} 個檔案`);
    }
    if (res.needsSaveAs.length > 0) {
      const names = res.needsSaveAs.map((t) => t.title).join("、");
      parts.push(`${res.needsSaveAs.length} 個未命名頁籤需另存新檔（${names}）`);
    }
    if (conflictEntries.length > 0) {
      const names = conflictEntries.map((f) => f.title).join("、");
      parts.push(`${conflictEntries.length} 個檔案因外部衝突未覆蓋（${names}）`);
    }
    const otherFailedCount = (res.failed || []).length - conflictEntries.length;
    if (otherFailedCount > 0) {
      parts.push(`${otherFailedCount} 個檔案存檔失敗`);
    }

    if (parts.length === 0) {
      setStatusMessage("所有頁籤皆已儲存，無需變更");
    } else {
      setStatusMessage(parts.join("；"), res.failed.length > 0, 7000);
    }

    if (conflictEntries.length > 0) {
      checkExternalChanges({ force: true });
      await showModal({
        title: "部分檔案發生外部修改衝突",
        body: "以下檔案已在外部被修改，為避免覆蓋外部變更，全部存檔已跳過這些檔案，請逐一處理：",
        listItems: conflictEntries.map((f) => f.title),
        buttons: [{ label: "知道了", value: "ok", variant: "primary" }],
      });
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
      state.externalChanges.delete(tabId);
      applyWorkspace(res.workspace, { preserveEditorFocus: true });
      renderExternalChangeBanner();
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
        state.externalChanges.delete(tabId);
        applyWorkspace(forced.workspace, { preserveEditorFocus: true });
        renderExternalChangeBanner();
        if (state.searchOpen) runSearch();
      } else if (choice === "save") {
        const ok = await saveTabById(tabId, false);
        if (ok) {
          const closed = await invoke("close_tab", { tabId, force: false });
          state.externalChanges.delete(tabId);
          applyWorkspace(closed.workspace, { preserveEditorFocus: true });
          renderExternalChangeBanner();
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

// ---------- Go To Line & Line Ending Toggle (Issue #22) ----------

function openGotoLineDialog() {
  if (!editorView || state.workspace.activeTabId == null) return;
  if (state.modalOpen || state.exportModalOpen || state.themeModalOpen || state.displayModalOpen) {
    return;
  }
  const doc = editorView.state.doc;
  const currentLine = doc.lineAt(editorView.state.selection.main.head).number;
  state.gotoLineOpen = true;
  dom.gotoLineLabel.textContent = `行號 (1..${doc.lines})`;
  dom.gotoLineInput.max = String(doc.lines);
  dom.gotoLineInput.value = String(currentLine);
  dom.gotoLineBackdrop.classList.remove("hidden");
  dom.gotoLineInput.focus();
  dom.gotoLineInput.select();
}

function closeGotoLineDialog({ restoreFocus = true } = {}) {
  if (!state.gotoLineOpen) return;
  state.gotoLineOpen = false;
  dom.gotoLineBackdrop.classList.add("hidden");
  if (restoreFocus) {
    focusEditor();
  }
}

function handleGotoLineSubmit(e) {
  e.preventDefault();
  if (!editorView) {
    closeGotoLineDialog({ restoreFocus: false });
    return;
  }
  const raw = parseInt(dom.gotoLineInput.value, 10);
  if (!Number.isFinite(raw)) {
    dom.gotoLineInput.focus();
    dom.gotoLineInput.select();
    return;
  }
  const totalLines = editorView.state.doc.lines;
  const targetLine = Math.max(1, Math.min(totalLines, raw));
  const line = editorView.state.doc.line(targetLine);
  if (state.viewMode === "preview") {
    setViewMode("split");
  }
  closeGotoLineDialog({ restoreFocus: false });
  editorView.dispatch({
    selection: { anchor: line.from },
    effects: EditorView.scrollIntoView(line.from, { y: "center" }),
  });
  editorView.focus();
  updateCursorAndCounts();
}

async function handleToggleLineEnding() {
  const active = state.workspace.activeTab;
  if (!active) return;
  if (active.readOnly) {
    setStatusMessage("此檔案超過 20 MB，僅供唯讀分段檢視，不可切換換行符", true, 3500);
    return;
  }
  await flushPendingEdit();
  const nextEol = active.lineEnding === "CRLF" ? "LF" : "CRLF";
  try {
    const snapshot = await invoke("set_tab_line_ending", {
      tabId: active.id,
      lineEnding: nextEol,
    });
    applyWorkspace(snapshot, { preserveEditorFocus: true });
    setStatusMessage(`已切換換行符為 ${nextEol}`);
  } catch (err) {
    setStatusMessage(`切換換行符失敗：${err}`, true);
  }
}

// ---------- Multi-File Search & Replace ----------

function getSearchDialogMinTop() {
  const toolbarBottom = dom.toolbar ? dom.toolbar.getBoundingClientRect().bottom : 0;
  return Math.max(8, Math.ceil(toolbarBottom) + 6);
}

function clampSearchDialogPosition(left, top) {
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

function applySearchDialogPosition(pos) {
  if (!dom.searchDialog || !pos) return;
  const clamped = clampSearchDialogPosition(pos.left, pos.top);
  state.searchDialogPos = clamped;
  dom.searchDialog.style.left = `${clamped.left}px`;
  dom.searchDialog.style.top = `${clamped.top}px`;
  dom.searchDialog.style.right = "auto";
}

function setupSearchDialogDrag() {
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

  window.addEventListener("resize", () => {
    if (!state.searchOpen) return;
    if (state.searchDialogPos) {
      applySearchDialogPosition(state.searchDialogPos);
    } else if (dom.searchDialog) {
      dom.searchDialog.style.top = `${getSearchDialogMinTop()}px`;
    }
  });
}

function readSingleLineSelection() {
  if (!editorView) return null;
  const sel = editorView.state.selection.main;
  if (sel.empty) return null;
  const selected = editorView.state.sliceDoc(sel.from, sel.to);
  if (selected.includes("\n") || selected.length > 120) return null;
  return selected;
}

function openSearchPanel(scope = null, focusTarget = "search") {
  state.searchOpen = true;
  dom.searchDialog.classList.remove("hidden");
  dom.btnSearch.classList.add("active");

  if (state.searchDialogPos) {
    applySearchDialogPosition(state.searchDialogPos);
  } else if (dom.searchDialog) {
    dom.searchDialog.style.top = `${getSearchDialogMinTop()}px`;
  }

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

function closeSearchPanel() {
  state.searchOpen = false;
  dom.searchDialog.classList.add("hidden");
  dom.btnSearch.classList.remove("active");
  focusEditor();
}

async function stepSearchMatch(delta) {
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
    dom.searchSummary.textContent = "0 / 0";
    return;
  }

  const tabCount = new Set(matches.map((m) => m.tabId)).size;
  const currentNum = state.activeMatchIndex >= 0 ? state.activeMatchIndex + 1 : 0;
  dom.searchSummary.textContent =
    state.searchOptions.scope === "allOpenTabs"
      ? `${currentNum} / ${matches.length}（${tabCount} 頁籤）`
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
  if (state.searchDialogPos) {
    applySearchDialogPosition(state.searchDialogPos);
  } else if (dom.searchDialog) {
    dom.searchDialog.style.top = `${getSearchDialogMinTop()}px`;
  }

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

async function jumpToMatch(index, shouldFocusEditor = true) {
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

  if (editorView) {
    const docLen = editorView.state.doc.length;
    const anchor = Math.max(0, Math.min(docLen, match.utf16Start));
    const head = Math.max(0, Math.min(docLen, match.utf16End));
    editorView.dispatch({
      selection: { anchor, head },
      effects: EditorView.scrollIntoView(anchor, { y: "center" }),
    });
    updateCursorAndCounts();
    if (shouldFocusEditor) {
      editorView.focus();
    }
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
      setStatusMessage(`更新失敗：${err}`, true);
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
}

// ---------- Export PDF & Print Isolation (Issue #7 / #9) ----------

const DEFAULT_HEADINGS = {
  h1: { sizePt: 20, color: "#1d4ed8" },
  h2: { sizePt: 16, color: "#2563eb" },
  h3: { sizePt: 13.5, color: "#0369a1" },
  h4: { sizePt: 12, color: "#334155" },
  h5: { sizePt: 11, color: "#475569" },
  h6: { sizePt: 10.5, color: "#64748b" },
};

function normalizeHeadings(headings) {
  const src = headings || {};
  return {
    h1: { sizePt: src.h1?.sizePt ?? DEFAULT_HEADINGS.h1.sizePt, color: src.h1?.color || DEFAULT_HEADINGS.h1.color },
    h2: { sizePt: src.h2?.sizePt ?? DEFAULT_HEADINGS.h2.sizePt, color: src.h2?.color || DEFAULT_HEADINGS.h2.color },
    h3: { sizePt: src.h3?.sizePt ?? DEFAULT_HEADINGS.h3.sizePt, color: src.h3?.color || DEFAULT_HEADINGS.h3.color },
    h4: { sizePt: src.h4?.sizePt ?? DEFAULT_HEADINGS.h4.sizePt, color: src.h4?.color || DEFAULT_HEADINGS.h4.color },
    h5: { sizePt: src.h5?.sizePt ?? DEFAULT_HEADINGS.h5.sizePt, color: src.h5?.color || DEFAULT_HEADINGS.h5.color },
    h6: { sizePt: src.h6?.sizePt ?? DEFAULT_HEADINGS.h6.sizePt, color: src.h6?.color || DEFAULT_HEADINGS.h6.color },
  };
}

function setExportStatus(msg, isError = false) {
  if (!msg) {
    dom.exportStatus.classList.add("hidden");
    dom.exportStatus.textContent = "";
    dom.exportStatus.classList.remove("error");
    return;
  }
  dom.exportStatus.textContent = msg;
  dom.exportStatus.classList.toggle("error", isError);
  dom.exportStatus.classList.remove("hidden");
}

function applyExportSnapshot(snap) {
  state.exportStyles = Array.isArray(snap?.styles) ? snap.styles : [];
  state.activeExportStyleId = snap?.activeStyleId || "default";
  state.printStyleId = snap?.printStyleId || "print-bw";
  state.exportStylesDir = snap?.stylesDir || "";
  state.exportWarnings = Array.isArray(snap?.warnings) ? snap.warnings : [];

  if (dom.exportStylesDir) {
    dom.exportStylesDir.textContent = state.exportStylesDir || "—";
    dom.exportStylesDir.title = state.exportStylesDir || "";
  }
  if (dom.exportWarnings) {
    if (state.exportWarnings.length > 0) {
      dom.exportWarnings.textContent = `⚠ 部分樣式檔載入失敗（已略過）：\n${state.exportWarnings.join("\n")}`;
      dom.exportWarnings.classList.remove("hidden");
    } else {
      dom.exportWarnings.textContent = "";
      dom.exportWarnings.classList.add("hidden");
    }
  }
  populateExportStyleSelect();
}

function getSelectedExportStyle() {
  return (
    state.exportStyles.find((s) => s.id === state.activeExportStyleId) ||
    state.exportStyles[0] ||
    null
  );
}

function applyExportPreview(style) {
  if (!style) return;
  const bw = Boolean(style.grayscalePrint);
  const headings = normalizeHeadings(style.headings);
  const pageBg = bw ? "#ffffff" : style.pageBackground;
  const text = bw ? "#000000" : style.textColor;
  const h1Color = bw ? "#000000" : headings.h1.color;
  const h2Color = bw ? "#111111" : headings.h2.color;
  const h3Color = bw ? "#111111" : headings.h3.color;
  const link = bw ? "#000000" : style.linkColor;
  const codeBg = bw ? "#ffffff" : style.codeBg;
  const codeText = bw ? "#000000" : style.codeText;
  const codeBorder = bw ? "#444444" : style.codeBorder;
  const bqBorder = bw ? "#444444" : style.blockquoteBorder;
  const bqText = bw ? "#000000" : style.blockquoteText;

  const scalePt = (pt) => `${Math.max(8, Math.min(36, Number(pt) || 11))}pt`;

  dom.exportPreviewBox.style.background = pageBg;
  dom.exportPreviewBox.style.color = text;
  const safeBodyFont = safeCssFontFamily(style.fontFamily) || DEFAULT_PRINT_FONT_FAMILY;
  const safeCodeFont = safeCssFontFamily(style.codeFontFamily) || DEFAULT_PRINT_CODE_FONT_FAMILY;
  dom.exportPreviewBox.style.fontFamily = safeBodyFont;
  dom.exportPreviewBox.style.fontSize = `${Math.max(8, Math.min(18, Number(style.fontSizePt) || 11))}pt`;
  dom.exportPreviewBox.style.lineHeight = String(style.lineHeight || 1.65);

  dom.epH1.style.fontSize = scalePt(headings.h1.sizePt);
  dom.epH1.style.color = h1Color;
  dom.epH1.style.borderBottomColor = h1Color;
  dom.epH2.style.fontSize = scalePt(headings.h2.sizePt);
  dom.epH2.style.color = h2Color;
  dom.epH3.style.fontSize = scalePt(headings.h3.sizePt);
  dom.epH3.style.color = h3Color;

  dom.epP.style.color = text;
  dom.epLink.style.color = link;
  dom.epInlineCode.style.fontFamily = safeCodeFont;
  dom.epInlineCode.style.background = codeBg;
  dom.epInlineCode.style.color = codeText;
  dom.epInlineCode.style.borderColor = codeBorder;
  dom.epBlockquote.style.borderLeftColor = bqBorder;
  dom.epBlockquote.style.color = bqText;
  dom.epPre.style.fontFamily = safeCodeFont;
  dom.epPre.style.background = codeBg;
  dom.epPre.style.color = codeText;
  dom.epPre.style.borderColor = codeBorder;
  dom.epCode.style.fontFamily = safeCodeFont;
  dom.epCode.style.color = codeText;
}

function populateExportStyleSelect() {
  dom.exportStyleSelect.innerHTML = "";
  for (const s of state.exportStyles) {
    const opt = document.createElement("option");
    opt.value = s.id;
    const fileLabel = s.fileName || `${s.id}.json`;
    opt.textContent = `${s.name}（${fileLabel}）`;
    if (s.id === state.activeExportStyleId) {
      opt.selected = true;
    }
    dom.exportStyleSelect.appendChild(opt);
  }
  const selected = getSelectedExportStyle();
  // Default presets can be edited/overwritten, only deletion is protected.
  dom.btnExportEditStyle.disabled = !selected;
  dom.btnExportDeleteStyle.disabled = !selected || Boolean(selected.isDefaultPreset);
  applyExportPreview(selected);
}

async function loadExportStyles() {
  const snap = await invoke("list_export_styles");
  applyExportSnapshot(snap);
}

async function handleReloadExportStyles() {
  try {
    const snap = await invoke("reload_export_styles");
    applyExportSnapshot(snap);
    closeExportEditorPanel();
    setExportStatus(`已重新掃描 ${state.exportStyles.length} 個樣式設定檔`);
  } catch (err) {
    setExportStatus(`重新掃描失敗：${err}`, true);
  }
}

async function handleOpenExportStylesDir() {
  try {
    const dir = await invoke("open_export_styles_dir");
    setExportStatus(`已開啟資料夾：${dir}`);
  } catch (err) {
    setExportStatus(`開啟資料夾失敗：${err}`, true);
  }
}

function readStyleFromForm(overrideId = null) {
  const id = overrideId !== null ? overrideId : dom.esId.value.trim();
  return {
    id,
    name: dom.esName.value.trim(),
    pageBackground: dom.esPageBg.value,
    textColor: dom.esText.value,
    headings: {
      h1: { sizePt: Number(dom.esH1Size.value), color: dom.esH1Color.value },
      h2: { sizePt: Number(dom.esH2Size.value), color: dom.esH2Color.value },
      h3: { sizePt: Number(dom.esH3Size.value), color: dom.esH3Color.value },
      h4: { sizePt: Number(dom.esH4Size.value), color: dom.esH4Color.value },
      h5: { sizePt: Number(dom.esH5Size.value), color: dom.esH5Color.value },
      h6: { sizePt: Number(dom.esH6Size.value), color: dom.esH6Color.value },
    },
    linkColor: dom.esLink.value,
    codeBg: dom.esCodeBg.value,
    codeText: dom.esCodeText.value,
    codeBorder: dom.esCodeBorder.value,
    blockquoteBorder: dom.esBqBorder.value,
    blockquoteText: dom.esBqText.value,
    fontSizePt: Number(dom.esFontSize.value),
    lineHeight: Number(dom.esLineHeight.value),
    marginMm: Number(dom.esMargin.value),
    fontFamily: dom.esFontFamily.value.trim() || DEFAULT_PRINT_FONT_FAMILY,
    codeFontFamily: dom.esCodeFontFamily.value.trim() || DEFAULT_PRINT_CODE_FONT_FAMILY,
    grayscalePrint: dom.esGrayscale.checked,
  };
}

function normalizeColorForInput(raw, fallback = "#000000") {
  if (typeof raw !== "string") return fallback;
  const s = raw.trim().toLowerCase();
  if (/^#[0-9a-f]{6}$/.test(s)) return s;
  if (/^#[0-9a-f]{8}$/.test(s)) return s.slice(0, 7);
  if (/^#[0-9a-f]{3,4}$/.test(s)) {
    return `#${s[1]}${s[1]}${s[2]}${s[2]}${s[3]}${s[3]}`;
  }
  return fallback;
}

function fillStyleForm(style) {
  const h = normalizeHeadings(style.headings);
  dom.esId.value = style.id || "";
  dom.esName.value = style.name || "";
  dom.esH1Size.value = String(h.h1.sizePt);
  dom.esH1Color.value = normalizeColorForInput(h.h1.color, "#1d4ed8");
  dom.esH2Size.value = String(h.h2.sizePt);
  dom.esH2Color.value = normalizeColorForInput(h.h2.color, "#2563eb");
  dom.esH3Size.value = String(h.h3.sizePt);
  dom.esH3Color.value = normalizeColorForInput(h.h3.color, "#0369a1");
  dom.esH4Size.value = String(h.h4.sizePt);
  dom.esH4Color.value = normalizeColorForInput(h.h4.color, "#334155");
  dom.esH5Size.value = String(h.h5.sizePt);
  dom.esH5Color.value = normalizeColorForInput(h.h5.color, "#475569");
  dom.esH6Size.value = String(h.h6.sizePt);
  dom.esH6Color.value = normalizeColorForInput(h.h6.color, "#64748b");
  dom.esPageBg.value = normalizeColorForInput(style.pageBackground, "#ffffff");
  dom.esText.value = normalizeColorForInput(style.textColor, "#1f2937");
  dom.esLink.value = normalizeColorForInput(style.linkColor, "#1d4ed8");
  dom.esCodeBg.value = normalizeColorForInput(style.codeBg, "#f3f4f6");
  dom.esCodeText.value = normalizeColorForInput(style.codeText, "#111827");
  dom.esCodeBorder.value = normalizeColorForInput(style.codeBorder, "#d1d5db");
  dom.esBqBorder.value = normalizeColorForInput(style.blockquoteBorder, "#93c5fd");
  dom.esBqText.value = normalizeColorForInput(style.blockquoteText, "#374151");
  dom.esFontSize.value = String(style.fontSizePt ?? 11);
  dom.esLineHeight.value = String(style.lineHeight ?? 1.65);
  dom.esMargin.value = String(style.marginMm ?? 16);
  dom.esFontFamily.value = style.fontFamily || DEFAULT_PRINT_FONT_FAMILY;
  dom.esCodeFontFamily.value = style.codeFontFamily || DEFAULT_PRINT_CODE_FONT_FAMILY;
  dom.esGrayscale.checked = Boolean(style.grayscalePrint);
}

function openExportEditorPanel(style, isNew) {
  state.editingExportStyleId = isNew ? "" : style.id;
  dom.exportEditorTitle.textContent = isNew
    ? "新增設定檔（export-styles/*.json）"
    : `編輯設定檔：${style.fileName || `${style.id}.json`}`;
  dom.btnExportSaveStyle.classList.toggle("hidden", isNew);
  fillStyleForm(
    isNew
      ? { ...style, id: "", name: `${style.name} 副本` }
      : style
  );
  dom.exportEditorPanel.classList.remove("hidden");
  applyExportPreview(readStyleFromForm());
  if (isNew) {
    dom.esId.focus();
  } else {
    dom.esName.focus();
  }
}

function closeExportEditorPanel() {
  state.editingExportStyleId = null;
  dom.esId.readOnly = false;
  dom.exportEditorPanel.classList.add("hidden");
  applyExportPreview(getSelectedExportStyle());
}

async function openExportModal() {
  if (state.themeModalOpen) {
    closeThemeModal();
  }
  if (state.displayModalOpen) {
    closeDisplayModal();
  }
  await flushPendingEdit();
  if (state.workspace.activeTabId == null) {
    setStatusMessage("請先開啟或新增文件頁籤", true);
    return;
  }
  setExportStatus("");
  closeExportEditorPanel();
  try {
    await loadExportStyles();
  } catch (err) {
    setExportStatus(`載入匯出樣式失敗：${err}`, true);
  }
  state.exportModalOpen = true;
  dom.exportModalBackdrop.classList.remove("hidden");
  dom.exportStyleSelect?.focus();
}

function closeExportModal() {
  state.exportModalOpen = false;
  closeExportEditorPanel();
  dom.exportModalBackdrop.classList.add("hidden");
  focusEditor();
}

async function handleSaveExportStyle({ forceNew = false } = {}) {
  const targetId = forceNew ? dom.esId.value.trim() : (state.editingExportStyleId || "");
  const draft = readStyleFromForm(targetId);
  if (!draft.name) {
    setExportStatus("請輸入樣式顯示名稱", true);
    return;
  }
  if (forceNew) {
    if (!draft.id) {
      setExportStatus("另存新設定檔請輸入檔名 ID（例如：screen-blue）", true);
      dom.esId.focus();
      return;
    }
    const existing = state.exportStyles.find(
      (s) => s.id.toLowerCase() === draft.id.toLowerCase()
    );
    if (existing) {
      setExportStatus(
        `設定檔「${existing.fileName || `${existing.id}.json`}」已存在，請更換不同的檔名 ID`,
        true
      );
      dom.esId.focus();
      dom.esId.select();
      return;
    }
  } else if (!draft.id) {
    setExportStatus("找不到要覆寫的設定檔 ID，請改用「另存為新設定檔」", true);
    return;
  }
  try {
    const snap = await invoke("save_export_style", {
      style: draft,
      allowOverwrite: !forceNew,
    });
    const prevIds = new Set(state.exportStyles.map((s) => s.id));
    applyExportSnapshot(snap);
    const savedId =
      draft.id ||
      state.exportStyles.find((s) => !prevIds.has(s.id))?.id ||
      state.activeExportStyleId;
    if (savedId) {
      await invoke("set_active_export_style", { styleId: savedId });
      state.activeExportStyleId = savedId;
    }
    closeExportEditorPanel();
    populateExportStyleSelect();
    setExportStatus(`已儲存設定檔「${savedId}.json」`);
  } catch (err) {
    setExportStatus(`儲存樣式失敗：${err}`, true);
  }
}

async function handleDeleteExportStyle() {
  const selected = getSelectedExportStyle();
  if (!selected || selected.isDefaultPreset) return;
  try {
    const snap = await invoke("delete_export_style", { styleId: selected.id });
    applyExportSnapshot(snap);
    setExportStatus(`已刪除設定檔「${selected.fileName || `${selected.id}.json`}」`);
  } catch (err) {
    setExportStatus(`刪除樣式失敗：${err}`, true);
  }
}

async function handlePrintDocument(styleId = null) {
  if (state.workspace.activeTab?.readOnly) {
    const msg = "唯讀大檔模式不支援列印";
    if (state.exportModalOpen) {
      setExportStatus(msg, true);
    } else {
      setStatusMessage(msg, true);
    }
    return;
  }
  await flushPendingEdit();
  const activeId = state.workspace.activeTabId;
  if (activeId == null) {
    setStatusMessage("沒有可列印的文件頁籤", true);
    return;
  }
  try {
    const doc = await invoke("build_print_document", {
      tabId: activeId,
      styleId: styleId || null,
    });
    let styleEl = document.getElementById("print-style-sheet");
    if (!styleEl) {
      styleEl = document.createElement("style");
      styleEl.id = "print-style-sheet";
      document.head.appendChild(styleEl);
    }
    styleEl.textContent = `@media print {\n${doc.css}\n}`;
    dom.printSheet.innerHTML = doc.html;
    if (state.exportModalOpen) {
      closeExportModal();
    }
    window.print();
  } catch (err) {
    const msg = `準備列印失敗：${err}`;
    if (state.exportModalOpen) {
      setExportStatus(msg, true);
    } else {
      setStatusMessage(msg, true);
    }
  }
}

async function handleExportTabToPdf() {
  await flushPendingEdit();
  const activeTab = state.workspace.activeTab;
  if (!activeTab) return;
  const styleId = state.activeExportStyleId || "default";
  try {
    const outputPath = await invoke("pick_export_pdf_path", {
      defaultName: activeTab.title || "document",
    });
    if (!outputPath) return;
    setExportStatus("正在產生 PDF...");
    dom.btnExportRunPdf.disabled = true;
    const savedPath = await invoke("export_tab_to_pdf", {
      tabId: activeTab.id,
      styleId,
      outputPath,
    });
    setExportStatus(`PDF 已匯出至：${savedPath}`);
    setStatusMessage(`已匯出 PDF：${savedPath}`);
  } catch (err) {
    const msg = String(err);
    if (msg.includes("BROWSER_NOT_FOUND")) {
      setExportStatus(
        "找不到 Edge/Chrome 執行檔，請點選「以此樣式列印」並選擇「另存為 PDF」。",
        true
      );
    } else {
      setExportStatus(`匯出 PDF 失敗：${msg}`, true);
    }
  } finally {
    dom.btnExportRunPdf.disabled = false;
  }
}

function setupScrollSync() {
  const scroller = editorView ? editorView.scrollDOM : null;
  if (!scroller) return;

  scroller.addEventListener("scroll", () => {
    if (!state.displayPrefs.scrollSync) return;
    if (state.viewMode !== "split" || state.syncingScroll) return;

    const maxEditor = scroller.scrollHeight - scroller.clientHeight;
    const maxPreview = dom.previewPane.scrollHeight - dom.previewPane.clientHeight;
    if (maxEditor <= 0 || maxPreview <= 0) return;

    state.syncingScroll = true;
    const ratio = scroller.scrollTop / maxEditor;
    dom.previewPane.scrollTop = ratio * maxPreview;
    requestAnimationFrame(() => {
      state.syncingScroll = false;
    });
  });

  dom.previewPane.addEventListener("scroll", () => {
    if (!state.displayPrefs.scrollSync) return;
    if (state.viewMode !== "split" || state.syncingScroll) return;

    const maxEditor = scroller.scrollHeight - scroller.clientHeight;
    const maxPreview = dom.previewPane.scrollHeight - dom.previewPane.clientHeight;
    if (maxEditor <= 0 || maxPreview <= 0) return;

    state.syncingScroll = true;
    const ratio = dom.previewPane.scrollTop / maxPreview;
    scroller.scrollTop = ratio * maxEditor;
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
    const rect = dom.editorSplitWrap.getBoundingClientRect();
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
      !(editorView && editorView.dom.contains(e.target)) &&
      e.target?.tagName !== "INPUT" &&
      e.target?.tagName !== "TEXTAREA"
    ) {
      e.preventDefault();
      if (key === "y" || e.shiftKey) {
        handleRedo();
      } else {
        handleUndo();
      }
    } else if (e.key === "Escape" && (state.activeMenu || state.recentMenuOpen)) {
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

function bindMenubar() {
  for (const trigger of dom.menuTriggers) {
    const name = trigger.dataset.menu;
    trigger.addEventListener("click", (e) => {
      e.stopPropagation();
      if (state.activeMenu === name) {
        closeMenubar();
      } else {
        openMenubarMenu(name);
      }
    });
    trigger.addEventListener("mouseenter", () => {
      if (state.activeMenu && state.activeMenu !== name) {
        openMenubarMenu(name);
      }
    });
  }

  document.addEventListener("click", (e) => {
    if (state.activeMenu && dom.menubar && !dom.menubar.contains(e.target)) {
      closeMenubar();
    }
  });
  window.addEventListener("blur", closeMenubar);

  // Recent files submenu hover/click
  dom.recentSubmenuWrap.addEventListener("mouseenter", openRecentFilesSubmenu);
  dom.miRecentFiles.addEventListener("click", (e) => {
    e.stopPropagation();
    if (state.recentMenuOpen) {
      closeRecentFilesMenu();
    } else {
      openRecentFilesSubmenu();
    }
  });
  for (const dd of dom.menuDropdowns) {
    if (dd.dataset.menu !== "file") continue;
    for (const item of dd.querySelectorAll(":scope > .menu-item")) {
      item.addEventListener("mouseenter", closeRecentFilesMenu);
    }
  }

  // File menu
  dom.miNew.addEventListener("click", () => runMenuAction(handleNewTab));
  dom.miOpen.addEventListener("click", () => runMenuAction(handleOpenFiles));
  dom.miSave.addEventListener("click", () => runMenuAction(handleSaveActive));
  dom.miSaveAs.addEventListener("click", () => runMenuAction(handleSaveAsActive));
  dom.miSaveAll.addEventListener("click", () => runMenuAction(handleSaveAll));
  dom.miExportPdf.addEventListener("click", () => runMenuAction(openExportModal));
  dom.miPrint.addEventListener("click", () => runMenuAction(() => handlePrintDocument()));
  dom.miCloseTab.addEventListener("click", () =>
    runMenuAction(() => {
      if (state.workspace.activeTabId != null) {
        handleCloseTab(state.workspace.activeTabId);
      }
    })
  );

  // Edit menu
  dom.miUndo.addEventListener("click", () => runMenuAction(handleUndo));
  dom.miRedo.addEventListener("click", () => runMenuAction(handleRedo));
  dom.miFind.addEventListener("click", () =>
    runMenuAction(() => openSearchPanel("currentTab", "search"))
  );
  dom.miReplace.addEventListener("click", () =>
    runMenuAction(() => openSearchPanel(null, "replace"))
  );
  dom.miFindAll.addEventListener("click", () =>
    runMenuAction(() => openSearchPanel("allOpenTabs", "search"))
  );
  dom.miGotoLine.addEventListener("click", () => runMenuAction(openGotoLineDialog));

  // View menu
  for (const item of dom.miModeButtons) {
    item.addEventListener("click", () =>
      runMenuAction(() => setViewMode(item.dataset.mode, { isUserAction: true }))
    );
  }
  dom.miOutline.addEventListener("click", () =>
    runMenuAction(() => setOutlineOpen(!state.displayPrefs.outlineOpen))
  );
  dom.miWordWrap.addEventListener("click", () =>
    runMenuAction(() => setWordWrap(!state.displayPrefs.wordWrap))
  );
  dom.miScrollSync.addEventListener("click", () =>
    runMenuAction(() => setScrollSync(!state.displayPrefs.scrollSync))
  );
  dom.miZoomIn.addEventListener("click", () => runMenuAction(() => adjustZoom(10)));
  dom.miZoomOut.addEventListener("click", () => runMenuAction(() => adjustZoom(-10)));
  dom.miZoomReset.addEventListener("click", () =>
    runMenuAction(() => setZoomPercent(100, { immediate: true }))
  );

  // Settings menu
  dom.miDisplaySettings.addEventListener("click", () => runMenuAction(openDisplayModal));
  dom.miThemeManager.addEventListener("click", () => runMenuAction(openThemeModal));
  dom.miToggleTheme.addEventListener("click", () =>
    runMenuAction(async () => {
      const targetId = state.theme === "dark" ? "builtin-light" : "builtin-dark";
      try {
        const applied = await invoke("set_active_theme", { themeId: targetId });
        applyLeafmarkTheme(applied);
      } catch {
        applyTheme(state.theme === "dark" ? "light" : "dark");
      }
    })
  );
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
  dom.btnCloseDisplayModal.addEventListener("click", closeDisplayModal);
  dom.btnDisplayClose.addEventListener("click", closeDisplayModal);
  dom.btnDisplayReset.addEventListener("click", () => {
    state.displayPrefs = { ...DEFAULT_DISPLAY_PREFS };
    fillDisplaySettingsForm();
    applyDisplayPrefs({ immediate: true });
    setDisplayStatus("已恢復預設顯示設定");
  });
  dom.dsEditorFont.addEventListener("input", () => {
    const safe = safeCssFontFamily(dom.dsEditorFont.value);
    if (!safe) {
      setDisplayStatus("編輯區字體含有不安全字元或為空白", true);
      return;
    }
    setDisplayStatus("");
    state.displayPrefs.editorFontFamily = safe;
    applyDisplayPrefs();
  });
  dom.dsEditorSize.addEventListener("input", () => {
    state.displayPrefs.editorFontSizePx = Math.round(clampNumber(dom.dsEditorSize.value, 11, 28, DEFAULT_DISPLAY_PREFS.editorFontSizePx));
    applyDisplayPrefs();
  });
  dom.dsPreviewFont.addEventListener("input", () => {
    const safe = safeCssFontFamily(dom.dsPreviewFont.value);
    if (!safe) {
      setDisplayStatus("預覽區字體含有不安全字元或為空白", true);
      return;
    }
    setDisplayStatus("");
    state.displayPrefs.previewFontFamily = safe;
    applyDisplayPrefs();
  });
  dom.dsPreviewSize.addEventListener("input", () => {
    state.displayPrefs.previewFontSizePx = Math.round(clampNumber(dom.dsPreviewSize.value, 11, 28, DEFAULT_DISPLAY_PREFS.previewFontSizePx));
    applyDisplayPrefs();
  });
  dom.dsZoomPercent.addEventListener("input", () => {
    state.displayPrefs.zoomPercent = Math.round(clampNumber(dom.dsZoomPercent.value, 70, 220, 100) / 10) * 10;
    applyDisplayPrefs();
  });
  dom.dsWordWrap.addEventListener("change", () => setWordWrap(dom.dsWordWrap.checked));
  dom.dsScrollSync.addEventListener("change", () => setScrollSync(dom.dsScrollSync.checked));
  dom.dsRestoreSession?.addEventListener("change", () => {
    state.displayPrefs.restoreSession = Boolean(dom.dsRestoreSession.checked);
    saveDisplayPrefs({ immediate: true });
  });
  dom.statusZoom.addEventListener("click", () => setZoomPercent(100, { immediate: true }));
  dom.statusCursor?.addEventListener("click", openGotoLineDialog);
  dom.statusEol?.addEventListener("click", handleToggleLineEnding);
  dom.gotoLineForm?.addEventListener("submit", handleGotoLineSubmit);
  dom.btnGotoCancel?.addEventListener("click", () => closeGotoLineDialog());
  dom.gotoLineBackdrop?.addEventListener("click", (e) => {
    if (e.target === dom.gotoLineBackdrop) {
      closeGotoLineDialog();
    }
  });

  const onZoomWheel = (e) => {
    if (!e.ctrlKey && !e.metaKey) return;
    e.preventDefault();
    adjustZoom(e.deltaY < 0 ? 10 : -10);
  };
  dom.editorPane.addEventListener("wheel", onZoomWheel, { passive: false });
  dom.previewPane.addEventListener("wheel", onZoomWheel, { passive: false });
  window.addEventListener("resize", requestEditorMeasure);
  window.addEventListener("focus", () => checkExternalChanges());

  dom.btnCloseExportModal.addEventListener("click", closeExportModal);
  dom.btnExportCancel.addEventListener("click", closeExportModal);
  dom.btnExportOpenDir.addEventListener("click", handleOpenExportStylesDir);
  dom.btnExportReloadStyles.addEventListener("click", handleReloadExportStyles);
  dom.exportStyleSelect.addEventListener("change", async () => {
    const styleId = dom.exportStyleSelect.value;
    state.activeExportStyleId = styleId;
    closeExportEditorPanel();
    populateExportStyleSelect();
    try {
      await invoke("set_active_export_style", { styleId });
    } catch (err) {
      setExportStatus(`切換樣式失敗：${err}`, true);
    }
  });
  dom.btnExportNewStyle.addEventListener("click", () => {
    const base = getSelectedExportStyle() || {
      name: "自訂樣式",
      pageBackground: "#ffffff",
      textColor: "#1f2937",
      headings: DEFAULT_HEADINGS,
      linkColor: "#1d4ed8",
      codeBg: "#f3f4f6",
      codeText: "#111827",
      codeBorder: "#d1d5db",
      blockquoteBorder: "#93c5fd",
      blockquoteText: "#374151",
      fontSizePt: 11,
      lineHeight: 1.65,
      marginMm: 16,
      grayscalePrint: false,
    };
    openExportEditorPanel(base, true);
  });
  dom.btnExportEditStyle.addEventListener("click", () => {
    const selected = getSelectedExportStyle();
    if (selected) {
      openExportEditorPanel(selected, false);
    }
  });
  dom.btnExportDeleteStyle.addEventListener("click", handleDeleteExportStyle);
  dom.btnExportCancelEdit.addEventListener("click", closeExportEditorPanel);
  dom.btnExportSaveAsNew.addEventListener("click", () => handleSaveExportStyle({ forceNew: true }));
  dom.btnExportSaveStyle.addEventListener("click", () => handleSaveExportStyle({ forceNew: false }));
  dom.btnExportPrintWithStyle.addEventListener("click", () =>
    handlePrintDocument(state.activeExportStyleId)
  );
  dom.btnExportRunPdf.addEventListener("click", handleExportTabToPdf);
  for (const el of [
    dom.esH1Size,
    dom.esH1Color,
    dom.esH2Size,
    dom.esH2Color,
    dom.esH3Size,
    dom.esH3Color,
    dom.esH4Size,
    dom.esH4Color,
    dom.esH5Size,
    dom.esH5Color,
    dom.esH6Size,
    dom.esH6Color,
    dom.esPageBg,
    dom.esText,
    dom.esLink,
    dom.esCodeBg,
    dom.esCodeText,
    dom.esCodeBorder,
    dom.esBqBorder,
    dom.esBqText,
    dom.esFontSize,
    dom.esLineHeight,
    dom.esMargin,
    dom.esFontFamily,
    dom.esCodeFontFamily,
    dom.esGrayscale,
  ]) {
    el.addEventListener("input", () => applyExportPreview(readStyleFromForm()));
  }
  dom.btnCloseThemeModal.addEventListener("click", closeThemeModal);
  dom.btnThemeDone.addEventListener("click", closeThemeModal);
  dom.btnInstallBear.addEventListener("click", () =>
    installMarketplaceExtension("dahong.theme-bear", "Bear Theme")
  );
  dom.btnThemeSearch.addEventListener("click", handleThemeSearch);
  dom.btnThemeDirectInstall.addEventListener("click", () =>
    installMarketplaceExtension(dom.themeMarketQuery.value)
  );
  dom.themeMarketQuery.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      const val = dom.themeMarketQuery.value.trim();
      if (val.includes("marketplace.visualstudio.com") || /^[a-z0-9_-]+\.[a-z0-9_-]+$/i.test(val)) {
        installMarketplaceExtension(val);
      } else {
        handleThemeSearch();
      }
    }
  });
  dom.btnImportThemeFile.addEventListener("click", handleImportThemeFile);

  for (const btn of dom.modeButtons) {
    btn.addEventListener("click", () => setViewMode(btn.dataset.mode, { isUserAction: true }));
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
      stepSearchMatch(e.shiftKey ? -1 : 1);
    }
  });

  dom.btnSearchPrev.addEventListener("click", () => stepSearchMatch(-1));
  dom.btnSearchNext.addEventListener("click", () => stepSearchMatch(1));
  dom.btnCloseSearch.addEventListener("click", closeSearchPanel);
  dom.btnReplaceOne.addEventListener("click", handleReplaceOne);
  dom.btnReplaceAll.addEventListener("click", handleReplaceAll);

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
  window.addEventListener("beforeunload", () => flushDisplayPrefsSave());
}

async function bootstrap() {
  state.displayPrefs = loadDisplayPrefs();
  initEditor();
  bindUI();
  applyDisplayPrefs({ persist: false });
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
  } catch (err) {
    setStatusMessage(`初始化工作區失敗：${err}`, true, 0);
  }
}

bootstrap();
