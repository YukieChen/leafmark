import { expect, test } from "bun:test";
import {
  prepareMermaidExportAssets,
  rasterizeSvgToPngBase64,
} from "../frontend/modules/export-mermaid.js";

const blocks = ["first", "bad", "last"];

test("source mode, empty blocks and raw Markdown skip rendering", async () => {
  let calls = 0;
  const renderDiagram = () => { calls++; return "<svg/>"; };
  expect(await prepareMermaidExportAssets(blocks, { mode: "source", renderDiagram })).toBeNull();
  for (const input of [[], null, "~~~mermaid\nfirst\n~~~"]) {
    expect(await prepareMermaidExportAssets(input, { renderDiagram })).toBeNull();
  }
  expect(calls).toBe(0);
});

for (const format of ["html", "pdf"]) {
  test(`${format} keeps SVG slots aligned after a rejected render`, async () => {
    const options = [];
    const assets = await prepareMermaidExportAssets(blocks, {
      format,
      grayscale: format === "pdf",
      async renderDiagram(source, opts) {
        options.push(opts);
        if (source === "bad") throw new Error("invalid diagram");
        return `<svg>${source}</svg>`;
      },
    });
    expect(assets).toEqual(["<svg>first</svg>", null, "<svg>last</svg>"]);
    expect(options[0]).toEqual({
      isDark: false,
      themeColors: {
        bg: "#ffffff", fg: "#1f2328", border: "#d0d7de", surface: "#f6f8fa",
        accent: format === "pdf" ? "#4b5563" : "#2563eb",
      },
    });
  });
}

test("DOCX preserves siblings when PNG conversion fails", async () => {
  const assets = await prepareMermaidExportAssets(blocks, {
    format: "docx",
    renderDiagram: source => `<svg>${source}</svg>`,
    async rasterize(svg) {
      if (svg === "<svg>bad</svg>") throw new Error("canvas unavailable");
      return btoa(svg);
    },
  });
  expect(assets).toEqual([btoa("<svg>first</svg>"), null, btoa("<svg>last</svg>")]);
  expect(await rasterizeSvgToPngBase64("<svg/>")).toBeNull();
});
