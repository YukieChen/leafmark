# leafmark — 專案代理規則（AGENTS.md）

## 專案定位與設計原則
- **目標**：輕巧、跨平台（Windows 11 優先、Linux 相容）的多頁籤 Markdown 編輯器（設計靈感源自 CuteMarkEd）。
- **技術棧**：Rust + **Tauri v2**（Windows 內建 WebView2 / Linux WebKitGTK）+ 零 `node_modules` 純原生 HTML5/CSS3/Vanilla ES Modules 前端。
- **Linus 優先原則**：
  - 資料結構優先：所有多檔狀態（`WorkspaceState` / `DocumentTab`）、原子存檔、多檔搜尋／取代、Markdown 渲染與 HTML 淨化集中在 Rust 核心模組（`src-tauri/src/core/`），為單一事實來源。
  - 前端只負責呈現、使用者互動、快捷鍵與呼叫 Tauri commands，不得把搜尋／取代／存檔邏輯複製到前端。
  - 拒絕無謂外部相依與過度設計；不使用龐大前端打包鏈。

## 核心契約
1. **多頁籤編輯**：新增、開啟（含多檔與拖放）、切換、關閉、同路徑防重複開檔、未存變更（dirty `●`）關閉確認。
2. **原子存檔**：UTF-8、保留原檔換行符（LF/CRLF）、寫入同目錄暫存檔 → `sync_all()` → 原子替換，提供單檔存檔、另存新檔、全部存檔。
3. **多檔搜尋與取代**：支援「目前頁籤」與「所有已開啟頁籤」、區分大小寫、全字匹配、正規表示式（非法正則回報友善錯誤不 panic）、單筆／單檔／跨全檔取代並標記 dirty。
4. **安全預覽**：`pulldown-cmark`（GFM 表格／任務清單／刪除線）＋嚴格 HTML 淨化（阻斷 `<script>`、`on*` 事件、`javascript:` URL 等於 WebView 執行）。

## 開發與測試紀律
- 嚴禁 worker 自行執行 `git commit`、`git push`、`gh` 寫入或修改 `.git/`。
- 所有核心邏輯必須有 `cargo test` 單元與邊界測試（含原子存檔、CRLF/LF 保留、同路徑去重、跨多檔搜尋／取代、非法正則、HTML XSS 淨化）。
- Windows 編譯須通過 `cargo check`、`cargo test` 與 `cargo build --release`。
