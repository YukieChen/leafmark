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

const DISPLAY_PREFS_KEY = "leafmark.displayPrefs.v1";
const DEFAULT_DISPLAY_PREFS = {
  wordWrap: true,
  zoomPercent: 100,
  editorFontFamily: '"Cascadia Mono", "Consolas", "Noto Sans Mono", monospace',
  editorFontSizePx: 14,
  previewFontFamily: '"Microsoft JhengHei", "Noto Sans TC", "PingFang TC", sans-serif',
  previewFontSizePx: 15,
};
const DEFAULT_PRINT_FONT_FAMILY = '"Microsoft JhengHei", "Noto Sans TC", "PingFang TC", sans-serif';
const DEFAULT_PRINT_CODE_FONT_FAMILY = '"Cascadia Mono", "Consolas", "Noto Sans Mono", monospace';

const state = {
  workspace: {
    tabs: [],
    activeTabId: null,
    activeTab: null,
  },
  viewMode: "split", // "edit" | "split" | "preview"
  theme: "light",
  themes: [],
  activeTheme: null,
  themeModalOpen: false,
  exportModalOpen: false,
  displayModalOpen: false,
  displayPrefs: { ...DEFAULT_DISPLAY_PREFS },
  exportStyles: [],
  activeExportStyleId: "default",
  printStyleId: "print-bw",
  exportStylesDir: "",
  exportWarnings: [],
  editingExportStyleId: null,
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
  lineWrapRaf: null,
  renderSeq: 0,
};

let wrapMirrorEl = null;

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
  btnExportPdf: document.getElementById("btn-export-pdf"),
  btnPrint: document.getElementById("btn-print"),
  btnWordWrap: document.getElementById("btn-word-wrap"),
  btnDisplaySettings: document.getElementById("btn-display-settings"),
  btnThemeManager: document.getElementById("btn-theme-manager"),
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
  editorHighlight: document.getElementById("editor-highlight"),
  editorHighlightCode: document.getElementById("editor-highlight-code"),
  editor: document.getElementById("editor"),
  splitter: document.getElementById("splitter"),
  previewPane: document.getElementById("preview-pane"),
  preview: document.getElementById("preview"),

  statusPath: document.getElementById("status-path"),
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

function setCssVar(name, val) {
  const safe = safeCssColor(val);
  if (safe) {
    document.documentElement.style.setProperty(name, safe);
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
  dom.btnTheme.textContent = state.theme === "dark" ? "☀️" : "🌙";

  const u = theme.ui;
  setCssVar("--bg", u.bg);
  setCssVar("--bg-elevated", u.bgElevated);
  setCssVar("--bg-tab-bar", u.bgTabBar);
  setCssVar("--bg-tab-active", u.bgTabActive);
  setCssVar("--bg-active", u.bgTabActive);
  setCssVar("--bg-hover", u.bgHover);
  setCssVar("--border", u.border);
  setCssVar("--border-subtle", u.border);
  setCssVar("--text", u.fg);
  setCssVar("--text-muted", u.fgMuted);
  setCssVar("--text-subtle", u.fgGutter);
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
  state.theme = theme === "dark" ? "dark" : "light";
  document.documentElement.dataset.theme = state.theme;
  dom.btnTheme.textContent = state.theme === "dark" ? "☀️" : "🌙";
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
  dom.editor.focus();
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

// ---------- Editor Real-Time Markdown Syntax Highlighting ----------

const CODE_KEYWORDS_RE =
  /^(?:fn|let|mut|pub|struct|enum|impl|trait|use|mod|match|if|else|for|while|loop|return|const|async|await|def|class|import|from|try|except|with|function|var|export|default|interface|type|new|true|false|null|None|True|False|SELECT|FROM|WHERE|INSERT|UPDATE|DELETE|JOIN|AND|OR|NOT)$/;

function highlightCodeLine(line, lang) {
  const lower = (lang || "").toLowerCase();
  const commentPrefix =
    lower === "py" || lower === "python" || lower === "sh" || lower === "bash" || lower === "yaml" || lower === "yml" || lower === "toml"
      ? "#"
      : lower === "sql"
        ? "--"
        : "//";
  const trimmed = line.trimStart();
  if (commentPrefix && trimmed.startsWith(commentPrefix)) {
    return `<span class="tok-comment">${escapeHtml(line)}</span>`;
  }
  const tokenRe = /("(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`|\b\d+(?:\.\d+)?\b|\b[A-Za-z_]\w*\b)/g;
  let out = "";
  let last = 0;
  let m;
  while ((m = tokenRe.exec(line)) !== null) {
    if (m.index > last) {
      out += escapeHtml(line.slice(last, m.index));
    }
    const tok = m[0];
    if (tok[0] === '"' || tok[0] === "'" || tok[0] === "`") {
      out += `<span class="tok-string">${escapeHtml(tok)}</span>`;
    } else if (/^\d/.test(tok)) {
      out += `<span class="tok-number">${escapeHtml(tok)}</span>`;
    } else if (CODE_KEYWORDS_RE.test(tok)) {
      out += `<span class="tok-keyword">${escapeHtml(tok)}</span>`;
    } else {
      out += escapeHtml(tok);
    }
    last = m.index + tok.length;
  }
  if (last < line.length) {
    out += escapeHtml(line.slice(last));
  }
  return out;
}

function highlightInlineMarkdown(text) {
  const inlineRe =
    /(`[^`\n]+`|\*\*[^*\n]+\*\*|__[^_\n]+__|~~[^~\n]+~~|\*[^*\n]+\*|_[^_\n]+_|\[[^\]\n]+\]\([^)\n]+\))/g;
  let out = "";
  let last = 0;
  let m;
  while ((m = inlineRe.exec(text)) !== null) {
    if (m.index > last) {
      out += escapeHtml(text.slice(last, m.index));
    }
    const tok = m[0];
    if (tok.startsWith("`")) {
      out += `<span class="md-inline-code">${escapeHtml(tok)}</span>`;
    } else if (tok.startsWith("**") || tok.startsWith("__")) {
      out += `<span class="md-bold">${escapeHtml(tok)}</span>`;
    } else if (tok.startsWith("~~")) {
      out += `<span class="md-strike">${escapeHtml(tok)}</span>`;
    } else if (tok.startsWith("*") || tok.startsWith("_")) {
      out += `<span class="md-italic">${escapeHtml(tok)}</span>`;
    } else if (tok.startsWith("[")) {
      const split = tok.indexOf("](");
      const label = tok.slice(1, split);
      const url = tok.slice(split + 2, -1);
      out +=
        `<span class="md-punct">[</span>` +
        `<span class="md-link">${escapeHtml(label)}</span>` +
        `<span class="md-punct">](</span>` +
        `<span class="md-link-url">${escapeHtml(url)}</span>` +
        `<span class="md-punct">)</span>`;
    }
    last = m.index + tok.length;
  }
  if (last < text.length) {
    out += escapeHtml(text.slice(last));
  }
  return out;
}

function highlightMarkdownToHtml(text) {
  const lines = text.split("\n");
  const out = new Array(lines.length);
  let inFence = false;
  let fenceLang = "";

  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const fenceMatch = line.match(/^(\s*)(```|~~~)(.*)$/);
    if (fenceMatch) {
      if (!inFence) {
        inFence = true;
        fenceLang = fenceMatch[3].trim();
      } else {
        inFence = false;
        fenceLang = "";
      }
      out[i] = `<span class="md-code-fence">${escapeHtml(line)}</span>`;
      continue;
    }
    if (inFence) {
      out[i] = highlightCodeLine(line, fenceLang);
      continue;
    }
    if (/^#{1,6}\s/.test(line)) {
      out[i] = `<span class="md-heading">${escapeHtml(line)}</span>`;
      continue;
    }
    if (/^\s*>/.test(line)) {
      out[i] = `<span class="md-quote">${highlightInlineMarkdown(line)}</span>`;
      continue;
    }
    const listMatch = line.match(/^(\s*(?:[-*+]|\d+\.)\s+)(.*)$/);
    if (listMatch) {
      out[i] =
        `<span class="md-list">${escapeHtml(listMatch[1])}</span>` +
        highlightInlineMarkdown(listMatch[2]);
      continue;
    }
    out[i] = highlightInlineMarkdown(line);
  }

  // Keep final empty line height synchronized with textarea
  return out.join("\n") + (text.endsWith("\n") ? "\n" : "");
}

function updateEditorHighlight(text) {
  if (!dom.editorHighlightCode) return;
  dom.editorHighlightCode.innerHTML = highlightMarkdownToHtml(text);
  dom.editorHighlight.scrollTop = dom.editor.scrollTop;
  dom.editorHighlight.scrollLeft = dom.editor.scrollLeft;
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
  scheduleLineNumbersUpdate();
}

function applySplitRatio(ratio) {
  const clamped = Math.max(0.2, Math.min(0.8, ratio));
  state.splitRatio = clamped;
  dom.editorPane.style.flexBasis = `${(clamped * 100).toFixed(2)}%`;
  scheduleLineNumbersUpdate();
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

function saveDisplayPrefs() {
  try {
    localStorage.setItem(DISPLAY_PREFS_KEY, JSON.stringify(state.displayPrefs));
  } catch {
    // ignore storage errors
  }
}

function applyDisplayPrefs({ persist = true } = {}) {
  const prefs = state.displayPrefs;
  const scale = prefs.zoomPercent / 100;
  const editorFontSize = `${(prefs.editorFontSizePx * scale).toFixed(2)}px`;
  const previewFontSize = `${(prefs.previewFontSizePx * scale).toFixed(2)}px`;

  document.documentElement.style.setProperty("--editor-font-family", prefs.editorFontFamily);
  document.documentElement.style.setProperty("--editor-font-size", editorFontSize);
  document.documentElement.style.setProperty("--preview-font-family", prefs.previewFontFamily);
  document.documentElement.style.setProperty("--preview-font-size", previewFontSize);

  dom.editorPane.classList.toggle("no-wrap", !prefs.wordWrap);
  if (dom.btnWordWrap) {
    dom.btnWordWrap.classList.toggle("active", prefs.wordWrap);
    dom.btnWordWrap.setAttribute("aria-pressed", String(prefs.wordWrap));
  }
  if (dom.statusZoom) {
    dom.statusZoom.textContent = `${prefs.zoomPercent}%`;
  }
  if (persist) {
    saveDisplayPrefs();
  }
  scheduleLineNumbersUpdate();
}

function setWordWrap(enabled) {
  state.displayPrefs.wordWrap = Boolean(enabled);
  if (dom.dsWordWrap) dom.dsWordWrap.checked = state.displayPrefs.wordWrap;
  applyDisplayPrefs();
  updateEditorHighlight(dom.editor.value);
}

function setZoomPercent(nextPercent) {
  const clamped = Math.max(70, Math.min(220, Math.round(nextPercent / 10) * 10));
  state.displayPrefs.zoomPercent = clamped;
  if (dom.dsZoomPercent) dom.dsZoomPercent.value = String(clamped);
  applyDisplayPrefs();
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
  state.displayModalOpen = false;
  dom.displayModalBackdrop.classList.add("hidden");
  dom.editor.focus();
}

function ensureWrapMirror() {
  if (!wrapMirrorEl) {
    wrapMirrorEl = document.createElement("div");
    wrapMirrorEl.className = "line-wrap-mirror";
    wrapMirrorEl.setAttribute("aria-hidden", "true");
    document.body.appendChild(wrapMirrorEl);
  }
  return wrapMirrorEl;
}

function scheduleLineNumbersUpdate() {
  if (state.lineWrapRaf) return;
  state.lineWrapRaf = requestAnimationFrame(() => {
    state.lineWrapRaf = null;
    updateLineNumbers(dom.editor.value);
  });
}

function updateLineNumbers(text) {
  const lines = text.length === 0 ? [""] : text.split("\n");
  if (!state.displayPrefs.wordWrap) {
    dom.lineNumbers.classList.remove("wrapped");
    const nums = new Array(lines.length);
    for (let i = 0; i < lines.length; i++) {
      nums[i] = String(i + 1);
    }
    dom.lineNumbers.textContent = nums.join("\n");
    return;
  }

  const cs = getComputedStyle(dom.editor);
  const padLeft = parseFloat(cs.paddingLeft) || 0;
  const padRight = parseFloat(cs.paddingRight) || 0;
  const contentWidth = dom.editor.clientWidth - padLeft - padRight;
  if (contentWidth <= 0) {
    dom.lineNumbers.classList.remove("wrapped");
    dom.lineNumbers.textContent = lines.map((_, i) => String(i + 1)).join("\n");
    return;
  }

  const mirror = ensureWrapMirror();
  mirror.style.width = `${contentWidth}px`;
  mirror.style.fontFamily = cs.fontFamily;
  mirror.style.fontSize = cs.fontSize;
  mirror.style.lineHeight = cs.lineHeight;
  mirror.style.tabSize = cs.tabSize;
  mirror.style.letterSpacing = cs.letterSpacing;
  mirror.style.wordSpacing = cs.wordSpacing;

  const lineHeightPx = parseFloat(cs.lineHeight) || (parseFloat(cs.fontSize) * 1.65);
  const measureFrag = document.createDocumentFragment();
  const rowEls = new Array(lines.length);
  for (let i = 0; i < lines.length; i++) {
    const div = document.createElement("div");
    div.textContent = lines[i].length > 0 ? lines[i] : " ";
    measureFrag.appendChild(div);
    rowEls[i] = div;
  }
  mirror.textContent = "";
  mirror.appendChild(measureFrag);

  const numFrag = document.createDocumentFragment();
  for (let i = 0; i < lines.length; i++) {
    const h = rowEls[i].getBoundingClientRect().height || lineHeightPx;
    const span = document.createElement("span");
    span.className = "line-num-row";
    span.style.height = `${h}px`;
    span.textContent = String(i + 1);
    numFrag.appendChild(span);
  }
  dom.lineNumbers.classList.add("wrapped");
  dom.lineNumbers.textContent = "";
  dom.lineNumbers.appendChild(numFrag);
  dom.lineNumbers.scrollTop = dom.editor.scrollTop;
  mirror.textContent = "";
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
    updateEditorHighlight("");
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
      dom.editor.scrollLeft = 0;
      dom.lineNumbers.scrollTop = 0;
      dom.editorHighlight.scrollTop = 0;
      dom.editorHighlight.scrollLeft = 0;
      dom.previewPane.scrollTop = 0;
    }
  }

  dom.statusPath.textContent = active.path || `${active.title}（未儲存）`;
  dom.statusPath.title = active.path || active.title;
  dom.statusEol.textContent = active.lineEnding || "LF";

  updateLineNumbers(active.content);
  updateEditorHighlight(active.content);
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
        await syncEditorContentNow(activeId, dom.editor.value);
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
  let lineTop = null;
  if (state.displayPrefs.wordWrap) {
    const row = dom.lineNumbers.querySelectorAll(".line-num-row")[lineNumber - 1];
    if (row) {
      lineTop = row.offsetTop;
    }
  }
  if (lineTop === null) {
    const style = window.getComputedStyle(dom.editor);
    const lineHeight = parseFloat(style.lineHeight) || 22;
    lineTop = (lineNumber - 1) * lineHeight;
  }
  const targetTop = Math.max(0, lineTop - dom.editor.clientHeight * 0.35);
  dom.editor.scrollTop = targetTop;
  dom.lineNumbers.scrollTop = dom.editor.scrollTop;
  dom.editorHighlight.scrollTop = dom.editor.scrollTop;
  dom.editorHighlight.scrollLeft = dom.editor.scrollLeft;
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

  scheduleLineNumbersUpdate();
  updateEditorHighlight(content);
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

// ---------- Smart List Continuation (Issue #8) ----------

/**
 * Pure function computing the Enter key action inside Markdown ordered/unordered/task lists.
 * Returns `{ value, cursor }` when handled, or `null` to fall back to default newline.
 */
function computeListEnterAction(val, start, end) {
  if (start !== end) return null;

  const lineStart = start === 0 ? 0 : val.lastIndexOf("\n", start - 1) + 1;
  const nextNl = val.indexOf("\n", start);
  const lineEnd = nextNl === -1 ? val.length : nextNl;
  const beforeCursor = val.slice(lineStart, start);
  const afterCursor = val.slice(start, lineEnd);

  // Unordered / task list: ^([ \t]*)([-*+])(\s+\[[ xX]\])?([ \t]+)(.*)$
  const unordered = /^([ \t]*)([-*+])(\s+\[[ xX]\])?([ \t]+)(.*)$/.exec(beforeCursor);
  if (unordered) {
    const [, indent, marker, taskBox, space, itemText] = unordered;
    if (itemText.trim() === "" && afterCursor.trim() === "") {
      // Second Enter on empty list item: remove list prefix cleanly
      const nextVal = val.slice(0, lineStart) + val.slice(lineEnd);
      return { value: nextVal, cursor: lineStart };
    }
    const nextTask = taskBox ? " [ ]" : "";
    const insertion = `\n${indent}${marker}${nextTask}${space}`;
    const nextVal = val.slice(0, start) + insertion + val.slice(start);
    return { value: nextVal, cursor: start + insertion.length };
  }

  // Ordered list: ^([ \t]*)(\d+)([.)])([ \t]+)(.*)$
  const ordered = /^([ \t]*)(\d+)([.)])([ \t]+)(.*)$/.exec(beforeCursor);
  if (ordered) {
    const [, indent, numStr, delim, space, itemText] = ordered;
    if (itemText.trim() === "" && afterCursor.trim() === "") {
      // Second Enter on empty numbered item: remove list prefix cleanly
      const nextVal = val.slice(0, lineStart) + val.slice(lineEnd);
      return { value: nextVal, cursor: lineStart };
    }
    const nextNum = Number(numStr) + 1;
    const insertion = `\n${indent}${nextNum}${delim}${space}`;
    const nextVal = val.slice(0, start) + insertion + val.slice(start);
    return { value: nextVal, cursor: start + insertion.length };
  }

  return null;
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
}

function closeExportModal() {
  state.exportModalOpen = false;
  closeExportEditorPanel();
  dom.exportModalBackdrop.classList.add("hidden");
  dom.editor.focus();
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

function handleEditorKeydown(e) {
  const mod = e.ctrlKey || e.metaKey;
  const key = e.key.toLowerCase();

  if (
    e.key === "Enter" &&
    !e.shiftKey &&
    !e.ctrlKey &&
    !e.altKey &&
    !e.metaKey &&
    !e.isComposing &&
    e.keyCode !== 229
  ) {
    const val = dom.editor.value;
    const start = dom.editor.selectionStart;
    const end = dom.editor.selectionEnd;
    const action = computeListEnterAction(val, start, end);
    if (action) {
      e.preventDefault();
      // Flush pending pre-Enter edit so Rust keeps a clean undo boundary
      const activeId = state.workspace.activeTabId;
      if (state.editDebounceTimer && activeId != null) {
        clearTimeout(state.editDebounceTimer);
        state.editDebounceTimer = null;
        syncEditorContentNow(activeId, val).catch(() => {});
      }
      dom.editor.value = action.value;
      dom.editor.setSelectionRange(action.cursor, action.cursor);
      handleEditorInput();
      return;
    }
  }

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
    dom.editorHighlight.scrollTop = dom.editor.scrollTop;
    dom.editorHighlight.scrollLeft = dom.editor.scrollLeft;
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
    dom.editorHighlight.scrollTop = dom.editor.scrollTop;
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
    const anyModalOpen =
      state.modalOpen || state.exportModalOpen || state.themeModalOpen || state.displayModalOpen;

    if (
      anyModalOpen &&
      mod &&
      (key === "n" ||
        key === "o" ||
        key === "s" ||
        key === "p" ||
        key === "f" ||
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
      setZoomPercent(100);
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

  dom.btnThemeManager.addEventListener("click", openThemeModal);
  dom.btnWordWrap.addEventListener("click", () => setWordWrap(!state.displayPrefs.wordWrap));
  dom.btnDisplaySettings.addEventListener("click", openDisplayModal);
  dom.btnCloseDisplayModal.addEventListener("click", closeDisplayModal);
  dom.btnDisplayClose.addEventListener("click", closeDisplayModal);
  dom.btnDisplayReset.addEventListener("click", () => {
    state.displayPrefs = { ...DEFAULT_DISPLAY_PREFS };
    fillDisplaySettingsForm();
    applyDisplayPrefs();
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
  dom.statusZoom.addEventListener("click", () => setZoomPercent(100));

  const onZoomWheel = (e) => {
    if (!e.ctrlKey && !e.metaKey) return;
    e.preventDefault();
    adjustZoom(e.deltaY < 0 ? 10 : -10);
  };
  dom.editorPane.addEventListener("wheel", onZoomWheel, { passive: false });
  dom.previewPane.addEventListener("wheel", onZoomWheel, { passive: false });
  window.addEventListener("resize", scheduleLineNumbersUpdate);

  dom.btnExportPdf.addEventListener("click", openExportModal);
  dom.btnPrint.addEventListener("click", () => handlePrintDocument());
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

  dom.btnTheme.addEventListener("click", async () => {
    const targetId = state.theme === "dark" ? "builtin-light" : "builtin-dark";
    try {
      const applied = await invoke("set_active_theme", { themeId: targetId });
      applyLeafmarkTheme(applied);
    } catch {
      applyTheme(state.theme === "dark" ? "light" : "dark");
    }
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
  state.displayPrefs = loadDisplayPrefs();
  bindUI();
  applyDisplayPrefs({ persist: false });
  setupScrollSync();
  setupSplitter();
  setupShortcuts();
  await initTheme();
  await setupTauriEvents();

  try {
    const snapshot = await invoke("get_workspace");
    applyWorkspace(snapshot, { preserveEditorFocus: true });
  } catch (err) {
    setStatusMessage(`初始化工作區失敗：${err}`, true, 0);
  }
}

bootstrap();
