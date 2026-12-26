const assets = new Map();
const renders = new WeakMap();
const diagramSources = new WeakMap();
const renderedMath = new WeakSet();
let mermaidTheme;
let diagramId = 0;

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

async function renderDiagrams(elements, isDark, isCurrentRender) {
  await load("./vendor/mermaid/mermaid.min.js");
  const theme = isDark ? "dark" : "default";
  for (const el of elements) {
    if (!isCurrentRender()) return;
    if (theme !== mermaidTheme) {
      window.mermaid.initialize({
        startOnLoad: false,
        securityLevel: "strict",
        suppressErrorRendering: true,
        theme,
      });
      mermaidTheme = theme;
    }
    // A theme change must read the original fence, not the SVG's labels.
    if (!diagramSources.has(el)) diagramSources.set(el, el.textContent);
    try {
      const { svg } = await window.mermaid.render(`leafmark-${++diagramId}`, diagramSources.get(el));
      if (!isCurrentRender()) return;
      el.innerHTML = svg;
    } catch (err) {
      if (!isCurrentRender()) return;
      const error = document.createElement("pre");
      error.className = "md-mermaid-error";
      error.textContent = String(err?.message ?? err);
      el.replaceChildren(error);
    }
  }
}

export async function enhancePreview(previewEl, { isDark, renderToken }) {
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
  await Promise.all([
    mathEls.length && renderMath(mathEls, isCurrentRender),
    mermaidEls.length && renderDiagrams(mermaidEls, isDark, isCurrentRender),
  ]);
}
