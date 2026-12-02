# myNote 雲端同步後端（BYO Cloudflare：Workers + D1 + R2）

本服務採 **單一擁有者自託管（BYO Cloudflare）** 與 **零知識端對端加密（E2EE）** 設計：
- 你（或任何朋友）各自使用自己的 Cloudflare 帳號部署一份獨立實例，免費方案額度即可滿足個人多裝置日常同步需求。
- 伺服器永遠看不到筆記明文、筆記本名稱、標籤或原始圖片，Cloudflare D1 與 R2 僅保存經本機 `XChaCha20-Poly1305` 加密後的密文信封與 `.mn01` 串流加密檔。

---

## 快速部署步驟（Cloudflare Workers + D1 + R2）

於專案根目錄或 `apps/sync-api` 下執行：

### 1. 登入 Cloudflare
```bash
npx wrangler login
```

### 2. 建立 D1 資料庫與 R2 儲存桶
```bash
npx wrangler d1 create mynote-db
npx wrangler r2 bucket create mynote-attachments
```
將 [wrangler.toml.example](./wrangler.toml.example) 複製為 `apps/sync-api/wrangler.toml`，並將指令輸出的 `database_id` 填入其中的 `[[d1_databases]]` 區塊。

### 3. 套用 D1 資料表結構（Migrations）
```bash
# 本機模擬開發測試
npm --workspace apps/sync-api run db:migrate:local

# 正式環境（遠端 Cloudflare D1）
npm --workspace apps/sync-api run db:migrate:remote
```

### 4. 設定私密環境變數（Secrets）
```bash
# 建議使用 openssl rand -hex 32 產生高強度隨機字串
npx wrangler secret put JWT_SECRET --config apps/sync-api/wrangler.toml
npx wrangler secret put SETUP_TOKEN --config apps/sync-api/wrangler.toml
```
> **說明**：`SETUP_TOKEN` 僅用於首次在桌面端初始化 Vault 綁定時驗證，初始化完成後 `POST /auth/setup` 會自動鎖定（再次呼叫將回傳 `409 Conflict`）。

### 5. 部署上線
```bash
npm --workspace apps/sync-api run deploy
```

---

## 本機開發模擬
```bash
cp apps/sync-api/.dev.vars.example apps/sync-api/.dev.vars
npm --workspace apps/sync-api run db:migrate:local
npm run dev:api
```

---

## API 端點總覽

| 分類 | 方法與路徑 | 說明 |
| :--- | :--- | :--- |
| 健康檢查 | `GET /health` | 檢查服務狀態 |
| 認證與金鑰 | `GET /auth/params` | 查詢 Vault 是否已初始化與公開 Argon2id KDF 參數 |
| 認證與金鑰 | `POST /auth/setup` | 首次以 `SETUP_TOKEN` 初始化 Vault 並寫入封裝後的 `DEK` |
| 認證與金鑰 | `POST /auth/login` | 驗證 `authKeyB64` 並簽發 JWT Access / Refresh Token |
| 認證與金鑰 | `POST /auth/refresh` | Refresh Token 輪換（每次使用後作廢舊 Token） |
| 認證與金鑰 | `POST /auth/logout` | 登出並註銷該裝置 Refresh Session |
| 認證與金鑰 | `POST /auth/rotate-password` | 更換主密碼並重加密 `DEK`（不需重加密所有筆記） |
| 增量同步 | `POST /sync/push` | 批次上傳密文信封（樂觀鎖 `baseVersion` 檢查與單調 `serverSeq`） |
| 增量同步 | `GET /sync/pull?cursor=&limit=` | 依 `serverSeq` 分頁拉取增量變更 |
| 加密附件 | `HEAD /attachments/:id` | 檢查 R2 是否已存在指定加密附件 |
| 加密附件 | `PUT /attachments/:id` | 上傳 `.mn01` 加密串流附件至 R2（上限 55 MiB） |
| 加密附件 | `GET /attachments/:id` | 下載加密附件串流 |
| 加密附件 | `DELETE /attachments/:id` | 刪除 R2 物件並標記 `attachments_index` 軟刪除 |
