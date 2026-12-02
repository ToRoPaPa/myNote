use argon2::{Algorithm, Argon2, Params, Version};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::crypto::generate_salt;
use crate::db::Database;
use crate::error::AppError;
use crate::models::{AppPreferences, UpdateAppPreferencesInput};

const KEY_CLOSE_TO_TRAY: &str = "pref.close_to_tray";
const KEY_GLOBAL_SHORTCUT: &str = "pref.global_shortcut_enabled";
const KEY_LOCK_ENABLED: &str = "pref.app_lock_enabled";
const KEY_LOCK_SALT: &str = "pref.app_lock_salt_b64";
const KEY_LOCK_HASH: &str = "pref.app_lock_hash_b64";
const KEY_LOCK_IDLE_MIN: &str = "pref.app_lock_idle_minutes";
const KEY_WINDOW_BOUNDS: &str = "pref.window_bounds";

const LOCK_M_COST_KIB: u32 = 32_768;
const LOCK_T_COST: u32 = 2;
const LOCK_P_COST: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WindowBounds {
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub maximized: bool,
}

fn derive_passcode_hash(
    passcode: &str,
    salt: &[u8; 16],
    m_cost_kib: u32,
    t_cost: u32,
    p_cost: u32,
) -> Result<Zeroizing<[u8; 32]>, AppError> {
    let params = Params::new(m_cost_kib, t_cost, p_cost, Some(32))
        .map_err(|e| AppError::Crypto(format!("Invalid Argon2 parameters: {e}")))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = Zeroizing::new([0u8; 32]);
    argon2
        .hash_password_into(passcode.as_bytes(), salt, out.as_mut())
        .map_err(|e| AppError::Crypto(format!("Passcode hash failed: {e}")))?;
    Ok(out)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn hash_passcode_with_params(
    passcode: &str,
    m_cost_kib: u32,
    t_cost: u32,
    p_cost: u32,
) -> Result<(String, String), AppError> {
    if passcode.chars().count() < 4 {
        return Err(AppError::InvalidInput("鎖定密碼長度至少需 4 個字元".into()));
    }
    let salt = generate_salt();
    let hash = derive_passcode_hash(passcode, &salt, m_cost_kib, t_cost, p_cost)?;
    Ok((B64.encode(salt), B64.encode(hash.as_ref())))
}

pub fn verify_passcode_with_params(
    passcode: &str,
    salt_b64: &str,
    expected_hash_b64: &str,
    m_cost_kib: u32,
    t_cost: u32,
    p_cost: u32,
) -> Result<bool, AppError> {
    let salt_vec = B64
        .decode(salt_b64)
        .map_err(|_| AppError::Crypto("Invalid passcode salt".into()))?;
    let salt: [u8; 16] = salt_vec
        .try_into()
        .map_err(|_| AppError::Crypto("Invalid passcode salt length".into()))?;
    let expected = B64
        .decode(expected_hash_b64)
        .map_err(|_| AppError::Crypto("Invalid passcode hash".into()))?;

    let actual = derive_passcode_hash(passcode, &salt, m_cost_kib, t_cost, p_cost)?;
    Ok(constant_time_eq(actual.as_ref(), &expected))
}

pub fn read_app_preferences(db: &Database) -> Result<AppPreferences, AppError> {
    let close_to_tray = db
        .get_sync_state(KEY_CLOSE_TO_TRAY)?
        .map(|v| v == "true")
        .unwrap_or(true);
    let global_shortcut_enabled = db
        .get_sync_state(KEY_GLOBAL_SHORTCUT)?
        .map(|v| v == "true")
        .unwrap_or(true);
    let app_lock_enabled = db
        .get_sync_state(KEY_LOCK_ENABLED)?
        .map(|v| v == "true")
        .unwrap_or(false);
    let app_lock_idle_minutes = db
        .get_sync_state(KEY_LOCK_IDLE_MIN)?
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(15)
        .clamp(0, 240);

    Ok(AppPreferences {
        close_to_tray,
        global_shortcut_enabled,
        app_lock_enabled,
        app_lock_idle_minutes,
    })
}

pub fn write_app_preferences(
    db: &mut Database,
    input: UpdateAppPreferencesInput,
) -> Result<AppPreferences, AppError> {
    if let Some(v) = input.close_to_tray {
        db.set_sync_state(KEY_CLOSE_TO_TRAY, if v { "true" } else { "false" })?;
    }
    if let Some(v) = input.global_shortcut_enabled {
        db.set_sync_state(KEY_GLOBAL_SHORTCUT, if v { "true" } else { "false" })?;
    }
    if let Some(mins) = input.app_lock_idle_minutes {
        let clamped = mins.clamp(0, 240);
        db.set_sync_state(KEY_LOCK_IDLE_MIN, &clamped.to_string())?;
    }
    read_app_preferences(db)
}

pub fn verify_app_lock_passcode(db: &Database, passcode: &str) -> Result<bool, AppError> {
    let enabled = db
        .get_sync_state(KEY_LOCK_ENABLED)?
        .map(|v| v == "true")
        .unwrap_or(false);
    if !enabled {
        return Ok(true);
    }
    let Some(salt_b64) = db.get_sync_state(KEY_LOCK_SALT)? else {
        return Err(AppError::Internal("Missing app lock salt".into()));
    };
    let Some(hash_b64) = db.get_sync_state(KEY_LOCK_HASH)? else {
        return Err(AppError::Internal("Missing app lock hash".into()));
    };
    verify_passcode_with_params(
        passcode,
        &salt_b64,
        &hash_b64,
        LOCK_M_COST_KIB,
        LOCK_T_COST,
        LOCK_P_COST,
    )
}

pub fn set_app_lock_passcode(
    db: &mut Database,
    current_passcode: Option<&str>,
    new_passcode: &str,
) -> Result<AppPreferences, AppError> {
    let currently_enabled = read_app_preferences(db)?.app_lock_enabled;
    if currently_enabled {
        let cur = current_passcode.unwrap_or("");
        if !verify_app_lock_passcode(db, cur)? {
            return Err(AppError::InvalidInput("目前的鎖定密碼不正確".into()));
        }
    }

    let (salt_b64, hash_b64) =
        hash_passcode_with_params(new_passcode, LOCK_M_COST_KIB, LOCK_T_COST, LOCK_P_COST)?;
    db.set_sync_state(KEY_LOCK_SALT, &salt_b64)?;
    db.set_sync_state(KEY_LOCK_HASH, &hash_b64)?;
    db.set_sync_state(KEY_LOCK_ENABLED, "true")?;
    read_app_preferences(db)
}

pub fn clear_app_lock_passcode(
    db: &mut Database,
    current_passcode: &str,
) -> Result<AppPreferences, AppError> {
    if !verify_app_lock_passcode(db, current_passcode)? {
        return Err(AppError::InvalidInput("目前的鎖定密碼不正確".into()));
    }
    db.set_sync_state(KEY_LOCK_ENABLED, "false")?;
    db.delete_sync_state(KEY_LOCK_SALT)?;
    db.delete_sync_state(KEY_LOCK_HASH)?;
    read_app_preferences(db)
}

pub fn load_window_bounds(db: &Database) -> Option<WindowBounds> {
    let raw = db.get_sync_state(KEY_WINDOW_BOUNDS).ok()??;
    serde_json::from_str(&raw).ok()
}

pub fn save_window_bounds(db: &mut Database, bounds: &WindowBounds) -> Result<(), AppError> {
    let json = serde_json::to_string(bounds)
        .map_err(|e| AppError::Internal(format!("Serialize window bounds failed: {e}")))?;
    db.set_sync_state(KEY_WINDOW_BOUNDS, &json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passcode_hashing_verification_and_preferences() {
        let mut db = Database::open_in_memory().unwrap();
        let defaults = read_app_preferences(&db).unwrap();
        assert!(defaults.close_to_tray);
        assert!(defaults.global_shortcut_enabled);
        assert!(!defaults.app_lock_enabled);
        assert_eq!(defaults.app_lock_idle_minutes, 15);

        // Too short passcode rejected
        assert!(set_app_lock_passcode(&mut db, None, "123").is_err());

        // Set passcode
        let prefs = set_app_lock_passcode(&mut db, None, "secret-1234").unwrap();
        assert!(prefs.app_lock_enabled);
        assert!(verify_app_lock_passcode(&db, "secret-1234").unwrap());
        assert!(!verify_app_lock_passcode(&db, "wrong-pass").unwrap());

        // Changing requires valid current passcode
        assert!(set_app_lock_passcode(&mut db, Some("wrong"), "new-5678").is_err());
        set_app_lock_passcode(&mut db, Some("secret-1234"), "new-5678").unwrap();
        assert!(verify_app_lock_passcode(&db, "new-5678").unwrap());

        // Clearing requires valid current passcode
        assert!(clear_app_lock_passcode(&mut db, "wrong").is_err());
        let cleared = clear_app_lock_passcode(&mut db, "new-5678").unwrap();
        assert!(!cleared.app_lock_enabled);

        // Update general preferences
        let updated = write_app_preferences(
            &mut db,
            UpdateAppPreferencesInput {
                close_to_tray: Some(false),
                global_shortcut_enabled: Some(false),
                app_lock_idle_minutes: Some(30),
            },
        )
        .unwrap();
        assert!(!updated.close_to_tray);
        assert!(!updated.global_shortcut_enabled);
        assert_eq!(updated.app_lock_idle_minutes, 30);

        // Window bounds roundtrip
        let wb = WindowBounds {
            width: 1400,
            height: 900,
            x: 100,
            y: 80,
            maximized: false,
        };
        save_window_bounds(&mut db, &wb).unwrap();
        assert_eq!(load_window_bounds(&db), Some(wb));
    }
}
