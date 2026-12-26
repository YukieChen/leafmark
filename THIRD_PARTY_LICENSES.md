# Third-Party Licenses

leafmark 使用以下第三方開源元件。各元件之原始授權條款與版權宣告彙整於下方。

## 1. 前端離線打包元件（`frontend/vendor/codemirror-bundle.js`）

`frontend/vendor/codemirror-bundle.js` 為單檔離線打包（零執行期網路請求、零 `node_modules`），內含 CodeMirror 6 與 Lezer 相關套件：

- **CodeMirror 6**：`@codemirror/state`、`@codemirror/view`、`@codemirror/commands`、`@codemirror/language`、`@codemirror/lang-markdown` 及語言支援套件
- **Lezer**：`@lezer/highlight`、`@lezer/markdown` 及相關解析器套件

預覽另依內容按需載入下列離線元件，均適用下方的 **MIT License**：

- **KaTeX 0.16.47**（`frontend/vendor/katex/`，JavaScript、CSS 與 WOFF2 字型）：Copyright (c) 2013-2020 Khan Academy and other contributors
- **Mermaid 11.17.2**（`frontend/vendor/mermaid/mermaid.min.js`）：Copyright (c) 2014 - 2022 Knut Sveidqvist

CodeMirror / Lezer 授權條款：**MIT License**

```text
MIT License

Copyright (C) 2018-2025 by Marijn Haverbeke <marijn@haverbeke.berlin> and others

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

## 2. Rust 主要相依套件（`src-tauri/Cargo.toml`）

| 套件 | 版本 | 授權條款 | 用途 |
| :--- | :--- | :--- | :--- |
| `tauri` | 2 | MIT OR Apache-2.0 | 跨平台原生視窗與 WebView 執行階段 |
| `tauri-plugin-dialog` | 2 | MIT OR Apache-2.0 | 原生開檔／存檔對話框 |
| `tauri-plugin-single-instance` | 2 | MIT OR Apache-2.0 | 單實例鎖定與命令列開檔轉送 |
| `pulldown-cmark` | 0.12 | MIT | Markdown（GFM）解析與 HTML 渲染 |
| `ammonia` | 4 | MIT OR Apache-2.0 | HTML 淨化與 XSS 防護 |
| `serde` | 1 | MIT OR Apache-2.0 | 序列化／反序列化框架 |
| `serde_json` | 1 | MIT OR Apache-2.0 | JSON 設定檔與 IPC 資料格式 |
| `regex` | 1 | MIT OR Apache-2.0 | 跨檔正規表示式搜尋與取代 |
| `zip` | 2 | MIT | `.vsix` 主題封裝解壓 |
| `dirs` | 6 | MIT OR Apache-2.0 | 唯讀目錄 fallback 時取得系統設定目錄 |
| `tauri-build`（`[build-dependencies]`） | 2 | MIT OR Apache-2.0 | Tauri 編譯期建置腳本支援 |

完整傳遞性相依清單請參閱原始碼中的 `src-tauri/Cargo.lock`。

## 3. 靈感來源說明

leafmark 設計靈感源自 CuteMarkEd，未複製任何原專案程式碼或素材。
