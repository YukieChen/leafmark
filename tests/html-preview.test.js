import { expect, test } from "bun:test";
import { DICTS } from "../frontend/i18n.js";

test("tabs reserve one fixed border box even under horizontal overflow", async () => {
  const css = await Bun.file(new URL("../frontend/styles.css", import.meta.url)).text();
  const rule = css.match(/\.tab-item\s*\{([^}]*)\}/)[1];
  const declarations = Object.fromEntries(rule.split(";").filter(s => s.trim())
    .map(s => s.split(":").map(part => part.trim())));
  expect(declarations).toMatchObject({
    width: "160px", "min-width": "160px", "max-width": "160px",
    flex: "0 0 160px", "box-sizing": "border-box",
  });
  expect(css).toMatch(/\.tab-title\s*\{[^}]*text-overflow:\s*ellipsis/);
});

test("HTML frame grants only same-origin and has a localized title in every dictionary", async () => {
  const page = await Bun.file(new URL("../frontend/index.html", import.meta.url)).text();
  const frame = page.match(/<iframe\b[^>]*id="html-preview-frame"[^>]*>/)?.[0] ?? "";
  expect(frame).toMatch(/\ssandbox="allow-same-origin"/);
  expect(frame).toContain('data-i18n-title="preview.htmlFrameTitle"');
  for (const lang of ["en", "zh-TW", "zh-CN", "ja"]) {
    expect(Object.keys(DICTS[lang]).sort()).toEqual(Object.keys(DICTS.en).sort());
    expect(DICTS[lang]["preview.htmlFrameTitle"]).toBeTruthy();
  }
});
