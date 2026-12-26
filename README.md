**English** | [繁體中文](./README.zh-TW.md)

# leafmark

**Lightweight cross-platform multi-tab Markdown editor.**

Built with Rust, Tauri v2, and offline CodeMirror 6 for Windows 11 and Linux. The single Windows binary is roughly 5.5 MB with zero `node_modules` in the frontend.

## Key Features

- **Desktop Menu Bar & Toggleable Compact Toolbar**: Classic desktop menu bar (`File` / `Edit` / `View` / `Settings`) paired with a single-row toolbar that can be hidden via `View → Show Toolbar` or Display Settings for distraction-free writing.
- **4-Locale Live i18n**: Defaults to **English (`en`)** with built-in **English**, **繁體中文 (`zh-TW`)**, **简体中文 (`zh-CN`)**, and **日本語 (`ja`)**. Switch live from `Settings → Language` or Display Settings; persisted in `preferences.json`.
- **Multi-Tab Workspace**: Open multiple files, drag and drop to open, deduplicate by canonical path, dirty indicator (`●`) with close confirmation, and middle-click tab closing.
- **Collapsible Outline (TOC)**: Toggle the H1–H6 heading tree from the toolbar or `View → Outline`, jump directly to sections, and highlight the current heading while skipping `#` comments inside code fences.
- **Floating Search & Replace**: Draggable dialog supporting current-tab and cross-tab search/replace, case sensitivity, whole word, and regular expressions (`Ctrl+F` / `Ctrl+H` / `Ctrl+Shift+F` / `F3` / `Shift+F3` / `Esc`).
- **Safe Live Preview & Sync Scroll**: Renders GFM (tables, task lists, strikethrough) via `pulldown-cmark` and sanitizes output strictly with `ammonia` (blocking `<script>`, `on*` handlers, and `javascript:` URLs). Bidirectional line-number anchored synchronized scrolling is enabled by default and can be toggled in the View menu or Display Settings.
- **Image Paste (`Ctrl+V`) & Drop**: Validates images by magic bytes (PNG / JPEG / GIF / WebP, max 15 MB, rejects SVG and unknown formats), saves them under `./assets/`, and inserts relative Markdown links.
- **Offline CodeMirror 6 & Formatting Shortcuts**: Bundled locally with 4-space hanging indent on wrapped lines, `1.` ordered list continuation, and `Ctrl+B` / `Ctrl+I` / ``Ctrl+` `` / `Ctrl+K` formatting shortcuts.
- **Built-in & Local VS Code Themes**: Includes Leafmark Light, Leafmark Dark, and built-in Bear Theme, plus local `.vsix` / `.json` theme import with matching syntax highlighting colors.
- **Native PDF, Word (`.docx`) & Single-File HTML Export**: Customizable JSON export styles shared across PDF, printing (isolated from editor/app theme), pure-Rust Microsoft Word `.docx` generation with syntax highlighting and embedded images, and standalone single-file `.html` export with embedded CSS and base64-inlined images.
- **Desktop Integration & Atomic Saves**: Single-instance CLI file opening, external modification/deletion detection with save-conflict protection, recent files history (15 entries), optional session restore, and UTF-8 atomic writes preserving LF / CRLF line endings via temp file + `sync_all()` + atomic rename.
- **Crash Recovery**: Unsaved dirty drafts are debounced and atomically backed up to `leafmark-data/recovery/recovery.json` (20 MB per-tab / 50 MB total cap, non-blocking background I/O). On restart after an unexpected exit, drafts are restored as dirty tabs and the file is cleared once all tabs are saved or the app closes cleanly.
- **Large-File Protection**:
  - **2 MB – 20 MB (Large-File Edit Mode)**: Stays editable with word wrap while pausing live preview, syntax highlighting, and auto-outline (manual preview refresh available). Undo/Redo uses CodeMirror 6's native per-tab incremental history.
  - **> 20 MB (Read-Only Chunked Viewer)**: Loads 2 MB chunks on demand with pagination, jump-to-chunk, selection/copy, and word wrap—preventing edits, saves, or memory spikes.
- **Portable Mode & Window Memory**: Stores all data under `leafmark-data/` next to the executable (falling back to OS config dirs if read-only) and remembers window size/position with multi-monitor bounds protection.

## Download & Installation

Download prebuilt binaries from [GitHub Releases](https://github.com/YukieChen/leafmark/releases):

- **Windows (x64)**:
  - `leafmark-*-windows-x64.exe` — standalone executable
  - `leafmark-*-windows-x64-portable.zip` — archive with `leafmark.exe`, `LICENSE`, `THIRD_PARTY_LICENSES.md`, `README.md`, and `README.zh-TW.md`
- **Linux (x64)**:
  - `leafmark-*-linux-x64.tar.gz` — extract and run `leafmark`
- **Checksum Verification**: Every release includes `SHA256SUMS.txt`. Verify with `sha256sum -c SHA256SUMS.txt` or PowerShell `Get-FileHash`.

> **Windows SmartScreen Note**: leafmark is free open-source software without a commercial code-signing certificate. If Windows SmartScreen warns on first launch, verify the SHA-256 checksum, then choose **More info → Run anyway**.

## Portable Data Directory Structure

By default, leafmark creates and uses `leafmark-data/` alongside the executable:

```text
leafmark-data/
├── preferences.json        # Window geometry, preferences, recent files, and session state
├── themes/
│   └── themes.json         # Installed themes and active theme selection
├── export-styles/
│   └── *.json              # Custom PDF / DOCX export style profiles
├── export-state.json       # Active export style selection and state
└── recovery/
    └── recovery.json       # Crash-recovery draft backup (auto-cleared on clean exit or all-clean save)
```

If the executable resides in a read-only directory, leafmark automatically falls back to the OS user config directory (`%APPDATA%\leafmark` on Windows, `~/.config/leafmark` on Linux).

## Keyboard Shortcuts

| Shortcut / Action | Description |
| :--- | :--- |
| `Ctrl+N` | New tab |
| `Ctrl+O` | Open file(s) |
| `Ctrl+S` | Save current tab |
| `Ctrl+Shift+S` | Save as |
| `Ctrl+Alt+S` | Save all tabs |
| `Ctrl+W` | Close current tab |
| Middle-click tab | Close tab |
| `Ctrl+B` / `Ctrl+I` / ``Ctrl+` `` / `Ctrl+K` | Bold / Italic / Inline Code / Insert Link |
| `Ctrl+F` | Find (current tab) |
| `Ctrl+H` | Find and replace (focus replace field) |
| `Ctrl+Shift+F` | Find across all open tabs |
| `F3` / `Shift+F3` | Next / previous search match |
| `Esc` | Close floating search dialog, modal, or submenu |
| `Ctrl+G` (or click `Ln X, Col Y`) | Go to line |
| Click `LF` / `CRLF` in status bar | Toggle line ending for current tab |
| `Ctrl+V` (clipboard image) | Save image to `./assets/` and insert Markdown link |
| `Ctrl+Z` / `Ctrl+Y` / `Ctrl+Shift+Z` | Undo / Redo |
| `Ctrl+P` | Print (PDF / DOCX / HTML export available via `File → Export PDF… / Export DOCX… / Export HTML…`) |
| `Ctrl++` / `Ctrl+-` / `Ctrl+0` / `Ctrl+Wheel` | Zoom in / Zoom out / Reset zoom |
| `Enter` | Continue list (press again on empty item to exit) |
| `Tab` / `Shift+Tab` | Indent / Outdent |

## Build from Source

### Windows (x64)

Requirements:
- Rust stable (MSVC toolchain)
- WebView2 Runtime (built into Windows 11; install Evergreen Runtime on Windows 10)

```powershell
cd src-tauri
cargo test
cargo build --release
```

Binary output: `src-tauri/target/release/leafmark.exe`.

### Linux (Ubuntu / Debian)

Install system dependencies:

```bash
sudo apt-get update
sudo apt-get install -y \
  libwebkit2gtk-4.1-dev \
  build-essential \
  curl \
  wget \
  file \
  libxdo-dev \
  libssl-dev \
  libayatana-appindicator3-dev \
  librsvg2-dev \
  pkg-config
```

Test and build:

```bash
cd src-tauri
cargo test
cargo build --release
```

Binary output: `src-tauri/target/release/leafmark`.

## License

Released under the [MIT License](LICENSE). See [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) for third-party dependency licenses.
