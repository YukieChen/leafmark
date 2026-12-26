# leafmark

**Lightweight cross-platform multi-tab Markdown editor.**

輕量、跨平台（Windows 11 / Linux）的多頁籤 Markdown 編輯器，使用 Rust + Tauri v2 與離線 CodeMirror 6，Windows 單檔執行檔約 5.5 MB，前端零 `node_modules`。

## 核心特色

- **多頁籤與跨檔搜尋取代**：支援多檔編輯、拖放開檔、同路徑防重複開啟、未存變更（`●`）關閉確認，以及跨所有已開啟頁籤的大小寫、全字匹配、正規表示式搜尋與取代。
- **即時安全預覽**：以 `pulldown-cmark` 渲染 GFM（表格、任務清單、刪除線），並透過 `ammonia` 嚴格過濾 HTML／XSS（阻斷 `<script>`、`on*` 事件與 `javascript:` URL）。
- **離線 CodeMirror 6 編輯器**：單檔離線打包，支援自動折行第 2 行懸掛縮排 4 空白、固定 `1.` 有序清單延續。
- **主題與語法高亮**：支援匯入 VS Code Marketplace `.vsix` / JSON 主題（例如 Bear Theme）並套用對應語法高亮配色。
- **PDF 匯出與列印隔離**：內建多組可自訂 JSON PDF 匯出樣式，列印時與編輯器／視窗主題隔離，確保輸出一致。
- **原子存檔**：UTF-8、保留原檔 LF / CRLF 換行符，寫入同目錄暫存檔並 `sync_all()` 後原子替換。
- **綠色可攜模式**：所有設定與主題預設存放於執行檔同目錄的 `leafmark-data/`，可隨身帶著走。
- **記憶視窗狀態**：記住視窗位置與大小，並包含多螢幕座標邊界防護。

## 大檔保護與唯讀模式

為避免開啟大型 Markdown 或 log 檔時造成介面卡頓或記憶體暴增，leafmark 內建兩段式保護機制：

- **2 MB ～ 20 MB（大檔編輯模式）**：可正常編輯與存檔，並保留自動折行；系統會自動暫停即時預覽、語法高亮與自動大綱（可手動點選「手動更新預覽」單次渲染）。單一頁籤 Undo 歷史除 100 步上限外，另設 **50 MB 總記憶體上限**（至少保留最近 1 步 Undo）。
- **超過 20 MB（唯讀分段檢視）**：不將整份檔案讀入記憶體，改以 **每段 2 MB** 的方式分段載入檢視；支援翻頁、頁碼跳轉、選取複製與自動折行，**不允許編輯、取代、存檔或另存新檔**，防止誤改大型檔案。

## 下載與安裝（綠色免安裝）

請前往 [GitHub Releases](https://github.com/YukieChen/leafmark/releases) 下載對應平台版本：

- **Windows（x64）**：
  - `leafmark-*-windows-x64.exe`：單檔直接執行
  - `leafmark-*-windows-x64-portable.zip`：解壓後內含 `leafmark.exe`、`LICENSE`、`THIRD_PARTY_LICENSES.md` 與 `README.md`
- **Linux（x64）**：
  - `leafmark-*-linux-x64.tar.gz`：解壓後執行 `leafmark`
- **雜湊驗證**：各 Release 皆附帶 `SHA256SUMS.txt`，下載後可用 `sha256sum -c SHA256SUMS.txt` 或 PowerShell `Get-FileHash` 驗證完整性。

> **Windows SmartScreen 提示**：本專案為免費開源軟體，尚未購置商用程式碼簽章憑證。Windows 首次執行時可能跳出 SmartScreen 警告，請確認檔案雜湊無誤後，點選「其他資訊」→「仍要執行」。

## 綠色軟體目錄結構

執行時預設在執行檔所在目錄建立並使用 `leafmark-data/`：

```text
leafmark-data/
├── preferences.json        # 視窗位置／大小與一般偏好設定
├── themes/
│   └── themes.json         # 已安裝主題與目前啟用主題
├── export-styles/
│   └── *.json              # 自訂 PDF 匯出樣式定義
└── export-state.json       # 匯出樣式選擇與狀態
```

若執行檔位於唯讀目錄（例如受權限限制的系統資料夾），程式會自動 fallback 至作業系統使用者設定目錄（Windows 為 `%APPDATA%\leafmark`、Linux 為 `~/.config/leafmark`），確保功能正常運作。

## 常用快捷鍵

| 快捷鍵 | 功能 |
| :--- | :--- |
| `Ctrl+N` | 新增頁籤 |
| `Ctrl+O` | 開啟檔案 |
| `Ctrl+S` | 儲存目前頁籤 |
| `Ctrl+Shift+S` | 另存新檔 |
| `Ctrl+Alt+S` | 全部存檔 |
| `Ctrl+W` | 關閉目前頁籤 |
| `Ctrl+F` | 目前頁籤搜尋與取代 |
| `Ctrl+Shift+F` | 跨所有已開啟頁籤搜尋與取代 |
| `Ctrl+Z` / `Ctrl+Y` / `Ctrl+Shift+Z` | 復原 / 重做 |
| `Ctrl+P` | 列印（PDF 匯出與樣式設定則由工具列「匯出 PDF」開啟） |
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
