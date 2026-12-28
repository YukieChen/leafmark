const assets = new Map();
const renders = new WeakMap();
const diagramSources = new WeakMap();
const renderedMath = new WeakSet();
let mermaidTheme;
let diagramId = 0;

const beautifulHeader = /^(?:flowchart|graph|sequenceDiagram|stateDiagram(?:-v2)?|classDiagram|erDiagram|xychart-beta)\b/i;

// The primary renderer dispatches on the first line, not the first non-comment line.
function diagramBody(source) {
  const lines = source.split(/\r?\n/);
  let i = 0;
  while (i < lines.length) {
    const line = lines[i].trim();
    if (line === "---") {
      do { i++; } while (i < lines.length && lines[i].trim() !== "---");
    } else if (line.startsWith("%%{")) {
      while (i < lines.length && !lines[i].includes("}%%")) i++;
    } else if (line && !line.startsWith("%%")) {
      break;
    }
    i++;
  }
  return lines.slice(i).join("\n").trimStart();
}

export function isBeautifulMermaidSupported(source) {
  return beautifulHeader.test(diagramBody(source));
}

let beautifulModule;
function loadBeautifulMermaid() {
  return beautifulModule ??= import("../vendor/beautiful-mermaid/beautiful-mermaid.min.js")
    .catch(error => {
      beautifulModule = undefined;
      throw error;
    });
}

function diagramColors(isDark, colors) {
  const root = globalThis.document?.documentElement;
  const css = root && globalThis.getComputedStyle?.(root);
  const get = name => css?.getPropertyValue(name).trim();
  return {
    bg: colors?.bg || get("--bg") || (isDark ? "#15191f" : "#ffffff"),
    fg: colors?.fg || get("--fg") || get("--text") || (isDark ? "#e6edf3" : "#1f2328"),
    accent: colors?.accent || get("--accent") || (isDark ? "#2dd4bf" : "#0f766e"),
    surface: colors?.surface || colors?.bgElevated || get("--bg-elevated") || (isDark ? "#1c222b" : "#f6f8fa"),
    border: colors?.border || get("--border") || (isDark ? "#303946" : "#d0d7de"),
  };
}

function load(url) {
  if (assets.has(url)) return assets.get(url);
  const promise = new Promise((resolve, reject) => {
    const css = url.endsWith(".css");
    const node = document.createElement(css ? "link" : "script");
    if (css) {
      node.rel = "stylesheet";
      node.href = url;
    } else {
      node.src = url;
    }
    node.onload = resolve;
    node.onerror = () => {
      node.remove();
      assets.delete(url);
      reject(new Error(`Cannot load ${url}`));
    };
    document.head.appendChild(node);
  });
  assets.set(url, promise);
  return promise;
}

async function renderMath(elements, isCurrentRender) {
  await Promise.all([
    load("./vendor/katex/katex.min.css"),
    load("./vendor/katex/katex.min.js"),
  ]);
  if (!isCurrentRender()) return;
  for (const el of elements) {
    if (renderedMath.has(el)) continue;
    window.katex.render(el.textContent, el, {
      displayMode: el.classList.contains("md-math-display"),
      throwOnError: false,
      trust: false,
    });
    renderedMath.add(el);
  }
}

function sanitizeSvg(svg) {
  if (typeof svg !== "string" || !/^<svg[\s>]/i.test(svg.trimStart())) {
    throw new Error("Invalid diagram SVG");
  }
  // Non-browser callers cannot safely inspect embedded HTML or decoded attributes.
  if (typeof DOMParser === "undefined") {
    if (/<(?:script|foreignObject|iframe|object|embed|animate\w*|set|image|use)\b|\bon\w+\s*=|(?:href|src)\s*=|javascript\s*:|@import|url\(\s*[^#]/i.test(svg)) {
      throw new Error("Unsafe diagram SVG");
    }
    return svg;
  }

  const doc = new DOMParser().parseFromString(svg, "image/svg+xml");
  const root = doc.documentElement;
  if (root.localName !== "svg" || doc.querySelector("parsererror")) {
    throw new Error("Invalid diagram SVG");
  }
  // Keep Mermaid's XHTML text labels, but not active content or external references.
  const unsafe = /javascript:|@import|url\((?!['"]?#)/i;
  for (const node of doc.querySelectorAll("*")) {
    const tag = node.localName.toLowerCase();
    if (/^(script|iframe|object|embed|link|meta|base|image|img|audio|video|animate\w*|set|discard)$/.test(tag) ||
        (tag === "style" && unsafe.test(node.textContent.replace(/\s/g, "")))) {
      node.remove();
      continue;
    }
    for (const attr of [...node.attributes]) {
      const value = attr.value.replace(/[\s\x00-\x1f]/g, "");
      if (/^on/i.test(attr.localName) || unsafe.test(value) ||
          (/^(href|src|srcset|action|formaction)$/i.test(attr.localName) && !value.startsWith("#"))) {
        node.removeAttributeNode(attr);
      }
    }
  }
  return root.outerHTML;
}

export async function renderMermaidDiagram(source, { isDark = false, themeColors = null } = {}) {
  const body = diagramBody(source);
  if (beautifulHeader.test(body)) {
    try {
      const { renderMermaidSVG } = await loadBeautifulMermaid();
      return sanitizeSvg(renderMermaidSVG(body, diagramColors(isDark, themeColors)));
    } catch {
      // Extended syntax or a failed module load: retry the unmodified fence below.
    }
  }

  await load("./vendor/mermaid/mermaid.min.js");
  const theme = isDark ? "dark" : "default";
  if (theme !== mermaidTheme) {
    window.mermaid.initialize({
      startOnLoad: false,
      securityLevel: "strict",
      suppressErrorRendering: true,
      theme,
    });
    mermaidTheme = theme;
  }
  const { svg } = await window.mermaid.render(`leafmark-${++diagramId}`, source);
  return sanitizeSvg(svg);
}

async function renderDiagrams(elements, { isDark }, isCurrentRender) {
  let failed = false;
  for (const el of elements) {
    if (!isCurrentRender()) return;
    // A theme change must read the original fence, not the SVG's labels.
    if (!diagramSources.has(el)) diagramSources.set(el, el.textContent);
    try {
      const svg = await renderMermaidDiagram(diagramSources.get(el), { isDark });
      if (!isCurrentRender()) return;
      el.innerHTML = svg;
    } catch (err) {
      if (!isCurrentRender()) return;
      failed = true;
      const error = document.createElement("pre");
      error.className = "md-mermaid-error";
      error.textContent = String(err?.message ?? err);
      el.replaceChildren(error);
    }
  }
  return failed;
}

export async function enhancePreview(previewEl, options) {
  const { renderToken } = options;
  const mathEls = previewEl.querySelectorAll(".md-math-inline, .md-math-display");
  const mermaidEls = previewEl.querySelectorAll(".md-mermaid");
  if (!mathEls.length && !mermaidEls.length) {
    renders.delete(previewEl);
    return;
  }
  // Invalidate earlier calls even on a theme change within the same Markdown render.
  const isCurrentRender = () => renders.get(previewEl) === isCurrentRender &&
    (typeof renderToken !== "function" || renderToken());
  renders.set(previewEl, isCurrentRender);
  // A failed math asset must not allow a retry to interrupt pending diagrams.
  const [math, diagrams] = await Promise.allSettled([
    mathEls.length && renderMath(mathEls, isCurrentRender),
    mermaidEls.length && renderDiagrams(mermaidEls, options, isCurrentRender),
  ]);
  if (math.status === "rejected") throw math.reason;
  if (diagrams.status === "rejected") throw diagrams.reason;
  return { failed: diagrams.value === true };
}
