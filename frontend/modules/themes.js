// leafmark — VS Code Theme Manager & Accessible Accent Engine (ES Module)
import { t } from "../i18n.js";
import { state, dom, invoke, safeCssColor } from "./state.js";

let hooks = {
  closeDisplayModal: () => {},
  closeExportModal: () => {},
  focusEditor: () => {},
};

export function initThemes(deps = {}) {
  hooks = { ...hooks, ...deps };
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

export function applyLeafmarkTheme(theme) {
  if (!theme || !theme.ui || !theme.syntax) return;
  state.activeTheme = theme;
  state.theme = theme.isDark ? "dark" : "light";
  document.documentElement.dataset.theme = state.theme;
  if (dom.miToggleThemeLabel) {
    dom.miToggleThemeLabel.textContent =
      state.theme === "dark" ? t("menu.settings.switchToLight") : t("menu.settings.switchToDark");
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

export function applyTheme(theme) {
  for (const name of THEME_CSS_VARS) {
    document.documentElement.style.removeProperty(name);
  }
  state.theme = theme === "dark" ? "dark" : "light";
  document.documentElement.dataset.theme = state.theme;
  if (dom.miToggleThemeLabel) {
    dom.miToggleThemeLabel.textContent =
      state.theme === "dark" ? t("menu.settings.switchToLight") : t("menu.settings.switchToDark");
  }
  try {
    localStorage.setItem("leafmark.theme", state.theme);
  } catch {
    // ignore storage errors
  }
}

export async function initTheme() {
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

export function setThemeStatus(msg, isError = false) {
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

export function renderInstalledThemes() {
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
        ? t("theme.sourceBuiltin")
        : theme.source === "marketplace"
          ? t("theme.sourceMarketplace")
          : t("theme.sourceLocal");
    info.appendChild(srcEl);
    card.appendChild(info);

    if (theme.source !== "builtin") {
      const delBtn = document.createElement("button");
      delBtn.type = "button";
      delBtn.className = "theme-del-btn";
      delBtn.textContent = "×";
      const deleteLabel = t("theme.deleteTitle", { label: theme.label });
      delBtn.title = deleteLabel;
      delBtn.setAttribute("aria-label", deleteLabel);
      delBtn.addEventListener("click", async (e) => {
        e.stopPropagation();
        try {
          const res = await invoke("delete_theme", { themeId: theme.id });
          state.themes = res.themes;
          applyLeafmarkTheme(res.activeTheme);
          renderInstalledThemes();
          setThemeStatus(t("theme.deleted", { label: theme.label }));
        } catch (err) {
          setThemeStatus(t("theme.deleteFailed", { err }), true);
        }
      });
      card.appendChild(delBtn);
    }

    card.addEventListener("click", async () => {
      try {
        const applied = await invoke("set_active_theme", { themeId: theme.id });
        applyLeafmarkTheme(applied);
        renderInstalledThemes();
        setThemeStatus(t("theme.applied", { label: applied.label }));
      } catch (err) {
        setThemeStatus(t("theme.applyFailed", { err }), true);
      }
    });

    dom.themeInstalledList.appendChild(card);
  }
}

export async function openThemeModal() {
  if (state.exportModalOpen) {
    hooks.closeExportModal();
  }
  if (state.displayModalOpen) {
    hooks.closeDisplayModal();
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

export function closeThemeModal() {
  state.themeModalOpen = false;
  dom.themeModalBackdrop.classList.add("hidden");
  hooks.focusEditor();
}

export async function installMarketplaceExtension(input, labelHint = null) {
  const target = (input || "").trim();
  if (!target) {
    setThemeStatus(t("theme.enterIdError"), true);
    return;
  }
  setThemeStatus(t("theme.installing", { target: labelHint || target }));
  try {
    const res = await invoke("install_marketplace_theme", { input: target });
    state.themes = res.themes;
    applyLeafmarkTheme(res.activeTheme);
    renderInstalledThemes();
    setThemeStatus(
      t("theme.installedOk", { count: res.installed.length, label: res.activeTheme.label })
    );
  } catch (err) {
    setThemeStatus(t("theme.installFailed", { err }), true);
  }
}

function formatInstalls(count) {
  if (!count) return "";
  if (count >= 1000000) return `${(count / 1000000).toFixed(1)}M`;
  if (count >= 1000) return `${(count / 1000).toFixed(1)}K`;
  return String(count);
}

export async function handleThemeSearch() {
  const query = dom.themeMarketQuery.value.trim();
  setThemeStatus(t("theme.searching"));
  dom.themeMarketResults.textContent = "";
  dom.themeMarketResults.classList.add("hidden");
  try {
    const results = await invoke("search_marketplace_themes", { query });
    if (!results || results.length === 0) {
      setThemeStatus(t("theme.searchEmpty"));
      return;
    }
    setThemeStatus(t("theme.searchCount", { count: results.length }));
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
      installBtn.textContent = t("theme.installBtn");
      installBtn.addEventListener("click", () =>
        installMarketplaceExtension(item.extensionId, item.displayName)
      );
      row.appendChild(installBtn);

      frag.appendChild(row);
    }
    dom.themeMarketResults.appendChild(frag);
    dom.themeMarketResults.classList.remove("hidden");
  } catch (err) {
    setThemeStatus(t("theme.searchFailed", { err }), true);
  }
}

export async function handleImportThemeFile() {
  try {
    const path = await invoke("pick_theme_file");
    if (!path) return;
    setThemeStatus(t("theme.importing"));
    const res = await invoke("import_theme_file", { path });
    state.themes = res.themes;
    applyLeafmarkTheme(res.activeTheme);
    renderInstalledThemes();
    setThemeStatus(
      t("theme.importedOk", { count: res.installed.length, label: res.activeTheme.label })
    );
  } catch (err) {
    setThemeStatus(t("theme.importFailed", { err }), true);
  }
}


export function bindThemeEvents() {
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
}
