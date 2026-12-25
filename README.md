# leafmark

輕巧、跨平台（Windows 11 / Linux）的多頁籤 Markdown 編輯器，設計靈感源自 CuteMarkEd。

## 特色
- **極輕量原生架構**：Rust + Tauri v2（Windows 共用系統內建 WebView2、Linux 共用 WebKitGTK），前端零 `node_modules`。
- **多頁籤多檔編輯**：支援同時編輯多份 Markdown 檔案、同路徑防重複開啟、未存變更保護。
- **多檔搜尋與取代**：支援單檔與跨所有已開啟頁籤搜尋／取代（大小寫、全字匹配、正規表示式）。
- **原子存檔與全部存檔**：UTF-8、保留原檔 LF/CRLF 換行符，寫入暫存檔後原子替換避免毀損原檔。
- **即時雙欄預覽**：GFM 支援與安全 HTML 淨化。

## 授權
MIT License（設計靈感源自 CuteMarkEd，未複製任何原專案程式碼或素材）。
