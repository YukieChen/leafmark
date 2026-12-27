// leafmark — Desktop Menubar, Recent Files & Language Submenus (ES Module)
import { t } from "../i18n.js";
import { state, dom, invoke, setStatusMessage } from "./state.js";

let hooks = {
  openFilePaths: async () => {},
  handleNewTab: async () => {},
  handleOpenFiles: async () => {},
  pickFolder: async () => {},
  setFolderVisible: () => {},
  openQuickOpen: () => {},
  handleSaveActive: async () => {},
  handleSaveAsActive: async () => {},
  handleSaveAll: async () => {},
  openExportModal: async () => {},
  setMermaidExportMode: () => {},
  handlePrintDocument: async () => {},
  handleCloseTab: async () => {},
  handleUndo: async () => {},
  handleRedo: async () => {},
  openSearchPanel: () => {},
  openGotoLineDialog: () => {},
  applyMarkdownFormat: () => {},
  setViewMode: () => {},
  toggleFocusMode: () => {},
  setOutlineOpen: () => {},
  setShowToolbar: () => {},
  setWordWrap: () => {},
  setSpellcheck: () => {},
  setScrollSync: () => {},
  adjustZoom: () => {},
  setZoomPercent: () => {},
  openDisplayModal: () => {},
  openThemeModal: async () => {},
  openAboutModal: async () => {},
  applyTheme: () => {},
  applyLeafmarkTheme: () => {},
  setAppLanguage: () => {},
  updateLanguageMenuChecks: () => {},
};

export function initMenubar(deps = {}) {
  hooks = { ...hooks, ...deps };
}

// ---------- Desktop Menubar & Recent Files Submenu ----------

export function closeRecentFilesMenu() {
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

export function closeLanguageMenu() {
  if (!state.languageMenuOpen) return;
  state.languageMenuOpen = false;
  if (dom.languageMenu) {
    dom.languageMenu.classList.add("hidden");
  }
  if (dom.miLanguage) {
    dom.miLanguage.setAttribute("aria-expanded", "false");
  }
}

export function openLanguageSubmenu() {
  if (state.languageMenuOpen) return;
  state.languageMenuOpen = true;
  hooks.updateLanguageMenuChecks(state.displayPrefs.language);
  if (dom.languageMenu) {
    dom.languageMenu.classList.remove("hidden");
  }
  if (dom.miLanguage) {
    dom.miLanguage.setAttribute("aria-expanded", "true");
  }
}

export function closeMenubar() {
  closeRecentFilesMenu();
  closeLanguageMenu();
  if (!state.activeMenu) return;
  state.activeMenu = null;
  for (const dd of dom.menuDropdowns) {
    dd.classList.add("hidden");
  }
  for (const tr of dom.menuTriggers) {
    tr.setAttribute("aria-expanded", "false");
  }
}

export function openMenubarMenu(name) {
  if (!name) {
    closeMenubar();
    return;
  }
  closeRecentFilesMenu();
  closeLanguageMenu();
  state.activeMenu = name;
  for (const dd of dom.menuDropdowns) {
    dd.classList.toggle("hidden", dd.dataset.menu !== name);
  }
  for (const tr of dom.menuTriggers) {
    tr.setAttribute("aria-expanded", String(tr.dataset.menu === name));
  }
}

export function runMenuAction(fn) {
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

export async function renderRecentFilesMenu(seq) {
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
    empty.textContent = t("recent.empty");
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
      hooks.openFilePaths([fullPath]);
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
  clearBtn.textContent = t("recent.clear");
  clearBtn.addEventListener("click", async () => {
    try {
      await invoke("clear_recent_files");
      setStatusMessage(t("recent.cleared"));
    } catch (err) {
      setStatusMessage(t("recent.clearFailed", { err }), true);
    }
    closeMenubar();
  });
  frag.appendChild(clearBtn);

  dom.recentFilesMenu.appendChild(frag);
  return true;
}

export async function openRecentFilesSubmenu() {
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


export function bindMenubar() {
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
  dom.miNew.addEventListener("click", () => runMenuAction(hooks.handleNewTab));
  dom.miOpen.addEventListener("click", () => runMenuAction(hooks.handleOpenFiles));
  dom.miOpenFolder.addEventListener("click", () => runMenuAction(hooks.pickFolder));
  dom.miSave.addEventListener("click", () => runMenuAction(hooks.handleSaveActive));
  dom.miSaveAs.addEventListener("click", () => runMenuAction(hooks.handleSaveAsActive));
  dom.miSaveAll.addEventListener("click", () => runMenuAction(hooks.handleSaveAll));
  dom.miExportPdf.addEventListener("click", () => runMenuAction(() => hooks.openExportModal("pdf")));
  dom.miExportDocx?.addEventListener("click", () => runMenuAction(() => hooks.openExportModal("docx")));
  dom.miExportHtml?.addEventListener("click", () => runMenuAction(() => hooks.openExportModal("html")));
  dom.miExportMermaidRendered.addEventListener("click", () =>
    runMenuAction(() => hooks.setMermaidExportMode(state.mermaidExportMode === "rendered" ? "source" : "rendered"))
  );
  dom.miPrint.addEventListener("click", () => runMenuAction(() => hooks.handlePrintDocument()));
  dom.miCloseTab.addEventListener("click", () =>
    runMenuAction(() => {
      if (state.workspace.activeTabId != null) {
        hooks.handleCloseTab(state.workspace.activeTabId);
      }
    })
  );

  // Edit menu
  dom.miUndo.addEventListener("click", () => runMenuAction(hooks.handleUndo));
  dom.miRedo.addEventListener("click", () => runMenuAction(hooks.handleRedo));
  dom.miFind.addEventListener("click", () =>
    runMenuAction(() => hooks.openSearchPanel("currentTab", "search"))
  );
  dom.miReplace.addEventListener("click", () =>
    runMenuAction(() => hooks.openSearchPanel(null, "replace"))
  );
  dom.miFindAll.addEventListener("click", () =>
    runMenuAction(() => hooks.openSearchPanel("allOpenTabs", "search"))
  );
  dom.miGotoLine.addEventListener("click", () => runMenuAction(hooks.openGotoLineDialog));
  dom.miFmtBold?.addEventListener("click", () => runMenuAction(() => hooks.applyMarkdownFormat("bold")));
  dom.miFmtItalic?.addEventListener("click", () => runMenuAction(() => hooks.applyMarkdownFormat("italic")));
  dom.miFmtCode?.addEventListener("click", () => runMenuAction(() => hooks.applyMarkdownFormat("code")));
  dom.miFmtLink?.addEventListener("click", () => runMenuAction(() => hooks.applyMarkdownFormat("link")));

  // View menu
  dom.miFocusMode.addEventListener("click", () => runMenuAction(hooks.toggleFocusMode));
  dom.miFolderSidebar.addEventListener("click", () =>
    runMenuAction(() => hooks.setFolderVisible(!state.displayPrefs.showFolderSidebar))
  );
  dom.miQuickOpen.addEventListener("click", () => runMenuAction(hooks.openQuickOpen));
  for (const item of dom.miModeButtons) {
    item.addEventListener("click", () =>
      runMenuAction(() => hooks.setViewMode(item.dataset.mode, { isUserAction: true }))
    );
  }
  dom.miOutline.addEventListener("click", () =>
    runMenuAction(() => hooks.setOutlineOpen(!state.displayPrefs.outlineOpen))
  );
  dom.miShowToolbar?.addEventListener("click", () =>
    runMenuAction(() => hooks.setShowToolbar(!state.displayPrefs.showToolbar))
  );
  dom.miWordWrap.addEventListener("click", () =>
    runMenuAction(() => hooks.setWordWrap(!state.displayPrefs.wordWrap))
  );
  dom.miSpellcheck.addEventListener("click", () =>
    runMenuAction(() => hooks.setSpellcheck(!state.displayPrefs.spellcheck))
  );
  dom.miScrollSync.addEventListener("click", () =>
    runMenuAction(() => hooks.setScrollSync(!state.displayPrefs.scrollSync))
  );
  dom.miZoomIn.addEventListener("click", () => runMenuAction(() => hooks.adjustZoom(10)));
  dom.miZoomOut.addEventListener("click", () => runMenuAction(() => hooks.adjustZoom(-10)));
  dom.miZoomReset.addEventListener("click", () =>
    runMenuAction(() => hooks.setZoomPercent(100, { immediate: true }))
  );

  // Settings menu
  dom.miDisplaySettings.addEventListener("click", () => runMenuAction(hooks.openDisplayModal));
  dom.miThemeManager.addEventListener("click", () => runMenuAction(hooks.openThemeModal));
  dom.miToggleTheme.addEventListener("click", () =>
    runMenuAction(async () => {
      const targetId = state.theme === "dark" ? "builtin-light" : "builtin-dark";
      try {
        const applied = await invoke("set_active_theme", { themeId: targetId });
        hooks.applyLeafmarkTheme(applied);
      } catch {
        hooks.applyTheme(state.theme === "dark" ? "light" : "dark");
      }
    })
  );

  // Language submenu hover/click
  if (dom.languageSubmenuWrap && dom.miLanguage) {
    dom.languageSubmenuWrap.addEventListener("mouseenter", openLanguageSubmenu);
    dom.miLanguage.addEventListener("click", (e) => {
      e.stopPropagation();
      if (state.languageMenuOpen) {
        closeLanguageMenu();
      } else {
        openLanguageSubmenu();
      }
    });
    for (const dd of dom.menuDropdowns) {
      if (dd.dataset.menu !== "settings") continue;
      for (const item of dd.querySelectorAll(":scope > .menu-item")) {
        item.addEventListener("mouseenter", closeLanguageMenu);
      }
    }
  }
  for (const btn of dom.miLanguageButtons) {
    btn.addEventListener("click", () =>
      runMenuAction(() => hooks.setAppLanguage(btn.dataset.lang, { persist: true, immediate: true }))
    );
  }

  // Help menu
  dom.miAbout?.addEventListener("click", () => runMenuAction(hooks.openAboutModal));

  // Keyboard left/right navigation across top-level menus
  dom.menubar?.addEventListener("keydown", (e) => {
    if (!state.activeMenu) return;
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    const triggers = dom.menuTriggers;
    if (!triggers || triggers.length === 0) return;
    const idx = triggers.findIndex((tr) => tr.dataset.menu === state.activeMenu);
    if (idx === -1) return;
    e.preventDefault();
    const step = e.key === "ArrowRight" ? 1 : -1;
    const next = triggers[(idx + step + triggers.length) % triggers.length];
    openMenubarMenu(next.dataset.menu);
    next.focus();
  });
}

