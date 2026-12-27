import { renderMermaidDiagram } from "./preview-enhance.js";

export async function prepareDiagramSnapshot({ revision, blocks }, options) {
  if (!Number.isSafeInteger(revision) || !Array.isArray(blocks)) {
    throw new Error("STALE_EXPORT_REVISION");
  }
  const assets = await prepareMermaidExportAssets(blocks, options);
  const field = options.format === "docx" ? "mermaidPngs" : "mermaidSvgs";
  return { expectedRevision: revision, [field]: assets };
}

export async function prepareMermaidExportAssets(blocks, {
  mode = "rendered",
  format = "html",
  grayscale = false,
  renderDiagram = renderMermaidDiagram,
  rasterize = rasterizeSvgToPngBase64,
} = {}) {
  if (!Array.isArray(blocks) || blocks.length === 0 || mode !== "rendered") return null;

  const themeColors = {
    bg: "#ffffff",
    fg: "#1f2328",
    accent: grayscale ? "#4b5563" : "#2563eb",
    border: "#d0d7de",
    surface: "#f6f8fa",
  };
  const assets = [];
  // Bound canvas memory and keep one positional slot per fence, even on failure.
  for (const source of blocks) {
    try {
      const svg = await renderDiagram(source, { isDark: false, themeColors });
      const asset = svg && format === "docx" ? await rasterize(svg) : svg;
      assets.push(asset || null);
    } catch {
      assets.push(null);
    }
  }
  return assets;
}

export async function rasterizeSvgToPngBase64(svgString, { scale = 2 } = {}) {
  try {
    const svg = new DOMParser().parseFromString(svgString, "image/svg+xml").documentElement;
    if (svg.localName !== "svg" || !Number.isFinite(scale) || scale <= 0) return null;
    const box = svg.getAttribute("viewBox")?.trim().split(/[\s,]+/).map(Number);
    const dimension = (name, fallback) => {
      const value = svg.getAttribute(name)?.trim();
      const size = parseFloat(value);
      return Number.isFinite(size) && size > 0 && !value.endsWith("%") ? size : fallback;
    };
    const hasBox = box?.length === 4 && box.every(Number.isFinite) && box[2] > 0 && box[3] > 0;
    const width = hasBox ? box[2] : dimension("width", 800);
    const height = hasBox ? box[3] : dimension("height", 450);
    const factor = Math.min(scale, 4096 / Math.max(width, height));
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(width * factor));
    canvas.height = Math.max(1, Math.round(height * factor));
    const ctx = canvas.getContext("2d");
    if (!ctx) return null;

    // Give responsive SVGs a concrete viewport before decoding them as images.
    if (!hasBox) svg.setAttribute("viewBox", `0 0 ${width} ${height}`);
    svg.setAttribute("width", String(canvas.width));
    svg.setAttribute("height", String(canvas.height));
    const image = new Image();
    image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg.outerHTML)}`;
    await image.decode();
    ctx.fillStyle = "#ffffff";
    ctx.fillRect(0, 0, canvas.width, canvas.height);
    ctx.drawImage(image, 0, 0, canvas.width, canvas.height);
    const png = canvas.toDataURL("image/png");
    const prefix = "data:image/png;base64,";
    return png.startsWith(prefix) ? png.slice(prefix.length) || null : null;
  } catch {
    // Missing canvas support, invalid SVG, or a blocked image: retain the source.
    return null;
  }
}
