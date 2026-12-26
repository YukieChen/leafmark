**English** | [繁體中文](./README.zh-TW.md)

# leafmark

A multi-tab Markdown editor for Windows 11 and Linux. Write with a live preview, search a folder without opening every file, and export to HTML, PDF or Word.

## Download

Choose an x64 build from [GitHub Releases](https://github.com/YukieChen/leafmark/releases). Compare its SHA-256 hash with `SHA256SUMS.txt`.

- **Windows:** Run `leafmark-*-windows-x64.exe` directly or extract `leafmark-*-windows-x64-portable.zip` and run `leafmark.exe`.
- **Linux:** Extract `leafmark-*-linux-x64.tar.gz` and run `./leafmark` inside the extracted directory.

## Writing and editing

- **Focus Mode (Zen):** Choose **View → Focus Mode** or press `F11` to hide menus, toolbars, tabs, sidebars and the status bar. Press `Esc` or `F11` to exit, or hover over the upper-right exit button and click it.
- **Undo and redo:** CodeMirror 6 keeps a separate incremental edit history for each tab. Switching tabs preserves that history.
- **Automatic pairs:** Brackets (`()`, `[]`, `{}`), double quotes (`""`) and backticks (`` ` ``) close automatically and wrap selections. Type a matching closer to skip over it, or press `Backspace` inside an empty pair to remove both characters. Quotes and backticks respect backslash escapes, and the third backtick in a code fence stays unpaired. Pairing works with multiple cursors and pauses during IME composition and in read-only tabs.
- **Lists:** `Enter` continues bullets and tasks. In ordered lists, it increments `1.` or `1)` and renumbers following siblings without changing nested items. Press `Enter` on an empty item to exit.
- **Writing aids:** The status bar counts CJK characters and Latin words and estimates reading time at 250 units per minute. **View → Spell Check** remembers your choice.
- **Source files:** Open a file with **All Files** or drop it into the window. Non-Markdown tabs hide the preview and outline. Bundled CodeMirror highlighting covers Python (`.py`), Rust (`.rs`), JavaScript (`.js`, `.mjs`, `.cjs`), JSON (`.json`), HTML (`.html`, `.htm`) and CSS (`.css`).

## Markdown preview

New tabs and `.md`, `.markdown`, `.mdown`, `.mkd` and `.mdx` files use Markdown mode. Choose editor only, split preview or preview only. In split view, scrolling can sync in either direction. Use the outline to jump to H1–H6 headings.

The preview supports tables, task lists, strikethrough, highlighted code blocks, footnotes, collapsible YAML frontmatter and GitHub-style alerts (Note, Tip, Important, Warning, Caution). Rust parses Markdown with `pulldown-cmark` and sanitizes the HTML with `ammonia`.

| Write | Offline preview |
| --- | --- |
| `$...$` or `$$...$$` | KaTeX renders inline or display math with `trust: false`. |
| A fenced block starting with ```` ```mermaid ```` | **`beautiful-mermaid`** renders Flowchart, Sequence, State, Class, ER and XY Chart diagrams using your Light, Dark, Bear or imported theme. |

For other diagram types such as Gantt, Pie, Mindmap and GitGraph, Leafmark automatically falls back to standard **Mermaid** (`securityLevel: "strict"`). All renderers work offline and load on demand, so ordinary Markdown incurs no extra startup cost.

**Images:** Save the document first, then paste or drop a PNG, JPEG, GIF or WebP image (up to 15 MiB). leafmark saves it in `assets/` beside the document and inserts a relative link. The preview loads local images through `leafmark-asset`. After **Save As** to another directory, check the status bar for a warning about relative images. The images stay in the original directory.

### Mermaid Diagram Example

Paste this block into a Markdown tab. The preview updates the flowchart as you edit, even offline.

````markdown
```mermaid
flowchart TD
  A[Push] --> B{Tests pass?}
  B -->|Yes| C[Deploy]
  B -->|No| D[Fix]
```
````

```mermaid
flowchart TD
  A[Push] --> B{Tests pass?}
  B -->|Yes| C[Deploy]
  B -->|No| D[Fix]
```

## Workspace and search

**File → Open Folder…** opens a collapsible folder sidebar. `Ctrl+E` searches open tabs and folder files by name or path. Below 760 px, the folder and outline sidebars hide automatically.

Drag tabs to reorder them. Middle-click to close one. Right-click to close other tabs or tabs to the right, copy a file path or reveal the file in the file manager. A `●` marks unsaved changes; closing the tab prompts you to save or discard them.

The search panel supports case sensitivity, whole words and regular expressions.

| Scope | How to use it |
| --- | --- |
| **Current Tab** | `Ctrl+F` searches the active tab. Replace one match or all matches. |
| **All Tabs** | `Ctrl+Shift+F` searches all open tabs. Replace one match or all matches across editable tabs. |
| **Opened Folder** | Open a folder, press `Ctrl+F`, then select **Opened Folder**. Find in Folder includes unopened files and prefers unsaved edits over disk copies. Search only, no replacement. Close the panel to cancel. Results open only within the selected folder. |

The folder scan includes `.md`, `.markdown`, `.mdown`, `.mkd`, `.mdx`, `.txt`, `.json`, `.yaml`, `.yml` and `.toml`. Folder search skips files over 2 MiB and returns up to 1,000 matches. To search other source files, open them and use **All Tabs**.

## Themes and languages

- **Settings → Theme Manager…** Choose Leafmark Light, Leafmark Dark or Bear Theme (`builtin-bear`). Import a local VS Code color theme from `.vsix`, `.json` or `.jsonc`. No network connection or Marketplace download is required.
- **Settings → Language** switches the interface immediately and saves your choice: English (`en`, default), Traditional Chinese (`zh-TW`), Simplified Chinese (`zh-CN`) or Japanese (`ja`).

## Export and print

| File menu | Output |
| --- | --- |
| **File → Export HTML…** | A standalone `.html` file with embedded CSS and supported local images inlined as Base64. |
| **File → Export PDF…** | Custom print styles and separate body and code fonts. Direct export needs a local browser such as Edge or Chrome on Windows, or Chromium or Chrome on Linux. Alternatively, press `Ctrl+P` and choose **Save as PDF** if available. |
| **File → Export DOCX…** | Rust generates `.docx` with embedded images, syntax-highlighted code, YAML frontmatter, GFM alerts and superscript footnote references with notes at the end. Ordered lists preserve starting numbers other than 1, including nested lists. |

Choose a **Mermaid export mode** in the **File** menu or the **Export Styles** dialog. Leafmark remembers your choice.

- **Rendered diagrams** (default): An ink-saving grayscale Light Theme, with inline SVG for HTML and PDF and 2× PNG for DOCX.
- **Raw Mermaid source code**: Keep the diagram code as text in all three formats.

**Math:** Exports retain math source as text. DOCX keeps inline math in the paragraph and centers standalone display math rather than creating Word equations.

## Files and recovery

- **Saving:** UTF-8 saves preserve LF or CRLF. leafmark checks for external changes, writes and syncs a temporary file in the same directory, then atomically replaces the original.
- **Over 2 MiB through 20 MiB:** Editing and saving stay available. Syntax highlighting, live preview and automatic outline updates pause. Refresh the Markdown preview manually.
- **Over 20 MiB:** A read-only viewer loads 2 MiB chunks on demand. You can navigate and copy text, but not edit, replace or save.
- **Portable data:** Preferences, themes, export styles and recovery drafts live in `leafmark-data/` beside the executable, falling back to the user configuration directory if needed. Session restore is optional. After a crash, leafmark restores backed-up drafts from `recovery/recovery.json` as unsaved tabs (20 MiB per tab, 50 MiB total).

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+N` / `Ctrl+O` / `Ctrl+W` | New tab / open files / close tab |
| `Ctrl+S` / `Ctrl+Shift+S` / `Ctrl+Alt+S` | Save / save as / save all |
| `Ctrl+E` / `Ctrl+G` | Quick Open / go to line |
| `Ctrl+Z` / `Ctrl+Y` or `Ctrl+Shift+Z` | Undo / redo |
| `Ctrl+B` / `Ctrl+I` / `` Ctrl+` `` / `Ctrl+K` | Bold / italic / inline code / insert link |
| `Ctrl+V` | Paste text or a clipboard image |
| `Enter` / `Tab` / `Shift+Tab` | Continue or exit a list / insert two spaces / outdent |
| `Ctrl+F` / `Ctrl+H` / `Ctrl+Shift+F` | Find in current tab / focus replacement field / find in all open tabs |
| `F3` / `Shift+F3` | Next / previous match |
| `F11` / `Esc` | Toggle Focus Mode / dismiss the active panel or exit Focus Mode |
| `Ctrl++` / `Ctrl+-` / `Ctrl+0` / `Ctrl+Wheel` | Zoom in / zoom out / reset / zoom with the mouse wheel |
| `Ctrl+P` | Print |

## Build from source

Tauri v2 packages the HTML, CSS and JavaScript in `frontend/` directly. No Node.js build step is required. Use stable Rust.

**Windows:** Use the MSVC toolchain and WebView2 Runtime.

**Linux (Ubuntu/Debian):** Install the build dependencies:

```bash
sudo apt-get update
sudo apt-get install -y libwebkit2gtk-4.1-dev build-essential curl wget file \
  libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev pkg-config
```

**Both platforms:** From the repository root, run:

```sh
cd src-tauri
cargo check
cargo test
cargo build --release
```

Output: `src-tauri/target/release/leafmark.exe` (Windows) or `src-tauri/target/release/leafmark` (Linux).

## License

[MIT](LICENSE) · [Third-party licenses](THIRD_PARTY_LICENSES.md)
