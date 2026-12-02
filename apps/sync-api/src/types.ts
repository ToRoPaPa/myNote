export interface Bindings {
  DB: D1Database;
  ATTACHMENTS: R2Bucket;
  JWT_SECRET: string;
  SETUP_TOKEN: string;
}

export interface AppVariables {
  keyVersion: number;
}

export interface AppEnv {
  Bindings: Bindings;
  Variables: AppVariables;
}

export interface VaultConfigRow {
  id: number;
  salt_b64: string;
  kdf_m_cost: number;
  kdf_t_cost: number;
  kdf_p_cost: number;
  auth_verifier_hash: string;
  auth_verifier_salt: string;
  encrypted_dek_b64: string;
  dek_nonce_b64: string;
  recovery_encrypted_dek_b64: string | null;
  recovery_dek_nonce_b64: string | null;
  key_version: number;
  created_at: string;
  updated_at: string;
}
