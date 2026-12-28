// leafmark — VS Code Theme Manager (ES Module)
import { t } from "../i18n.js";
import { state, dom, invoke, safeCssColor, invalidateMarkdownPreview } from "./state.js";

let hooks = {
  onThemeChange: () => {},
  closeDisplayModal: () => {},
  closeExportModal: () => {},
  closeAboutModal: () => {},
  focusEditor: () => {},
};

export function initThemes(deps = {}) {
  hooks = { ...hooks, ...deps };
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
  setCssVar("--accent", u.accent);
  setCssVar("--accent-hover", u.accent);
  setCssVar("--accent-fg", u.accentFg);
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
  invalidateMarkdownPreview();
  hooks.onThemeChange();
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
  invalidateMarkdownPreview();
  hooks.onThemeChange();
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
      theme.source === "builtin" ? t("theme.sourceBuiltin") : t("theme.sourceLocal");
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
        const seq = themeModalSeq;
        try {
          const res = await invoke("delete_theme", { themeId: theme.id });
          if (!isCurrentThemeModal(seq)) return;
          state.themes = res.themes;
          applyLeafmarkTheme(res.activeTheme);
          renderInstalledThemes();
          setThemeStatus(t("theme.deleted", { label: theme.label }));
        } catch (err) {
          if (!isCurrentThemeModal(seq)) return;
          setThemeStatus(t("theme.deleteFailed", { err }), true);
        }
      });
      card.appendChild(delBtn);
    }

    card.addEventListener("click", async () => {
      const seq = themeModalSeq;
      try {
        const applied = await invoke("set_active_theme", { themeId: theme.id });
        if (!isCurrentThemeModal(seq)) return;
        applyLeafmarkTheme(applied);
        renderInstalledThemes();
        setThemeStatus(t("theme.applied", { label: applied.label }));
      } catch (err) {
        if (!isCurrentThemeModal(seq)) return;
        setThemeStatus(t("theme.applyFailed", { err }), true);
      }
    });

    dom.themeInstalledList.appendChild(card);
  }
}

let themeModalSeq = 0;

function isCurrentThemeModal(seq) {
  return seq === themeModalSeq && state.themeModalOpen;
}

export async function openThemeModal() {
  if (state.modalOpen || state.gotoLineOpen) return;
  const seq = ++themeModalSeq;
  hooks.closeExportModal();
  if (state.displayModalOpen) {
    hooks.closeDisplayModal();
  }
  if (state.aboutModalOpen) {
    hooks.closeAboutModal();
  }
  state.themeModalOpen = true;
  setThemeStatus("");
  dom.themeModalBackdrop.classList.remove("hidden");
  const themes = await invoke("list_themes").catch(() => null);
  if (!isCurrentThemeModal(seq)) return;
  if (Array.isArray(themes)) state.themes = themes;
  renderInstalledThemes();
  dom.btnImportThemeFile.focus();
}

export function closeThemeModal() {
  ++themeModalSeq;
  state.themeModalOpen = false;
  dom.themeModalBackdrop.classList.add("hidden");
  hooks.focusEditor();
}

export async function handleImportThemeFile() {
  const seq = themeModalSeq;
  try {
    const path = await invoke("pick_theme_file");
    if (!isCurrentThemeModal(seq) || !path) return;
    setThemeStatus(t("theme.importing"));
    const res = await invoke("import_theme_file", { path });
    if (!isCurrentThemeModal(seq)) return;
    state.themes = res.themes;
    applyLeafmarkTheme(res.activeTheme);
    renderInstalledThemes();
    setThemeStatus(
      t("theme.importedOk", { count: res.installed.length, label: res.activeTheme.label })
    );
  } catch (err) {
    if (!isCurrentThemeModal(seq)) return;
    setThemeStatus(t("theme.importFailed", { err }), true);
  }
}

export function bindThemeEvents() {
  dom.btnCloseThemeModal.addEventListener("click", closeThemeModal);
  dom.btnThemeDone.addEventListener("click", closeThemeModal);
  dom.btnImportThemeFile.addEventListener("click", handleImportThemeFile);
}
