import { t } from "../i18n.js";
import { dom, invoke, state, setStatusMessage } from "./state.js";
import { pathKey } from "./quick-open.js";
import { initQuickOpen, renderMatches } from "./quick-panel.js";

let hooks;
let tree = null;
let files = [];
let scanSeq = 0;
const expanded = new Set();

function report(err) {
  setStatusMessage(t("folder.error", { err }), true, 7000);
}

async function openPath(targetPath) {
  try {
    if (!(await hooks.flushPendingEdit())) return;
    const seq = hooks.beginWorkspaceMutation();
    const snapshot = await invoke("open_folder_file", { targetPath });
    if (!hooks.applyWorkspace(snapshot, { seq, preserveEditorFocus: true })) return;
    if (state.searchOpen) hooks.runSearch();
  } catch (err) {
    report(err);
  }
}

function button(label, action, className = "outline-item") {
  const el = document.createElement("button");
  el.type = "button";
  el.className = className;
  el.textContent = label;
  el.onclick = action;
  return el;
}

export function highlightFolderFile() {
  const active = pathKey(state.workspace.activeTab?.path);
  for (const el of dom.folderTree.querySelectorAll("[data-path]")) {
    const current = el.dataset.path === active;
    el.classList.toggle("active", current);
    if (current) el.setAttribute("aria-current", "page");
    else el.removeAttribute("aria-current");
  }
}

function appendRows(entries, container, depth) {
  for (const entry of entries) {
    const { name, path, relPath, isDir, children } = entry;
    const row = document.createElement("div");
    row.className = "folder-row";
    row.style.setProperty("--depth", depth);
    const item = button(name, () => openPath(path));
    item.title = path;
    if (isDir) {
      const open = expanded.has(relPath);
      item.textContent = `${open ? "▾" : "▸"}  ${name}`;
      item.setAttribute("aria-expanded", String(open));
      item.onclick = () => {
        if (open) expanded.delete(relPath);
        else expanded.add(relPath);
        const index = Array.from(dom.folderTree.children).indexOf(row);
        renderFolder();
        dom.folderTree.children[index].firstElementChild.focus({ preventScroll: true });
      };
    } else {
      item.dataset.path = pathKey(path);
    }
    const more = button("…", () => showOptions(entry), "folder-more");
    more.title = t("folder.actions", { name });
    more.setAttribute("aria-label", more.title);
    row.oncontextmenu = (event) => {
      event.preventDefault();
      showOptions(entry);
    };
    row.append(item, more);
    container.append(row);
    if (isDir && expanded.has(relPath)) appendRows(children, container, depth + 1);
  }
}

export function renderFolder() {
  hooks.updateFolderScope(tree?.rootPath);
  dom.folderTitle.textContent = tree?.rootName || t("menu.view.folderSidebar");
  dom.folderTitle.title = tree?.rootPath || dom.folderTitle.textContent;
  dom.folderNew.disabled = !tree;
  dom.folderRefresh.disabled = !state.displayPrefs.lastFolderPath;
  dom.folderNotice.classList.toggle("hidden", !tree?.truncated);
  dom.folderNotice.textContent = tree?.truncated ? t("folder.truncated") : "";
  const rows = document.createDocumentFragment();
  if (!tree) rows.append(button(t("menu.file.openFolder"), pickFolder));
  else if (!tree.entries.length) rows.append(button(t("folder.new"), () => editName("")));
  else appendRows(tree.entries, rows, 0);
  dom.folderTree.replaceChildren(rows);
  highlightFolderFile();
}

function collectFiles(entries) {
  return entries.flatMap(entry => entry.isDir ? collectFiles(entry.children) : [entry]);
}

async function scan(reveal = false) {
  const seq = ++scanSeq;
  dom.folderTree.setAttribute("aria-busy", "true");
  dom.folderNotice.classList.remove("hidden");
  dom.folderNotice.textContent = t("folder.loading");
  try {
    const result = await invoke("scan_folder");
    if (seq !== scanSeq) return;
    if (tree?.rootPath !== result.rootPath) expanded.clear();
    tree = result;
    files = collectFiles(tree.entries);
    state.displayPrefs.lastFolderPath = tree.rootPath;
    if (reveal) setFolderVisible(true);
    if (dom.quickOpen.open) renderMatches();
  } catch (err) {
    if (seq === scanSeq) report(err);
  } finally {
    if (seq === scanSeq) {
      dom.folderTree.removeAttribute("aria-busy");
      renderFolder();
    }
  }
}

export async function pickFolder() {
  try {
    const path = await invoke("pick_open_folder");
    if (!path) return;
    state.displayPrefs.lastFolderPath = path;
    if (tree?.rootPath !== path) {
      // Never apply stale relative actions to a newly authorized folder.
      tree = null;
      files = [];
      renderFolder();
      if (dom.quickOpen.open) renderMatches();
    }
    await scan(true);
  } catch (err) {
    report(err);
  }
}

export function setFolderVisible(visible) {
  state.displayPrefs.showFolderSidebar = visible;
  hooks.applyDisplayPrefs({ immediate: true });
}

export function restoreFolder() {
  if (state.displayPrefs.lastFolderPath) return scan();
  renderFolder();
}

function editName(parentRel, entry = null) {
  const { rootPath } = tree;
  const label = t(entry ? "folder.rename" : "folder.new");
  dom.folderActionTitle.textContent = label;
  dom.folderSubmit.textContent = label;
  dom.folderOptions.hidden = true;
  dom.folderForm.hidden = false;
  dom.folderName.value = entry?.name || "";
  dom.folderForm.onsubmit = async event => {
    event.preventDefault();
    const name = dom.folderName.value;
    dom.folderActions.close();
    try {
      if (entry) {
        if (name === entry.name) return;
        if (!(await hooks.flushPendingEdit())) return;
        if (tree?.rootPath !== rootPath) return;
        const seq = hooks.beginWorkspaceMutation();
        const snapshot = await invoke("rename_folder_file", {
          targetPath: entry.relPath, newName: name,
        });
        hooks.applyWorkspace(snapshot, { seq });
      } else {
        if (tree?.rootPath !== rootPath) return;
        const path = await invoke("create_folder_file", { parentRel, fileName: name });
        if (tree?.rootPath === rootPath && parentRel) expanded.add(parentRel);
        await openPath(path);
      }
      if (tree?.rootPath === rootPath) await scan();
    } catch (err) {
      report(err);
    }
  };
  if (!dom.folderActions.open) dom.folderActions.showModal();
  dom.folderName.focus();
  dom.folderName.select();
}

async function confirmDelete(entry) {
  const { rootPath } = tree;
  dom.folderActions.close();
  const answer = await hooks.showModal({
    title: t("folder.delete"),
    body: t("folder.confirm", { path: entry.relPath }),
    buttons: [
      { label: t("modal.cancel"), value: "cancel" },
      { label: t("folder.delete"), value: "delete", variant: "danger" },
    ],
  });
  if (answer !== "delete" || tree?.rootPath !== rootPath) return;
  try {
    await invoke("delete_folder_file", { targetPath: entry.relPath });
    if (tree?.rootPath === rootPath) await scan();
    await hooks.checkExternalChanges({ force: true });
  } catch (err) {
    report(err);
  }
}

function showOptions(entry) {
  const parent = entry.isDir ? entry.relPath : entry.relPath.split("/").slice(0, -1).join("/");
  dom.folderActionTitle.textContent = entry.name;
  dom.folderOptions.hidden = false;
  dom.folderForm.hidden = true;
  dom.folderOptions.replaceChildren(button(t("folder.new"), () => editName(parent)));
  if (!entry.isDir) {
    dom.folderOptions.append(
      button(t("folder.rename"), () => editName(parent, entry)),
      button(t("tab.copyPath"), async () => {
        dom.folderActions.close();
        try {
          await navigator.clipboard.writeText(entry.path);
          setStatusMessage(t("status.pathCopied"));
        } catch (err) {
          setStatusMessage(t("status.copyPathFailed", { err }), true);
        }
      }),
      button(t("folder.delete"), () => confirmDelete(entry)),
    );
  }
  dom.folderOptions.append(button(t("modal.cancel"), () => dom.folderActions.close()));
  dom.folderActions.showModal();
}

export function initFolder(deps) {
  hooks = deps;
  dom.folderOpen.onclick = pickFolder;
  dom.folderCollapse.onclick = () => setFolderVisible(false);
  dom.folderRefresh.onclick = restoreFolder;
  dom.folderNew.onclick = () => editName("");
  dom.folderCancel.onclick = () => dom.folderActions.close();
  initQuickOpen({ getFiles: () => files, openPath, selectTab: hooks.handleSelectTab });
}
