[English](./README.md) | **繁體中文**

# leafmark

**Lightweight cross-platform multi-tab Markdown editor.**

輕量、跨平台（Windows 11 / Linux）的多頁籤 Markdown 編輯器，使用 Rust + Tauri v2 與離線 CodeMirror 6，Windows 單檔執行檔約 5.5 MB，前端零 `node_modules`。

## 核心特色

- **頂部選單列與可開關精簡工具列**：提供經典桌面選單列（`檔案（File）` / `編輯（Edit）` / `檢視（View）` / `設定（Settings）`）與單行精簡工具列，並可透過 `檢視（View）→ 顯示工具列` 或顯示設定隱藏／顯示工具列以最大化編輯空間。
- **四語系即時切換（i18n）**：預設使用 **English (`en`)**，內建 **English**、**繁體中文 (`zh-TW`)**、**简体中文 (`zh-CN`)**、**日本語 (`ja`)** 四語字典；可透過 `設定（Settings）→ 語言（Language）` 或顯示設定（Display Settings）即時切換並持久化至 `preferences.json`。
- **多頁籤管理**：支援多檔編輯、拖放開檔、同路徑防重複開啟、未存變更（`●`）關閉確認與滑鼠中鍵關閉頁籤。
- **可收合 Markdown 大綱目錄（Outline / TOC）**：點選工具列右側「大綱」按鈕（或頂部選單列「檢視（View）→ 大綱」）即可在左側展開／收合 H1–H6 標題樹，點擊跳轉並同步高亮目前章節（自動跳過程式碼區塊內的 `#` 註解，開關狀態會持久化）。
- **獨立可拖曳搜尋與取代浮動對話框**：支援單頁籤與跨全部已開啟頁籤搜尋／取代、區分大小寫、全字匹配與正規表達式（`Ctrl+F`／`Ctrl+H`／`Ctrl+Shift+F`／`F3`／`Shift+F3`／`Esc`）。
- **即時安全預覽與同步捲動**：以 `pulldown-cmark` 渲染 GFM（表格、任務清單、刪除線），並透過 `ammonia` 嚴格過濾 HTML／XSS（阻斷 `<script>`、`on*` 事件與 `javascript:` URL）。支援雙向行號錨點精準同步捲動（預設開啟，可於頂部選單列「檢視（View）→ 同步捲動」或顯示設定切換並持久化）。
- **圖片截圖貼上（`Ctrl+V`）與拖放插入**：自動以 magic bytes 驗證格式（PNG / JPEG / GIF / WebP，拒絕 SVG 與未知格式，單張上限 15 MB），存至 `./assets/` 並插入相對路徑 `![](assets/...)`（未存檔頁籤須先存檔）；預覽、列印與 PDF 匯出皆可安全渲染。
- **離線 CodeMirror 6 編輯器與 Markdown 快捷鍵**：單檔離線打包，支援自動折行第 2 行懸掛縮排 4 空白、固定 `1.` 有序清單延續，以及 `Ctrl+B`（粗體）、`Ctrl+I`（斜體）、``Ctrl+` ``（行內程式碼）、`Ctrl+K`（插入連結）快捷鍵。
- **主題與語法高亮**：內建 Leafmark Light、Leafmark Dark 與 Bear Theme，並支援本機匯入 VS Code 相容 `.vsix` / `.json` 主題與對應語法高亮配色。
- **PDF / Word（`.docx`）/ 單檔 HTML 匯出與列印隔離**：內建多組可自訂 JSON 匯出樣式；支援原生純 Rust 生成 Microsoft Word `.docx`（免安裝 Word／Pandoc，共用樣式、語法高亮與圖片內嵌）、獨立單檔 `.html`（內嵌樣式 CSS 與 Base64 圖片）以及 PDF 匯出，列印時與編輯器／視窗主題隔離，確保輸出一致。
- **桌面整合與檔案安全**：支援命令列開檔與單實例（Single Instance）、外部檔案修改／刪除偵測與存檔衝突保護（涵蓋單檔與全部存檔）、近期開啟檔案（15 筆）與可選啟動還原上次頁籤（Session Restore）。
- **異常崩潰自動草稿備份與重啟復原**：編輯未存草稿會以背景防抖方式原子寫入 `leafmark-data/recovery/recovery.json`（單頁籤上限 20 MB、總上限 50 MB，不阻塞 UI）；若程式異常關閉或斷電，下次啟動自動還原為未存草稿並提示筆數，正常存檔或正常關閉後自動清除。
- **原子存檔**：UTF-8、保留原檔 LF / CRLF 換行符，寫入同目錄暫存檔並 `sync_all()` 後原子替換。
- **綠色可攜模式**：所有設定與主題預設存放於執行檔同目錄的 `leafmark-data/`，可隨身帶著走。
- **記憶視窗狀態**：記住視窗位置與大小，並包含多螢幕座標邊界防護。

## 大檔保護與唯讀模式

為避免開啟大型 Markdown 或 log 檔時造成介面卡頓或記憶體暴增，leafmark 內建兩段式保護機制：

- **2 MB ～ 20 MB（大檔編輯模式）**：可正常編輯與存檔，並保留自動折行；系統會自動暫停即時預覽、語法高亮與自動大綱（可手動點選「手動更新預覽」單次渲染）。Undo/Redo 採用 CodeMirror 6 原生各頁籤獨立的增量歷史。
- **超過 20 MB（唯讀分段檢視）**：不將整份檔案讀入記憶體，改以 **每段 2 MB** 的方式分段載入檢視；支援翻頁、頁碼跳轉、選取複製與自動折行，**不允許編輯、取代、存檔或另存新檔**，防止誤改大型檔案。

## 下載與安裝（綠色免安裝）

請前往 [GitHub Releases](https://github.com/YukieChen/leafmark/releases) 下載對應平台版本：

- **Windows（x64）**：
  - `leafmark-*-windows-x64.exe`：單檔直接執行
  - `leafmark-*-windows-x64-portable.zip`：解壓後內含 `leafmark.exe`、`LICENSE`、`THIRD_PARTY_LICENSES.md`、`README.md` 與 `README.zh-TW.md`
- **Linux（x64）**：
  - `leafmark-*-linux-x64.tar.gz`：解壓後執行 `leafmark`
- **雜湊驗證**：各 Release 皆附帶 `SHA256SUMS.txt`，下載後可用 `sha256sum -c SHA256SUMS.txt` 或 PowerShell `Get-FileHash` 驗證完整性。

> **Windows SmartScreen 提示**：本專案為免費開源軟體，尚未購置商用程式碼簽章憑證。Windows 首次執行時可能跳出 SmartScreen 警告，請確認檔案雜湊無誤後，點選「其他資訊」→「仍要執行」。

## 綠色軟體目錄結構

執行時預設在執行檔所在目錄建立並使用 `leafmark-data/`：

```text
leafmark-data/
├── preferences.json        # 視窗位置／大小、偏好設定、近期檔案與上次頁籤狀態
├── themes/
│   └── themes.json         # 已安裝主題與目前啟用主題
├── export-styles/
│   └── *.json              # 自訂 PDF / DOCX 匯出樣式定義
├── export-state.json       # 匯出樣式選擇與狀態
└── recovery/
    └── recovery.json       # 異常崩潰自動草稿備份（全部存檔或正常關閉時自動清除）
```

若執行檔位於唯讀目錄（例如受權限限制的系統資料夾），程式會自動 fallback 至作業系統使用者設定目錄（Windows 為 `%APPDATA%\leafmark`、Linux 為 `~/.config/leafmark`），確保功能正常運作。

## 常用快捷鍵與操作

| 快捷鍵 / 操作 | 功能 |
| :--- | :--- |
| `Ctrl+N` | 新增頁籤 |
| `Ctrl+O` | 開啟檔案 |
| `Ctrl+S` | 儲存目前頁籤 |
| `Ctrl+Shift+S` | 另存新檔 |
| `Ctrl+Alt+S` | 全部存檔 |
| `Ctrl+W` | 關閉目前頁籤 |
| 頁籤列按滑鼠中鍵 | 關閉頁籤 |
| `Ctrl+B` / `Ctrl+I` / ``Ctrl+` `` / `Ctrl+K` | 粗體 / 斜體 / 行內程式碼 / 插入連結 |
| `Ctrl+F` | 開啟浮動搜尋對話框（目前頁籤） |
| `Ctrl+H` | 開啟浮動搜尋對話框並聚焦取代欄 |
| `Ctrl+Shift+F` | 開啟浮動搜尋對話框（跨所有已開啟頁籤） |
| `F3` / `Shift+F3` | 跳至下一筆 / 上一筆搜尋結果 |
| `Esc` | 關閉浮動搜尋對話框／彈窗／近期檔案選單 |
| `Ctrl+G`（或點擊狀態列 `Ln X, Col Y`） | 跳至指定行號 |
| 點擊狀態列 `LF` / `CRLF` | 切換目前頁籤換行符 |
| `Ctrl+V`（剪貼簿含圖片） | 存至 `./assets/` 並插入 Markdown 圖片語法 |
| `Ctrl+Z` / `Ctrl+Y` / `Ctrl+Shift+Z` | 復原 / 重做 |
| `Ctrl+P` | 列印（PDF / DOCX / HTML 匯出與樣式設定則由頂部選單列「檔案（File）→ 匯出 PDF… / 匯出 DOCX… / 匯出 HTML…」開啟） |
| `Ctrl++` / `Ctrl+-` / `Ctrl+0` / `Ctrl+滾輪` | 放大 / 縮小 / 重設縮放 |
| `Enter` | 延續清單（空白項目再按一次取消） |
| `Tab` / `Shift+Tab` | 縮排 / 反縮排 |

## 從原始碼建置

### Windows（x64）

需求：
- Rust stable（MSVC toolchain）
- Windows 11 內建 WebView2（Windows 10 請安裝 Evergreen Runtime）

```powershell
cd src-tauri
cargo test
cargo build --release
```

建置產物位於 `src-tauri/target/release/leafmark.exe`。

### Linux（Ubuntu / Debian）

安裝系統相依套件：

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

編譯與測試：

```bash
cd src-tauri
cargo test
cargo build --release
```

建置產物位於 `src-tauri/target/release/leafmark`。

## 授權條款

本專案採用 [MIT License](LICENSE)。第三方相依元件授權詳見 [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md)。
