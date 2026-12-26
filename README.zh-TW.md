[English](README.md) | **繁體中文**

# leafmark

leafmark 是一款適用於 Windows 11 和 Linux 的多頁籤 Markdown 編輯器。你可以一邊寫作一邊預覽，不必逐一開檔就能搜尋整個資料夾，還能將文件匯出為 HTML、PDF 或 Word。

## 下載

從 [GitHub Releases](https://github.com/YukieChen/leafmark/releases) 下載對應平台的 x64 版本，並比對下載檔案的 SHA-256 雜湊值是否與 `SHA256SUMS.txt` 中的紀錄一致。

- **Windows**：直接執行 `leafmark-*-windows-x64.exe`，或將 `leafmark-*-windows-x64-portable.zip` 解壓縮後執行 `leafmark.exe`。
- **Linux**：解壓縮 `leafmark-*-linux-x64.tar.gz`，進入解壓縮後的目錄執行 `./leafmark`。

## 寫作與編輯

- **專注模式（Zen）**：選擇「**檢視 → 專注模式**」或按 `F11`，即可隱藏選單、工具列、頁籤、側欄和狀態列。按 `Esc` 或 `F11` 即可退出，也可以將滑鼠指標移到右上角，按一下出現的退出按鈕。
- **復原與重做**：CodeMirror 6 會為每個頁籤分別記錄每次編輯的差異，切換頁籤後仍會保留編輯紀錄。
- **自動配對**：輸入括號（`()`、`[]`、`{}`）、雙引號（`""`）或反引號（`` ` ``）時，編輯器會自動補上另一半。若已選取文字，則會用成對符號將文字括起來。輸入與游標右側相同的結尾符號可直接跳過它。若成對符號之間沒有內容，在兩者之間按 `Backspace` 即可一併刪除。雙引號和反引號可用反斜線跳脫，程式碼區塊開頭的第三個反引號不會自動配對。自動配對支援多游標，使用輸入法組字時或在唯讀頁籤中則會暫停。
- **清單**：按 `Enter` 可接續項目符號清單或任務清單。在編號清單中，編輯器會依 `1.` 或 `1)` 的格式遞增編號，並重新編排後續同層項目的編號，不影響巢狀項目。在空白項目上按 `Enter` 即可結束清單。
- **寫作輔助**：狀態列會統計中日韓文字的字數和拉丁字母拼寫的單字數，並以每分鐘 250 字或詞估算閱讀時間。「**檢視 → 拼字檢查**」會記住你的設定。
- **原始碼檔案**：開檔時選擇「**所有檔案**」，或將檔案拖入視窗。非 Markdown 頁籤會隱藏預覽和大綱。內建的 CodeMirror 提供下列語言的語法醒目提示：Python（`.py`）、Rust（`.rs`）、JavaScript（`.js`、`.mjs`、`.cjs`）、JSON（`.json`）、HTML（`.html`、`.htm`）和 CSS（`.css`）。

## Markdown 預覽

新頁籤和副檔名為 `.md`、`.markdown`、`.mdown`、`.mkd` 或 `.mdx` 的檔案都使用 Markdown 模式。你可以只顯示編輯區、並排顯示編輯區與預覽，或只顯示預覽。並排顯示時，兩側可雙向同步捲動。點選大綱中的標題即可跳至對應的 H1–H6 標題。

預覽支援表格、任務清單、刪除線、程式碼區塊語法醒目提示、註腳、可收合的 YAML 檔頭（frontmatter）和 GitHub 風格的提示區塊（Note、Tip、Important、Warning、Caution）。Rust 後端使用 `pulldown-cmark` 解析 Markdown，再以 `ammonia` 淨化 HTML。

| 寫法 | 離線預覽 |
| --- | --- |
| `$...$` 或 `$$...$$` | KaTeX 以 `trust: false` 分別呈現行內或獨立成行的數學公式。 |
| 以 ```` ```mermaid ```` 開頭的程式碼區塊 | **`beautiful-mermaid`** 依照目前的 Light、Dark、Bear 或匯入的主題配色，繪製流程圖、循序圖、狀態圖、類別圖、實體關聯圖（ER）和 XY 圖。 |

其他圖表類型（如 Gantt、Pie、Mindmap 和 GitGraph）會自動改用標準版 **Mermaid**（`securityLevel: "strict"`）。所有繪圖與公式工具皆可離線使用，僅在需要時載入，不會增加一般 Markdown 文件的啟動負擔。

**圖片**：請先儲存文件，再貼上或拖入 PNG、JPEG、GIF 或 WebP 圖片（每張上限 15 MiB）。leafmark 會將圖片存入文件所在目錄下的 `assets/`，並插入相對路徑連結。預覽透過 `leafmark-asset` 載入本機圖片。若使用「**另存新檔**」將文件存到其他目錄，請留意狀態列中關於圖片相對路徑的警告。圖片仍留在原目錄。

### Mermaid 圖表範例

將以下程式碼區塊貼到 Markdown 頁籤中。即使離線，預覽區的流程圖也會隨著編輯即時更新。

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

## 工作區與搜尋

選擇「**檔案 → 開啟資料夾…**」即可開啟可收合的資料夾側欄。按 `Ctrl+E` 可依檔名或路徑搜尋已開啟的頁籤和資料夾內的檔案。視窗寬度小於 760 px 時，資料夾和大綱側欄會自動隱藏。

拖曳頁籤可調整順序，按滑鼠中鍵可關閉頁籤。按右鍵可關閉其他頁籤或右側的頁籤、複製檔案路徑，或在檔案管理員中顯示檔案。`●` 表示有尚未儲存的變更，關閉頁籤時會詢問你要儲存還是捨棄變更。

搜尋面板支援區分大小寫、全字匹配和正規表示式。

| 搜尋範圍 | 使用方式 |
| --- | --- |
| **目前頁籤** | 按 `Ctrl+F` 搜尋目前頁籤。可取代單筆或全部相符的內容。 |
| **全部頁籤** | 按 `Ctrl+Shift+F` 搜尋所有已開啟的頁籤。你可以取代單筆，或一次取代所有可編輯頁籤中的相符內容。 |
| **已開啟的資料夾** | 開啟資料夾後，按 `Ctrl+F`，再選擇「**已開啟的資料夾**」。搜尋範圍包含尚未開啟的檔案。若有未儲存的變更，會優先搜尋編輯中的內容，而非磁碟上的版本。此範圍只能搜尋，不能取代。關閉面板即可取消搜尋。從搜尋結果只能開啟所選資料夾內的檔案。 |

資料夾搜尋會掃描 `.md`、`.markdown`、`.mdown`、`.mkd`、`.mdx`、`.txt`、`.json`、`.yaml`、`.yml` 和 `.toml` 檔案，略過超過 2 MiB 的檔案，最多顯示 1,000 筆相符結果。若要搜尋其他原始碼檔案，請先開啟檔案，再選擇「**全部頁籤**」。

## 主題與語言

- **設定 → 主題管理…**：可選用 Leafmark Light、Leafmark Dark 或 Bear Theme（`builtin-bear`），也可從本機的 `.vsix`、`.json` 或 `.jsonc` 檔案匯入 VS Code 色彩主題。無須連上網路或從 Marketplace 下載。
- **設定 → 語言**：立即切換介面語言並記住你的選擇。可選用英文（`en`，預設）、繁體中文（`zh-TW`）、簡體中文（`zh-CN`）或日文（`ja`）。

## 匯出與列印

| 檔案選單 | 輸出內容 |
| --- | --- |
| **檔案 → 匯出 HTML…** | 產生單一 `.html` 檔案，內嵌 CSS，並以 Base64 格式內嵌支援的本機圖片。 |
| **檔案 → 匯出 PDF…** | 可自訂列印樣式，並分別設定內文和程式碼字型。直接匯出需使用本機瀏覽器，例如 Windows 上的 Edge 或 Chrome，或 Linux 上的 Chromium 或 Chrome。也可按 `Ctrl+P`，若列印對話方塊提供「**另存為 PDF**」選項，即可選用。 |
| **檔案 → 匯出 DOCX…** | Rust 產生的 `.docx` 檔案包含內嵌圖片、具語法醒目提示的程式碼、YAML 檔頭和 GFM 提示區塊。註腳編號以上標顯示，註腳內容列於文末。編號清單即使不從 1 開始，也會保留原本的起始編號，巢狀清單亦同。 |

在「**檔案**」選單或「**匯出樣式設定**」對話方塊中選擇 **Mermaid 匯出方式**。Leafmark 會記住你的選擇。

- **繪製圖表**（預設）：採用省墨的淺色主題與灰階配色。HTML 和 PDF 內嵌 SVG，DOCX 則嵌入 2 倍解析度的 PNG。
- **Mermaid 原始碼**：三種格式皆以純文字保留圖表原始碼。

**數學公式**：匯出時以純文字保留公式原始碼。DOCX 會將行內公式留在段落中，將獨立成行的公式置中，不會轉換成 Word 方程式。

## 檔案與復原

- **存檔**：以 UTF-8 儲存，並保留原有的 LF 或 CRLF 換行格式。leafmark 會先檢查檔案是否遭外部程式修改，再將內容寫入同一目錄下的暫存檔並同步至磁碟，最後以原子操作替換原檔。
- **超過 2 MiB，且不超過 20 MiB**：仍可編輯和存檔，但會暫停語法醒目提示、即時預覽和大綱自動更新。你可以手動更新 Markdown 預覽。
- **超過 20 MiB**：唯讀檢視器會視需要分段載入檔案，每段 2 MiB。你可以瀏覽和複製文字，但無法編輯、取代或存檔。
- **可攜式資料**：偏好設定、主題、匯出樣式和備份草稿預設存放在執行檔所在目錄下的 `leafmark-data/`，必要時會改用使用者設定目錄。你可以選擇是否在啟動時還原上次的工作階段。若程式異常終止，leafmark 會從 `recovery/recovery.json` 還原備份草稿，並以未儲存的頁籤開啟（每個頁籤上限 20 MiB，合計上限 50 MiB）。

## 鍵盤快捷鍵

| 快捷鍵 | 功能 |
| --- | --- |
| `Ctrl+N` / `Ctrl+O` / `Ctrl+W` | 新增頁籤 / 開啟檔案 / 關閉頁籤 |
| `Ctrl+S` / `Ctrl+Shift+S` / `Ctrl+Alt+S` | 存檔 / 另存新檔 / 全部存檔 |
| `Ctrl+E` / `Ctrl+G` | 快速開啟 / 跳至指定行 |
| `Ctrl+Z` / `Ctrl+Y` 或 `Ctrl+Shift+Z` | 復原 / 重做 |
| `Ctrl+B` / `Ctrl+I` / `` Ctrl+` `` / `Ctrl+K` | 粗體 / 斜體 / 行內程式碼 / 插入連結 |
| `Ctrl+V` | 貼上文字或剪貼簿中的圖片 |
| `Enter` / `Tab` / `Shift+Tab` | 接續或結束清單 / 插入兩個空格 / 減少縮排 |
| `Ctrl+F` / `Ctrl+H` / `Ctrl+Shift+F` | 搜尋目前頁籤 / 將游標移至取代欄位 / 搜尋所有已開啟的頁籤 |
| `F3` / `Shift+F3` | 下一筆 / 上一筆搜尋結果 |
| `F11` / `Esc` | 切換專注模式 / 關閉目前的面板或退出專注模式 |
| `Ctrl++` / `Ctrl+-` / `Ctrl+0` / `Ctrl+Wheel` | 放大 / 縮小 / 重設縮放比例 / 使用滑鼠滾輪縮放 |
| `Ctrl+P` | 列印 |

## 從原始碼建置

Tauri v2 直接打包 `frontend/` 中的 HTML、CSS 和 JavaScript，無須透過 Node.js 建置。請使用穩定版 Rust。

**Windows**：請使用 MSVC 工具鏈和 WebView2 Runtime。

**Linux（Ubuntu/Debian）**：安裝建置所需的相依套件：

```bash
sudo apt-get update
sudo apt-get install -y libwebkit2gtk-4.1-dev build-essential curl wget file \
  libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev pkg-config
```

**兩個平台皆適用**：在專案根目錄執行：

```sh
cd src-tauri
cargo check
cargo test
cargo build --release
```

建置完成後，執行檔位於 `src-tauri/target/release/leafmark.exe`（Windows）或 `src-tauri/target/release/leafmark`（Linux）。

## 授權條款

[MIT](LICENSE) · [第三方授權條款](THIRD_PARTY_LICENSES.md)
