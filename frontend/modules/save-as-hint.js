function parentDirectory(path) {
  if (/^(?:[a-z]:[\\/]|\\\\|\/\/)/i.test(path)) {
    path = path.replaceAll("\\", "/").toLowerCase()
      .replace(/^\/\/\?\/unc\//, "//").replace(/^\/\/\?\//, "");
  }
  return path.slice(0, path.lastIndexOf("/") + 1);
}

export function didChangeDirectory(oldPath, newPath) {
  return Boolean(oldPath && newPath && parentDirectory(oldPath) !== parentDirectory(newPath));
}

function normalizeLabel(label) {
  return label.trim().replace(/\s+/g, " ").toLowerCase();
}

function isRelativeLocalTarget(destination) {
  const target = destination?.trim();
  return Boolean(target) && !/^(?:[a-z][a-z\d+.-]*:|[#/\\])/i.test(target);
}

export function hasRelativeLocalImage(markdown) {
  const defs = new Map();
  let fence = "";
  const text = markdown.split(/\r?\n/).map((line) => {
    const marker = /^\s*(?:>\s*)*(`{3,}|~{3,})(.*)$/.exec(line);
    if (fence) {
      if (marker && marker[1].startsWith(fence) && !marker[2].trim()) fence = "";
      return "";
    }
    if (marker) {
      fence = marker[1];
      return "";
    }
    const def = /^\s{0,3}\[([^\]]+)\]:\s*(?:<([^>\r\n]+)>|(\S+))/.exec(line);
    if (def) {
      const label = normalizeLabel(def[1]);
      if (label && !defs.has(label)) defs.set(label, def[2] ?? def[3]);
      return "";
    }
    return line;
  }).join("\n");

  const images = /!\[[^\]]*\]\(\s*(?:<([^>]*)>|([^\s)]*))|<img\b[^>]*?\ssrc\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))/gi;
  for (const match of text.matchAll(images)) {
    if (isRelativeLocalTarget(match[1] ?? match[2] ?? match[3] ?? match[4] ?? match[5])) return true;
  }
  if (!defs.size) return false;
  const references = /!\[([^\]]*)\](?:\[([^\]]*)\]|(?!\(|\[))/g;
  for (const [, alt, label] of text.matchAll(references)) {
    if (isRelativeLocalTarget(defs.get(normalizeLabel(label || alt)))) return true;
  }
  return false;
}
