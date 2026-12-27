// leafmark — PDF / DOCX / Print Export Style Manager (ES Module)
import { t } from "../i18n.js";
import { isMarkdownFilePath } from "./editor.js";
import { prepareDiagramSnapshot } from "./export-mermaid.js";
import {
  state,
  MERMAID_EXPORT_MODE_KEY,
  dom,
  invoke,
  DEFAULT_PRINT_FONT_FAMILY,
  DEFAULT_PRINT_CODE_FONT_FAMILY,
  setStatusMessage,
  safeCssFontFamily,
} from "./state.js";

let hooks = {
  flushPendingEdit: async () => {},
  hasPendingEdit: () => false,
  closeGotoLineDialog: () => {},
  closeDisplayModal: () => {},
  closeThemeModal: () => {},
  closeAboutModal: () => {},
  focusEditor: () => {},
};

export function initExport(deps = {}) {
  hooks = { ...hooks, ...deps };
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

export function setExportStatus(msg, isError = false) {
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

export function applyExportSnapshot(snap) {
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
      dom.exportWarnings.textContent = `${t("export.warningsPrefix")}\n${state.exportWarnings.join("\n")}`;
      dom.exportWarnings.classList.remove("hidden");
    } else {
      dom.exportWarnings.textContent = "";
      dom.exportWarnings.classList.add("hidden");
    }
  }
  populateExportStyleSelect();
}

export function getSelectedExportStyle() {
  return (
    state.exportStyles.find((s) => s.id === state.activeExportStyleId) ||
    state.exportStyles[0] ||
    null
  );
}

export function applyExportPreview(style) {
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

export function populateExportStyleSelect({ preserveDraft = false } = {}) {
  dom.exportStyleSelect.innerHTML = "";
  for (const s of state.exportStyles) {
    const opt = document.createElement("option");
    opt.value = s.id;
    const fileLabel = s.fileName || `${s.id}.json`;
    opt.textContent = `${s.name} (${fileLabel})`;
    if (s.id === state.activeExportStyleId) {
      opt.selected = true;
    }
    dom.exportStyleSelect.appendChild(opt);
  }
  const selected = getSelectedExportStyle();
  // Default presets can be edited/overwritten, only deletion is protected.
  dom.btnExportEditStyle.disabled = !selected;
  dom.btnExportDeleteStyle.disabled = !selected || Boolean(selected.isDefaultPreset);
  applyExportPreview(preserveDraft ? readStyleFromForm() : selected);
}

function fetchExportStyles() {
  return invoke("list_export_styles");
}

let exportDraftSeq = 0;

function captureExportModal() {
  const seq = exportModalOpenSeq;
  const format = state.exportFormat;
  const draftSeq = exportDraftSeq;
  const editingStyleId = state.editingExportStyleId;
  const current = () => state.exportModalOpen && seq === exportModalOpenSeq &&
    format === state.exportFormat && draftSeq === exportDraftSeq &&
    editingStyleId === state.editingExportStyleId;
  return {
    current,
    status(message, isError = false) {
      if (current()) setExportStatus(message, isError);
    },
  };
}

export async function handleReloadExportStyles() {
  const modal = captureExportModal();
  try {
    const snap = await invoke("reload_export_styles");
    if (!modal.current()) return;
    applyExportSnapshot(snap);
    closeExportEditorPanel();
    setExportStatus(t("export.rescanned", { count: state.exportStyles.length }));
  } catch (err) {
    modal.status(t("export.rescanFailed", { err }), true);
  }
}

export async function handleOpenExportStylesDir() {
  const modal = captureExportModal();
  try {
    const dir = await invoke("open_export_styles_dir");
    modal.status(t("export.dirOpened", { dir }));
  } catch (err) {
    modal.status(t("export.openDirFailed", { err }), true);
  }
}

export function readStyleFromForm(overrideId = null) {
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

export function openExportEditorPanel(style, isNew) {
  if (suspendedExportDraft?.forQuit) return;
  ++exportDraftSeq;
  state.editingExportStyleId = isNew ? "" : style.id;
  dom.exportEditorTitle.textContent = isNew
    ? t("export.editorTitleNew")
    : t("export.editorTitleEdit", { file: style.fileName || `${style.id}.json` });
  dom.btnExportSaveStyle.classList.toggle("hidden", isNew);
  fillStyleForm(
    isNew
      ? { ...style, id: "", name: t("export.copySuffix", { name: style.name }) }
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

export function closeExportEditorPanel() {
  if (suspendedExportDraft?.forQuit) return;
  ++exportDraftSeq;
  state.editingExportStyleId = null;
  dom.esId.readOnly = false;
  dom.exportEditorPanel.classList.add("hidden");
  applyExportPreview(getSelectedExportStyle());
}

const EXPORT_FORMAT_META = {
  html: { titleKey: "export.titleHtml", buttonKey: "btnExportRunHtml", run: handleExportTabToHtml },
  docx: { titleKey: "export.titleDocx", buttonKey: "btnExportRunDocx", run: handleExportTabToDocx },
  pdf: { titleKey: "export.titlePdf", buttonKey: "btnExportRunPdf", run: handleExportTabToPdf },
};

let exportBusy = false;
let exportModalOpenSeq = 0;
let mountedExportSeq = null;
let suspendedExportDraft = null;

// Confirm can invalidate a pending opening without replacing the mounted dialog.
function captureDocumentStatus() {
  const seq = mountedExportSeq;
  const format = state.exportFormat;
  return (message, isError = false) => {
    if (seq !== null && seq === mountedExportSeq && format === state.exportFormat) {
      setExportStatus(message, isError);
    }
  };
}

function syncRunButtons() {
  for (const [format, { buttonKey }] of Object.entries(EXPORT_FORMAT_META)) {
    const button = dom[buttonKey];
    if (button) button.disabled = exportBusy || format !== state.exportFormat;
  }
}

export function normalizeExportFormat(format) {
  return format === "html" || format === "docx" ? format : "pdf";
}

export function applyLockedExportFormat(format) {
  const active = normalizeExportFormat(format);
  state.exportFormat = active;
  if (dom.exportModalTitle) {
    dom.exportModalTitle.textContent = t(EXPORT_FORMAT_META[active].titleKey);
  }
  for (const [name, meta] of Object.entries(EXPORT_FORMAT_META)) {
    const button = dom[meta.buttonKey];
    const isActive = name === active;
    button?.classList.toggle("primary", isActive);
    button?.classList.toggle("hidden", !isActive);
    button?.setAttribute?.("aria-hidden", String(!isActive));
  }
  syncRunButtons();
  return dom[EXPORT_FORMAT_META[active].buttonKey];
}

function closeCompetingModals() {
  if (state.gotoLineOpen) hooks.closeGotoLineDialog({ restoreFocus: false });
  if (state.themeModalOpen) {
    hooks.closeThemeModal();
  }
  if (state.displayModalOpen) {
    hooks.closeDisplayModal();
  }
  if (state.aboutModalOpen) {
    hooks.closeAboutModal();
  }
}

export async function openExportModal(preferredFormat = "pdf") {
  if (state.modalOpen || state.gotoLineOpen || suspendedExportDraft?.forQuit) return;
  suspendedExportDraft = null;
  const seq = ++exportModalOpenSeq;
  closeCompetingModals();
  const flushed = await hooks.flushPendingEdit();
  if (seq !== exportModalOpenSeq || !flushed) return;
  if (!isMarkdownFilePath(state.workspace.activeTab?.path) || state.workspace.activeTab?.readOnly) return;
  if (state.workspace.activeTabId == null) {
    setStatusMessage(t("export.openTabFirst"), true);
    return;
  }
  try {
    const snapshot = await fetchExportStyles();
    if (seq !== exportModalOpenSeq) return;
    applyExportSnapshot(snapshot);
    setExportStatus("");
  } catch (err) {
    if (seq !== exportModalOpenSeq) return;
    setExportStatus(t("export.loadFailed", { err }), true);
  }
  closeExportEditorPanel();
  mountedExportSeq = seq;
  state.exportModalOpen = true;
  dom.exportModalBackdrop.classList.remove("hidden");
  applyLockedExportFormat(preferredFormat)?.focus();
}

export function suspendExportDraft({ forQuit = false } = {}) {
  if (!state.exportModalOpen || state.editingExportStyleId === null) return null;
  // Invalidate pending openings, but settle the mounted form by owner identity.
  ++exportModalOpenSeq;
  const owner = { forQuit };
  suspendedExportDraft = owner;
  const format = state.exportFormat;
  const focused = document.activeElement;
  // Keep the form mounted: even blank and partially typed values must survive.
  state.exportModalOpen = false;
  dom.exportModalBackdrop.classList.add("hidden");
  return {
    resume() {
      if (suspendedExportDraft !== owner) return;
      suspendedExportDraft = null;
      closeCompetingModals();
      state.exportModalOpen = true;
      dom.exportModalBackdrop.classList.remove("hidden");
      applyLockedExportFormat(format);
      applyExportPreview(readStyleFromForm());
      if (focused?.isConnected && focused !== document.body && !focused.disabled) {
        focused.focus();
      } else {
        dom.esName.focus();
      }
    },
    discard() {
      if (suspendedExportDraft !== owner) return;
      suspendedExportDraft = null;
      closeExportModal();
    },
  };
}

export function closeExportModal() {
  ++exportModalOpenSeq;
  if (suspendedExportDraft?.forQuit) return;
  suspendedExportDraft = null;
  mountedExportSeq = null;
  if (!state.exportModalOpen) {
    if (state.editingExportStyleId !== null) closeExportEditorPanel();
    return;
  }
  state.exportModalOpen = false;
  closeExportEditorPanel();
  dom.exportModalBackdrop.classList.add("hidden");
  hooks.focusEditor();
}

export async function handleSaveExportStyle({ forceNew = false } = {}) {
  const modal = captureExportModal();
  const targetId = forceNew ? dom.esId.value.trim() : (state.editingExportStyleId || "");
  const draft = readStyleFromForm(targetId);
  if (!draft.name) {
    setExportStatus(t("export.nameRequired"), true);
    return;
  }
  if (forceNew) {
    if (!draft.id) {
      setExportStatus(t("export.idRequired"), true);
      dom.esId.focus();
      return;
    }
    const existing = state.exportStyles.find(
      (s) => s.id.toLowerCase() === draft.id.toLowerCase()
    );
    if (existing) {
      setExportStatus(
        t("export.idExists", { file: existing.fileName || `${existing.id}.json` }),
        true
      );
      dom.esId.focus();
      dom.esId.select();
      return;
    }
  } else if (!draft.id) {
    setExportStatus(t("export.noOverwriteId"), true);
    return;
  }
  try {
    const snap = await invoke("save_export_style", {
      style: draft,
      allowOverwrite: !forceNew,
    });
    if (!modal.current()) return;
    const prevIds = new Set(state.exportStyles.map((s) => s.id));
    applyExportSnapshot(snap);
    const savedId =
      draft.id ||
      state.exportStyles.find((s) => !prevIds.has(s.id))?.id ||
      state.activeExportStyleId;
    if (savedId) {
      await invoke("set_active_export_style", { styleId: savedId });
      if (!modal.current()) return;
      state.activeExportStyleId = savedId;
    }
    closeExportEditorPanel();
    populateExportStyleSelect();
    setExportStatus(t("export.savedProfile", { id: savedId }));
  } catch (err) {
    modal.status(t("export.saveFailed", { err }), true);
  }
}

export async function handleDeleteExportStyle() {
  const modal = captureExportModal();
  const selected = getSelectedExportStyle();
  if (!selected || selected.isDefaultPreset) return;
  try {
    const snap = await invoke("delete_export_style", { styleId: selected.id });
    if (!modal.current()) return;
    applyExportSnapshot(snap);
    setExportStatus(
      t("export.deletedProfile", { file: selected.fileName || `${selected.id}.json` })
    );
  } catch (err) {
    modal.status(t("export.deleteFailed", { err }), true);
  }
}

async function submitExport(command, format, args) {
  let diagrams;
  try {
    if (state.mermaidExportMode === "rendered") {
      const snapshot = await invoke("extract_tab_mermaid_blocks", { tabId: args.tabId });
      const styleId = args.styleId || state.printStyleId;
      const style = state.exportStyles.find(s => s.id === styleId);
      diagrams = await prepareDiagramSnapshot(snapshot, {
        format, grayscale: style?.grayscalePrint ?? (styleId === "print-bw"),
      });
    }
    if (hooks.hasPendingEdit()) throw new Error("STALE_EXPORT_REVISION");
    return await invoke(command, { ...args, ...diagrams });
  } catch (err) {
    if (String(err).includes("STALE_EXPORT_REVISION")) throw t("export.staleRevision");
    throw err;
  }
}

export async function handlePrintDocument(styleId = null) {
  const modal = state.exportModalOpen ? captureExportModal() : null;
  if (!(await hooks.flushPendingEdit())) return;
  if (!isMarkdownFilePath(state.workspace.activeTab?.path)) return;
  if (state.workspace.activeTab?.readOnly) {
    const msg = t("largeFile.readOnlyNoPrint");
    if (modal) {
      modal.status(msg, true);
    } else {
      setStatusMessage(msg, true);
    }
    return;
  }
  const activeId = state.workspace.activeTabId;
  if (activeId == null) {
    setStatusMessage(t("export.noPrintableTab"), true);
    return;
  }
  try {
    const doc = await submitExport("build_print_document", "pdf", {
      tabId: activeId,
      styleId: styleId || null,
    });
    let styleEl = document.head.querySelector("style#print-style-sheet");
    if (!styleEl) {
      styleEl = document.createElement("style");
      styleEl.id = "print-style-sheet";
      document.head.appendChild(styleEl);
    }
    styleEl.textContent = `@media print {\n${doc.css}\n}`;
    dom.printSheet.innerHTML = doc.html;
    if (modal?.current()) {
      closeExportModal();
    }
    window.print();
  } catch (err) {
    const msg = t("export.printPrepFailed", { err });
    if (modal) {
      modal.status(msg, true);
    } else {
      setStatusMessage(msg, true);
    }
  }
}

export async function handleExportTabToHtml() {
  const status = captureDocumentStatus();
  if (!(await hooks.flushPendingEdit())) return;
  const activeTab = state.workspace.activeTab;
  if (!activeTab || activeTab.readOnly || !isMarkdownFilePath(activeTab.path)) return;
  const styleId = state.activeExportStyleId || "default";
  try {
    const outputPath = await invoke("pick_export_html_path", {
      defaultName: activeTab.title || "document",
    });
    if (!outputPath) return;
    status(t("export.generatingHtml"));
    const savedPath = await submitExport("export_markdown_html", "html", {
      tabId: activeTab.id,
      styleId,
      outputPath,
    });
    status(t("export.htmlSaved", { path: savedPath }));
    setStatusMessage(t("export.htmlSavedStatus", { path: savedPath }));
  } catch (err) {
    status(t("export.htmlFailed", { err: String(err) }), true);
  }
}

export async function handleExportTabToDocx() {
  const status = captureDocumentStatus();
  if (!(await hooks.flushPendingEdit())) return;
  const activeTab = state.workspace.activeTab;
  if (!activeTab || activeTab.readOnly || !isMarkdownFilePath(activeTab.path)) return;
  const styleId = state.activeExportStyleId || "default";
  try {
    const outputPath = await invoke("pick_export_docx_path", {
      defaultName: activeTab.title || "document",
    });
    if (!outputPath) return;
    status(t("export.generatingDocx"));
    const savedPath = await submitExport("export_tab_to_docx", "docx", {
      tabId: activeTab.id,
      styleId,
      outputPath,
    });
    status(t("export.docxSaved", { path: savedPath }));
    setStatusMessage(t("export.docxSavedStatus", { path: savedPath }));
  } catch (err) {
    status(t("export.docxFailed", { err: String(err) }), true);
  }
}

export async function handleExportTabToPdf() {
  const status = captureDocumentStatus();
  if (!(await hooks.flushPendingEdit())) return;
  const activeTab = state.workspace.activeTab;
  if (!activeTab || activeTab.readOnly || !isMarkdownFilePath(activeTab.path)) return;
  const styleId = state.activeExportStyleId || "default";
  try {
    const outputPath = await invoke("pick_export_pdf_path", {
      defaultName: activeTab.title || "document",
    });
    if (!outputPath) return;
    status(t("export.generatingPdf"));
    const savedPath = await submitExport("export_tab_to_pdf", "pdf", {
      tabId: activeTab.id,
      styleId,
      outputPath,
    });
    status(t("export.pdfSaved", { path: savedPath }));
    setStatusMessage(t("export.pdfSavedStatus", { path: savedPath }));
  } catch (err) {
    const msg = String(err);
    if (msg.includes("BROWSER_NOT_FOUND")) {
      status(t("export.browserNotFound"), true);
    } else {
      status(t("export.pdfFailed", { err: msg }), true);
    }
  }
}


function syncMermaidExportMode() {
  const rendered = state.mermaidExportMode === "rendered";
  dom.exportMermaidMode.value = state.mermaidExportMode;
  dom.miExportMermaidRendered.classList.toggle("checked", rendered);
  dom.miExportMermaidRendered.setAttribute("aria-checked", String(rendered));
}

export function setMermaidExportMode(mode) {
  state.mermaidExportMode = mode === "source" ? "source" : "rendered";
  syncMermaidExportMode();
  try {
    localStorage.setItem(MERMAID_EXPORT_MODE_KEY, state.mermaidExportMode);
  } catch {
    // Keep the session preference when storage is unavailable.
  }
}

export function bindExportEvents() {
  syncMermaidExportMode();
  dom.exportMermaidMode.addEventListener("change", () => setMermaidExportMode(dom.exportMermaidMode.value));
  dom.btnCloseExportModal.addEventListener("click", closeExportModal);
  dom.btnExportCancel.addEventListener("click", closeExportModal);
  dom.btnExportOpenDir.addEventListener("click", handleOpenExportStylesDir);
  dom.btnExportReloadStyles.addEventListener("click", handleReloadExportStyles);
  dom.exportStyleSelect.addEventListener("change", async () => {
    const styleId = dom.exportStyleSelect.value;
    state.activeExportStyleId = styleId;
    closeExportEditorPanel();
    const modal = captureExportModal();
    populateExportStyleSelect();
    try {
      await invoke("set_active_export_style", { styleId });
    } catch (err) {
      modal.status(t("export.switchFailed", { err }), true);
    }
  });
  dom.btnExportNewStyle.addEventListener("click", () => {
    const base = getSelectedExportStyle() || {
      name: t("export.customStyleName"),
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
  for (const [format, { buttonKey, run }] of Object.entries(EXPORT_FORMAT_META)) {
    dom[buttonKey]?.addEventListener("click", async () => {
      if (!state.exportModalOpen || state.exportFormat !== format || exportBusy || dom[buttonKey].disabled) return;
      exportBusy = true;
      syncRunButtons();
      try {
        await run();
      } finally {
        exportBusy = false;
        syncRunButtons();
      }
    });
  }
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
}
