import { expect, test } from "bun:test";
import { didChangeDirectory, hasRelativeLocalImage } from "../frontend/modules/save-as-hint.js";

test("renames and untitled saves do not change directories", () => {
  for (const path of [null, undefined, ""]) {
    expect(didChangeDirectory(path, "/notes/a.md")).toBe(false);
    expect(didChangeDirectory("/notes/a.md", path)).toBe(false);
  }
  expect(didChangeDirectory("/notes/a.md", "/notes/b.md")).toBe(false);
  expect(didChangeDirectory("/notes/a.md", "/Notes/a.md")).toBe(true);
  expect(didChangeDirectory("/notes/a.md", "/other/a.md")).toBe(true);
  expect(didChangeDirectory("/notes\\sub/a.md", "/notes/sub/a.md")).toBe(true);
});

test("Windows drive and UNC paths ignore case, separators and extended prefixes", () => {
  expect(didChangeDirectory("\\\\?\\C:\\Notes\\a.md", "c:/notes/b.md")).toBe(false);
  expect(didChangeDirectory("\\\\?\\UNC\\Host\\Share\\a.md", "\\\\host\\share\\b.md")).toBe(false);
  expect(didChangeDirectory("C:\\Notes\\a.md", "C:\\Other\\a.md")).toBe(true);
});

test("relative images include Markdown destinations and HTML src attributes", () => {
  for (const image of [
    "![alt](assets/a.png)", "![](./img.jpg)", '![](<../my photo.jpg> "title")',
    '<img src="pic.png">', "<IMG alt='x'\n SRC = '../pic.png'>",
  ]) {
    expect(hasRelativeLocalImage(`![](https://example.org/x) ${image}`)).toBe(true);
  }
});

test("full, collapsed and shortcut images resolve relative definitions", () => {
  expect(hasRelativeLocalImage("![Logo][logo]\n\n[logo]: assets/logo.png")).toBe(true);
  expect(hasRelativeLocalImage("![logo][]\n\n[LOGO]: ./images/logo.png")).toBe(true);
  expect(hasRelativeLocalImage("[my logo]: <assets/my logo.png>\n\n![ My   Logo ]")).toBe(true);
  expect(hasRelativeLocalImage("![External][ext]\n\n[ext]: https://example.com/logo.png")).toBe(false);
});

test("the first definition wins and explicit targets never fall back to alt text", () => {
  const defs = "\n\n[logo]: local.png\n[ext]: https://example.com/logo.png\n[EXT]: local.png";
  for (const image of ["![ext]", "![logo][ext]", "![logo][missing]", "![logo](/root.png)"]) {
    expect(hasRelativeLocalImage(image + defs)).toBe(false);
  }
});

test("fenced definitions and quoted image examples are ignored", () => {
  expect(hasRelativeLocalImage("![logo]\n\n~~~\n[logo]: local.png\n~~~")).toBe(false);
  const quoted = "> > ```md\n> > ![logo]\n> > ```\n\n[logo]: local.png";
  expect(hasRelativeLocalImage(quoted)).toBe(false);
  expect(hasRelativeLocalImage(quoted + "\n\n![logo]")).toBe(true);
});

test("empty, external and rooted targets do not need copying", () => {
  for (const target of [
    "", "http://host/x", "HTTPS://host/x", "data:image/png;base64,x", "mailto:x",
    "leafmark-asset://x", "#x", "/x", "//host/x", "\\\\host\\x", "C:/x", "d:\\x",
  ]) {
    expect(hasRelativeLocalImage(`![](${target})`)).toBe(false);
    expect(hasRelativeLocalImage(`<img src="${target}">`)).toBe(false);
  }
  expect(hasRelativeLocalImage('[link](x) <img data-src="lazy.png">')).toBe(false);
});

test("only a matching fence closes a code block", () => {
  const code = '````md\n![](x)\n```\n<img src="x">\n````\n~~~\n![](y)\n';
  expect(hasRelativeLocalImage(code)).toBe(false);
  expect(hasRelativeLocalImage(code + "~~~\n![](z)")).toBe(true);
});
