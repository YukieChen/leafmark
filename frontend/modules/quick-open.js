export function pathKey(path) {
  if (!path) return null;
  return /^(?:[a-z]:[\\/]|\\\\)/i.test(path) ? path.replaceAll("\\", "/").toLowerCase() : path;
}

function score(text, query) {
  const value = text.toLowerCase();
  const index = value.indexOf(query);
  if (index >= 0) return index === 0 ? 4 : 2 + 1 / (index + 1);
  let next = 0;
  for (const char of query) {
    const pos = value.indexOf(char, next);
    if (pos < 0) return 0;
    next = pos + char.length;
  }
  return 1 / next;
}

export function quickMatches(tabs, files, input) {
  const query = input.trim().toLowerCase().replaceAll("\\", "/");
  const candidates = new Map();
  for (const tab of tabs) {
    candidates.set(pathKey(tab.path) ?? tab.id, { tabId: tab.id, name: tab.title, path: tab.path });
  }
  for (const file of files) {
    const key = pathKey(file.path);
    const open = candidates.get(key);
    if (open) open.relPath = file.relPath;
    else candidates.set(key, { name: file.name, path: file.path, relPath: file.relPath });
  }
  const matches = [];
  for (const item of candidates.values()) {
    const location = item.relPath || item.path?.replaceAll("\\", "/") || "";
    const rank = query ? Math.max(score(item.name, query), score(location, query) / 2) : 1;
    if (rank) matches.push({ ...item, location, rank });
  }
  return matches.sort((a, b) => b.rank - a.rank);
}
