use std::time::Duration;

use reqwest::header::{ACCEPT, USER_AGENT};
use serde::Deserialize;
use tauri::Emitter;

use crate::error::AppError;
use crate::models::{UpdateCheckResult, UpdateDownloadProgress};

pub const GITHUB_LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/ToRoPaPa/myNote/releases/latest";
pub const GITHUB_RELEASES_LATEST_URL: &str = "https://github.com/ToRoPaPa/myNote/releases/latest";
pub const GITHUB_RELEASE_TAG_PREFIX: &str = "https://github.com/ToRoPaPa/myNote/releases/tag/v";

#[derive(Debug, Deserialize)]
struct GitHubReleaseApiRes {
    tag_name: String,
    body: Option<String>,
    html_url: Option<String>,
}

pub fn detect_install_kind() -> (&'static str, bool) {
    #[cfg(target_os = "windows")]
    {
        ("windows", true)
    }
    #[cfg(target_os = "macos")]
    {
        ("macos", true)
    }
    #[cfg(target_os = "linux")]
    {
        let is_appimage = std::env::var_os("APPIMAGE")
            .filter(|v| !v.is_empty())
            .is_some();
        if is_appimage {
            ("appimage", true)
        } else {
            ("linux_package", false)
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        ("other", false)
    }
}

fn parse_semver_triplet(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    if trimmed.is_empty() {
        return None;
    }
    let core = trimmed.split(['-', '+']).next().unwrap_or("");
    let mut parts = core.split('.');
    let major: u64 = parts.next()?.parse().ok()?;
    let minor: u64 = parts.next()?.parse().ok()?;
    let patch: u64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver_triplet(current), parse_semver_triplet(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

async fn check_github_latest_release(
    current_version: &str,
    install_kind: &str,
) -> Result<UpdateCheckResult, AppError> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| AppError::Internal(format!("建立更新檢查連線失敗: {e}")))?;

    let res = client
        .get(GITHUB_LATEST_RELEASE_API)
        .header(USER_AGENT, format!("myNote/{current_version}"))
        .header(ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| AppError::Internal(format!("檢查 GitHub 最新版本失敗: {e}")))?;

    let status = res.status();
    if status.as_u16() == 404 {
        return Ok(UpdateCheckResult {
            available: false,
            current_version: current_version.to_string(),
            latest_version: None,
            notes: None,
            download_url: GITHUB_RELEASES_LATEST_URL.to_string(),
            can_self_update: false,
            install_kind: install_kind.to_string(),
        });
    }

    let body = res
        .text()
        .await
        .map_err(|e| AppError::Internal(format!("讀取 GitHub 版本回應失敗: {e}")))?;
    if !status.is_success() {
        return Err(AppError::Internal(format!(
            "檢查更新失敗（GitHub HTTP {}）",
            status.as_u16()
        )));
    }

    let release: GitHubReleaseApiRes = serde_json::from_str(&body)
        .map_err(|e| AppError::Internal(format!("解析 GitHub 版本資料失敗: {e}")))?;

    let clean_tag = release.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    let available = is_newer_version(current_version, &clean_tag);
    let download_url = release
        .html_url
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| GITHUB_RELEASES_LATEST_URL.to_string());

    Ok(UpdateCheckResult {
        available,
        current_version: current_version.to_string(),
        latest_version: if available { Some(clean_tag) } else { None },
        notes: release.body.filter(|b| !b.trim().is_empty()),
        download_url,
        can_self_update: false,
        install_kind: install_kind.to_string(),
    })
}

pub async fn check_for_update(app: &tauri::AppHandle) -> Result<UpdateCheckResult, AppError> {
    let current_version = env!("CARGO_PKG_VERSION");
    let (install_kind, can_self) = detect_install_kind();

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    if can_self {
        use tauri_plugin_updater::UpdaterExt;
        if let Ok(updater) = app.updater() {
            match updater.check().await {
                Ok(Some(update)) => {
                    let latest = update.version.trim().trim_start_matches(['v', 'V']).to_string();
                    return Ok(UpdateCheckResult {
                        available: true,
                        current_version: current_version.to_string(),
                        latest_version: Some(latest.clone()),
                        notes: update.body.clone().filter(|b| !b.trim().is_empty()),
                        download_url: format!("{GITHUB_RELEASE_TAG_PREFIX}{latest}"),
                        can_self_update: true,
                        install_kind: install_kind.to_string(),
                    });
                }
                Ok(None) => {
                    return Ok(UpdateCheckResult {
                        available: false,
                        current_version: current_version.to_string(),
                        latest_version: None,
                        notes: None,
                        download_url: GITHUB_RELEASES_LATEST_URL.to_string(),
                        can_self_update: true,
                        install_kind: install_kind.to_string(),
                    });
                }
                Err(_) => {
                    // Fallback to GitHub Releases API when latest.json is absent (e.g. older release)
                }
            }
        }
    }

    #[cfg(any(target_os = "android", target_os = "ios"))]
    let _ = (app, can_self);

    check_github_latest_release(current_version, install_kind).await
}

pub async fn install_available_update(app: &tauri::AppHandle) -> Result<(), AppError> {
    let (_, can_self) = detect_install_kind();
    if !can_self {
        return Err(AppError::InvalidInput(
            "目前安裝格式（.deb / .rpm）不支援原地自動更新，請點擊「前往下載新版」覆蓋安裝".into(),
        ));
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        use tauri_plugin_updater::UpdaterExt;
        let updater = app
            .updater()
            .map_err(|e| AppError::Internal(format!("初始化自動更新器失敗: {e}")))?;
        let update = updater
            .check()
            .await
            .map_err(|e| AppError::Internal(format!("檢查更新封包失敗: {e}")))?
            .ok_or_else(|| AppError::InvalidInput("目前已經是最新版本".into()))?;

        let app_for_chunk = app.clone();
        let app_for_finish = app.clone();
        let mut downloaded_acc: u64 = 0;

        update
            .download_and_install(
                move |chunk_len, content_len| {
                    downloaded_acc = downloaded_acc.saturating_add(chunk_len as u64);
                    let _ = app_for_chunk.emit(
                        "update-download-progress",
                        UpdateDownloadProgress {
                            downloaded: downloaded_acc,
                            total: content_len,
                        },
                    );
                },
                move || {
                    let _ = app_for_finish.emit("update-installing", ());
                },
            )
            .await
            .map_err(|e| AppError::Internal(format!("下載或套用更新失敗: {e}")))?;

        app.restart();
    }

    #[allow(unreachable_code)]
    Ok(())
}

pub fn open_external_url(app: &tauri::AppHandle, url: &str) -> Result<(), AppError> {
    let clean = url.trim();
    if !clean.starts_with("https://") && !clean.starts_with("http://") {
        return Err(AppError::InvalidInput("僅支援開啟 http/https 網址".into()));
    }

    #[allow(deprecated)]
    {
        use tauri_plugin_shell::ShellExt;
        app.shell()
            .open(clean, None)
            .map_err(|e| AppError::Internal(format!("無法開啟系統瀏覽器: {e}")))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_tags_and_prereleases() {
        assert!(is_newer_version("0.1.0", "0.1.1"));
        assert!(is_newer_version("0.1.0", "v0.2.0"));
        assert!(is_newer_version("0.1.9", "1.0.0"));
        assert!(is_newer_version("0.1.0", "v0.1.1-beta.1"));
        assert!(!is_newer_version("0.1.0", "0.1.0"));
        assert!(!is_newer_version("0.2.0", "v0.1.9"));
        assert!(!is_newer_version("0.1.0", "invalid"));
    }
}
