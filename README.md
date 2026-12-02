# myNote

一款極致輕巧、離線優先（Local-First）、支援零知識端對端加密（E2EE）的跨平台筆記軟體，目標支援 Linux / Windows / macOS。採用 **Tauri v2**、**Vue 3**、本機 **SQLite（FTS5）** 與 **Cloudflare（Workers + D1 + R2）** 自託管同步架構。

---

## 核心特色

- **極致輕巧低資源**：使用 Tauri v2 搭配系統原生 WebView（Linux WebKitGTK / Windows WebView2 / macOS WKWebView），搭配自訂虛擬滾動清單與按需延遲載入，降低記憶體與磁碟佔用。
- **離線優先（Local-First）**：所有筆記本、筆記、標籤與歷史快照皆優先寫入本機 SQLite（WAL 模式），並透過 `FTS5 trigram`（支援 1–2 字短詞降級查詢）提供毫秒級中英文全文搜尋。
- **三模式編輯器**：
  - **富文本模式（WYSIWYG）**：基於 TipTap，支援標題、待辦清單、表格、程式碼區塊語法高亮、Markdown 即時輸入快捷語法，以及**貼上純文字自動偵測轉換 Markdown**。
  - **Markdown 模式**：CodeMirror 6 原始碼編輯，與標準 HTML 雙向無損互轉。
  - **HTML 模式**：CodeMirror 6 直接編輯原始 HTML（支援並排即時預覽），寫入與渲染前皆經 DOMPurify 淨化防 XSS。
- **零知識端對端加密（E2EE）**：Argon2id 金鑰派生、`XChaCha20-Poly1305` 資料加密信封、`MNK1-...` 救援金鑰與 64 KiB 分塊串流加密全部於 Rust 原生層執行。
- **BYO Cloudflare 單人自託管**：每位使用者（包含自己或朋友）各自部署獨立的 Cloudflare Workers + D1 + R2，零知識密文儲存、免流量費（R2 Zero Egress）。

---

## Monorepo 目錄結構

```text
myNote/
├── apps/
│   ├── desktop/      # Tauri v2 (src-tauri/) + Vue 3 前端介面 (src/)
│   └── sync-api/     # Cloudflare Workers (Hono) + D1 migrations + Wrangler
└── packages/
    └── shared/       # 共用 TypeScript 領域模型與同步協定型別契約
```

---

## 開發環境需求

- **Node.js** `>= 22` 與 **npm** `>= 10`
- **Rust** 工具鏈（`rustc` / `cargo`）
- **Linux（Arch Linux 範例）** 需安裝 Tauri v2 系統相依套件：
  ```bash
  sudo pacman -S --needed webkit2gtk-4.1 base-devel curl wget file openssl appmenu-gtk-module libappindicator-gtk3 librsvg
  ```

---

## 常用開發指令

```bash
# 安裝所有 workspace 相依套件
npm install

# 執行全專案 TypeScript / Vue 型別檢查
npm run typecheck

# 執行桌面端前端單元測試（Vitest）
npm run test:desktop

# 執行 Rust 核心單元測試（SQLite FTS5 與 E2EE 加密模組）
npm run test:rust

# 啟動桌面端開發模式（Tauri v2 + Vite）
npm run dev:desktop

# 啟動 Cloudflare Workers 本地模擬伺服器
npm run dev:api

# 建置桌面端前端正式產物
npm run build:desktop

# 打包本機平台桌面端安裝檔（Linux .deb/.rpm/AppImage、Windows NSIS、macOS .dmg）
npm --workspace apps/desktop run tauri build
```

> **Linux Wayland / NVIDIA 顯示提示**：若在某些 Wayland + NVIDIA 驅動組合下遇到 WebKitGTK 畫面閃爍或黑屏，可於啟動前設定環境變數：
> `WEBKIT_DISABLE_DMABUF_RENDERER=1 npm run dev:desktop`

---

## 目前開發進度

- [x] **Phase 0**：Monorepo 骨架、共用型別、Cloudflare Workers/D1/R2 基礎架構
- [x] **Phase 1**：Rust 本機 SQLite + WAL + FTS5 全文搜尋 + E2EE 加密核心與單元測試
- [x] **Phase 2**：繁體中文三欄式介面、虛擬滾動筆記清單、TipTap / CodeMirror 6 三模式編輯器與本機檔案匯入匯出
- [x] **Phase 3**：本機附件管理（SHA-256 去重）、`mynote-media://` 自訂協定串流、URL 網頁擷取（Web Clipper）與 Evernote `.enex` 匯入
- [x] **Phase 4**：Cloudflare Workers 認證與 Push/Pull/R2 同步 API 實作
- [x] **Phase 5**：Rust 背景離線優先雙向 E2EE 同步引擎、衝突副本處理與桌面端同步設定介面
- [x] **Phase 6**：單一實例、系統匣常駐、全域快速記筆記快捷鍵、App 上鎖、視窗記憶與 GitHub Actions 三平台自動建置
