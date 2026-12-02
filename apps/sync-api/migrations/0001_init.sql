-- Single-owner BYO-Cloudflare Zero-Knowledge E2EE Schema

CREATE TABLE IF NOT EXISTS vault_config (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  salt_b64 TEXT NOT NULL,
  kdf_m_cost INTEGER NOT NULL,
  kdf_t_cost INTEGER NOT NULL,
  kdf_p_cost INTEGER NOT NULL,
  auth_verifier_hash TEXT NOT NULL,
  auth_verifier_salt TEXT NOT NULL,
  encrypted_dek_b64 TEXT NOT NULL,
  dek_nonce_b64 TEXT NOT NULL,
  recovery_encrypted_dek_b64 TEXT,
  recovery_dek_nonce_b64 TEXT,
  key_version INTEGER NOT NULL DEFAULT 1,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sync_counter (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  seq INTEGER NOT NULL DEFAULT 0
);

INSERT OR IGNORE INTO sync_counter (id, seq) VALUES (1, 0);

CREATE TABLE IF NOT EXISTS sync_items (
  id TEXT PRIMARY KEY,
  item_type TEXT NOT NULL,
  version INTEGER NOT NULL,
  server_seq INTEGER NOT NULL UNIQUE,
  deleted INTEGER NOT NULL DEFAULT 0,
  updated_at TEXT NOT NULL,
  nonce_b64 TEXT NOT NULL,
  encrypted_payload_b64 TEXT NOT NULL,
  key_version INTEGER NOT NULL DEFAULT 1
);

CREATE INDEX IF NOT EXISTS idx_sync_items_seq ON sync_items(server_seq);

CREATE TABLE IF NOT EXISTS attachments_index (
  id TEXT PRIMARY KEY,
  r2_key TEXT NOT NULL UNIQUE,
  size_bytes INTEGER NOT NULL,
  created_at TEXT NOT NULL,
  deleted_at TEXT
);
