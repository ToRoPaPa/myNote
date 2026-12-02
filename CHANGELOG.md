# 更新日誌（Release Notes）

## [v0.1.2] - 2026-12-02

### 重點新功能
- **筆記內尋找／取代（`Ctrl+F` / `Ctrl+H`）與右側大綱目錄（Outline Panel）**
  - 支援在富文本、Markdown 與原始 HTML 三種編輯模式中即時標亮符合文字、切換上下筆、區分大小寫，以及逐一／全部取代（可完整透過 `Ctrl+Z` 復原）。
  - 編輯區右側新增可收合大綱目錄（自動擷取 H1–H3 標題），點擊即可平滑跳轉至對應章節位置。
- **筆記列表多選批次操作**
  - 新增列表頂端多選按鈕，並支援 `Ctrl/Cmd + 點擊` 與 `Shift + 點擊` 區間選取。
  - 支援多選後一鍵批次移動筆記本、批次套用／建立標籤、批次移至垃圾桶，以及於垃圾桶內批次還原或永久刪除。

### 問題修正
- **修正手動貼上檔案路徑匯入時出現 `forbidden path` 錯誤（Windows / macOS / Linux）**
  - 改由受副檔名白名單保護的 Rust 原生層指令讀取 `.enex`、`.md`、`.html`、`.txt` 匯入檔，貼上帶有雙引號或單引號的完整本機路徑（例如 Windows 的 `"C:\Users\...\筆記.enex"`）皆可正常匯入。
  - 自動移除 UTF-8 BOM 前導字元，避免部分工具匯出的檔案解析失敗。

---

## [v0.1.1] - 2026-12-02

### 重點新功能
- **Google Drive 一鍵零知識加密同步（`drive.appdata`）**
  - 新增「使用 Google 帳號登入」同步選項，內建安全 PKCE OAuth 流程。
  - 僅請求 Google Drive 專屬的「應用程式隱藏資料夾（`appDataFolder`）」權限，不干擾也不會存取雲端硬碟內的其他任何個人檔案。
  - 所有筆記與附件同樣於本機端先透過 Argon2id + `XChaCha20-Poly1305` 完成加密，再行同步。
- **跨平台自動更新與更新提示**
  - **Windows / macOS / Linux（`.AppImage`）**：啟動時與於「應用程式設定 → 版本與軟體更新」支援檢查最新版本，並可一鍵下載、驗證 Ed25519 簽章後原地自動更新重啟。
  - **Linux（`.deb` / `.rpm`）**：自動偵測新版本並提示，可點擊「前往下載新版」直接開啟 Release 下載頁面覆蓋安裝（所有筆記與同步設定完整保留）。
- **Evernote `.enex` 匯入補強**
  - 保留筆記原始建立時間（`<created>`）與更新時間（`<updated>`）。
  - 支援一次多選 `.enex` 檔並依檔名自動建立與歸類筆記本。

### 首次安裝提示
- **Windows**：執行 `.exe` 時若出現 SmartScreen 提示，點擊「其他資訊」→「仍要執行」即可。
- **macOS**：首次開啟若顯示未驗證開發者，請至「系統設定 → 隱私權與安全性」點擊「仍要打開」，或於終端機執行 `xattr -cr /Applications/myNote.app`。
- **Linux `.AppImage`**：下載後執行 `chmod +x myNote_*.AppImage` 即可雙擊執行（使用 AppImage 即可享有一鍵原地自動更新）。

---

## [v0.1.0] - 2026-12-02

### 首次公開版本
- **極致輕巧、離線優先（Local-First）**：Tauri v2 + Vue 3 + 本機 SQLite（WAL 模式）與 `FTS5 trigram` 中英文毫秒級全文搜尋。
- **三模式編輯器**：TipTap 富文本（支援即時 Markdown 快捷語法、純文字貼上自動轉 Markdown、智慧終端機色碼保留）、CodeMirror 6 Markdown 與原始 HTML（DOMPurify 淨化防 XSS）。
- **零知識端對端加密（E2EE）與自託管同步**：Argon2id、`XChaCha20-Poly1305`、`MNK1-...` 救援金鑰、`.mn01` 64 KiB 分塊串流附件加密與衝突副本自動保留。
- **完整筆記搬家工具**：支援 UpNote `.upnx`（含巢狀筆記本、標籤、原始日期與圖片）、Markdown（YAML Frontmatter 與相對路徑圖片）、Evernote `.enex` 與網頁擷取（Web Clipper）。
