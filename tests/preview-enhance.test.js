import { expect, test } from "bun:test";
import { isBeautifulMermaidSupported, renderMermaidDiagram } from "../frontend/modules/preview-enhance.js";

function element(className, textContent) {
  return {
    className,
    textContent,
    classList: { contains: name => name === className },
    replaceChildren(...children) { this.children = children; },
  };
}

let instance = 0;
function previewTest(name, run) {
  test(name, async () => {
    const assets = [];
    const elements = [];
    const preview = {
      querySelectorAll(selector) {
        const selectors = selector.split(/,\s*/);
        return elements.filter(el => selectors.includes(`.${el.className}`));
      },
    };
    globalThis.window = Object.create(globalThis);
    globalThis.document = {
      createElement: tag => ({ tag }),
      head: {
        appendChild(node) {
          assets.push([node.tag, node.href ?? node.src]);
          node.onload();
        },
      },
    };
    try {
      // Each preview starts with a cold asset and theme cache.
      const { enhancePreview } = await import(`../frontend/modules/preview-enhance.js?case=${++instance}`);
      const render = (isDark = false) => enhancePreview(preview, { isDark, renderToken: () => true });
      await run({ assets, elements, render });
    } finally {
      delete globalThis.document;
      delete globalThis.window;
    }
  });
}

previewTest("ordinary Markdown loads no scripts or stylesheets", async ({ elements, render, assets }) => {
  elements.push(element("paragraph", "Plain text"));
  await render();
  expect(assets).toEqual([]);
});

previewTest("math loads only KaTeX and renders untrusted inline and display expressions", async ({
  elements, render, assets,
}) => {
  const calls = [];
  window.katex = {
    render(source, target, { trust, throwOnError, displayMode }) {
      calls.push({ source, target, trust, throwOnError, displayMode });
    },
  };
  const inline = element("md-math-inline", "x^2");
  const display = element("md-math-display", "\\sqrt{y}");
  elements.push(inline, display);
  await render();

  expect(assets.sort()).toEqual([
    ["link", "./vendor/katex/katex.min.css"],
    ["script", "./vendor/katex/katex.min.js"],
  ]);
  expect(calls).toEqual([
    { source: "x^2", target: inline, trust: false, throwOnError: false, displayMode: false },
    { source: "\\sqrt{y}", target: display, trust: false, throwOnError: false, displayMode: true },
  ]);
});

test("routing skips comments, multiline init and frontmatter, but only checks the header", () => {
  const prefix = "\r\n %% comment\r\n%%{init:\n {\"theme\":\"dark\"}\n}%%\n---\ntitle: Test\n---\n  ";
  expect(isBeautifulMermaidSupported(prefix + "SEQUENCEDIAGRAM")).toBe(true);
  for (const source of ["graphical", "xychart", "pie\nflowchart TD", "gitGraph", "---\ngraph TD"]) {
    expect(isBeautifulMermaidSupported(prefix + source)).toBe(false);
  }
});

previewTest("gantt, pie and mindmap load only strict Mermaid and get distinct IDs", async ({
  elements, render, assets,
}) => {
  const path = require.resolve("../frontend/vendor/beautiful-mermaid/beautiful-mermaid.min.js");
  const before = require.cache[path];
  const sources = ["gantt\n title Schedule", "pie\n \"A\": 1", "mindmap\n root"];
  const calls = [];
  const settings = [];
  window.mermaid = {
    initialize(config) { settings.push(config.securityLevel); },
    async render(id, source) {
      calls.push({ id, source });
      return { svg: "<svg>fallback</svg>" };
    },
  };
  elements.push(...sources.map(source => element("md-mermaid", source)));
  await render();
  expect(calls.map(call => call.source)).toEqual(sources);
  expect(new Set(calls.map(call => call.id)).size).toBe(3);
  expect(settings).toEqual(["strict"]);
  expect(assets).toEqual([["script", "./vendor/mermaid/mermaid.min.js"]]);
  expect(require.cache[path]).toBe(before);
});

previewTest("supported families render real themed SVG without standard Mermaid", async ({
  elements, render, assets,
}) => {
  for (const source of [
    "flowchart TD\n A --> B", "graph LR\n A --> B",
    "%% comment\n---\ntitle: Greeting\n---\nsequenceDiagram\nAlice->>Bob: Hi",
    "stateDiagram\n[*] --> Ready", "stateDiagram-v2\n[*] --> Ready",
    "classDiagram\nclass User", "erDiagram\nUSER ||--o{ POST : writes",
    "xychart-beta\n x-axis [Jan, Feb]\n bar [1, 2]",
  ]) elements.push(element("md-mermaid", source));

  await render();
  for (const diagram of elements) {
    expect(diagram.innerHTML).toMatch(/^<svg\b/);
    expect(diagram.innerHTML).toContain("--bg:#ffffff");
  }
  expect(elements[2].innerHTML).toContain("Alice");
  elements[0].textContent = "already rendered";
  await render(true);
  expect(elements[0].innerHTML).toContain("--bg:#15191f");
  expect(assets).toEqual([]);
});

test("explicit palette overrides preview defaults for standalone rendering", async () => {
  const themeColors = {
    bg: "#123456", fg: "#abcdef", accent: "#112233", surface: "#334455", border: "#778899",
  };
  const svg = await renderMermaidDiagram("graph LR\n A --> B", { themeColors });
  for (const [name, color] of Object.entries(themeColors)) {
    expect(svg).toContain(`--${name}:${color}`);
  }
});

previewTest("Mermaid loads once and redraws the original source in strict light and dark themes", async ({
  elements, render, assets,
}) => {
  const diagram = element("md-mermaid", "graph TD; A-->B");
  elements.push(diagram);
  const settings = [];
  const sources = [];
  window.mermaid = {
    initialize({ securityLevel, theme }) { settings.push({ securityLevel, theme }); },
    async render(id, source) {
      sources.push(source);
      return { svg: `<svg>${settings.at(-1).theme}</svg>` };
    },
  };

  await render(false);
  expect(diagram.innerHTML).toBe("<svg>default</svg>");
  diagram.textContent = "default"; // The rendered SVG's label replaces the fence text.
  await render(true);
  expect(diagram.innerHTML).toBe("<svg>dark</svg>");
  expect(sources).toEqual(["graph TD; A-->B", "graph TD; A-->B"]);
  expect(settings).toEqual([
    { securityLevel: "strict", theme: "default" },
    { securityLevel: "strict", theme: "dark" },
  ]);
  expect(assets).toEqual([["script", "./vendor/mermaid/mermaid.min.js"]]);
});

for (const outcome of ["success", "failure"]) {
  previewTest(`a late Mermaid ${outcome} cannot replace a newer diagram`, async ({ elements, render }) => {
    const diagram = element("md-mermaid", "graph LR; A-->B");
    elements.push(diagram);
    const started = Promise.withResolvers();
    const pending = Promise.withResolvers();
    window.mermaid = {
      initialize() {},
      render() {
        started.resolve();
        return pending.promise;
      },
    };

    const stale = render(false);
    await started.promise;
    window.mermaid.render = async () => ({ svg: "<svg>new</svg>" });
    await render(true);
    if (outcome === "success") pending.resolve({ svg: "<svg>old</svg>" });
    else pending.reject(new Error("old error"));
    await stale;

    expect(diagram.innerHTML).toBe("<svg>new</svg>");
    expect(diagram.children).toBe(undefined);
  });
}

previewTest("Mermaid errors put hostile markup in a pre as literal text, never HTML", async ({
  elements, render,
}) => {
  const diagram = element("md-mermaid", "invalid");
  elements.push(diagram);
  const message = '</pre><img src=x onerror="alert(1)"> & <script>alert(2)</script>';
  window.mermaid = {
    initialize() {},
    async render() { throw new Error(message); },
  };

  await render();
  expect(diagram.innerHTML).toBe(undefined);
  expect(diagram.children).toEqual([
    { tag: "pre", className: "md-mermaid-error", textContent: message },
  ]);
});
