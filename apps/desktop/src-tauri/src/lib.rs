pub mod attachments;
pub mod clipper;
pub mod commands;
pub mod crypto;
pub mod db;
pub mod error;
pub mod importer;
pub mod models;
pub mod security;
pub mod sync;
pub mod updater;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tauri::http::{header, Response, StatusCode};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, PhysicalPosition, PhysicalSize, WindowEvent};

use crate::attachments::{guess_mime_type, is_valid_sha256, read_blob, MEDIA_PROTOCOL_SCHEME};
use crate::commands::AppState;
use crate::db::Database;
use crate::security::{load_window_bounds, read_app_preferences, save_window_bounds, WindowBounds};

fn handle_media_request<R: tauri::Runtime>(
    ctx: tauri::UriSchemeContext<'_, R>,
    req: tauri::http::Request<Vec<u8>>,
) -> Response<Vec<u8>> {
    let raw_path = req.uri().path().trim_start_matches('/');
    let hash_part = raw_path.split('?').next().unwrap_or("").trim();

    if !is_valid_sha256(hash_part) {
        return Response::builder()
            .status(StatusCode::BAD_REQUEST)
            .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
            .body(b"Invalid media hash".to_vec())
            .expect("valid error response");
    }

    let state = ctx.app_handle().state::<AppState>();
    let bytes = match read_blob(&state.attachments_dir, hash_part) {
        Ok(b) => b,
        Err(_) => {
            return Response::builder()
                .status(StatusCode::NOT_FOUND)
                .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
                .body(b"Media not found".to_vec())
                .expect("valid 404 response");
        }
    };

    let db_mime = state
        .db
        .lock()
        .ok()
        .and_then(|db| db.find_mime_by_sha256(hash_part).ok().flatten());
    let mime = db_mime.unwrap_or_else(|| guess_mime_type("", &bytes));

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
        .body(bytes)
        .expect("valid media response")
}

fn show_main_window(app: &tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        let _ = app.emit("window-visibility", true);
    }
}

fn toggle_main_window(app: &tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let visible = win.is_visible().unwrap_or(false);
        let minimized = win.is_minimized().unwrap_or(false);
        if visible && !minimized {
            let _ = win.hide();
            let _ = app.emit("window-visibility", false);
        } else {
            show_main_window(app);
        }
    }
}

fn persist_window_bounds(window: &tauri::Window) {
    if window.label() != "main" {
        return;
    }
    let Ok(size) = window.outer_size() else {
        return;
    };
    let Ok(pos) = window.outer_position() else {
        return;
    };
    let maximized = window.is_maximized().unwrap_or(false);
    if size.width < 400 || size.height < 300 {
        return;
    }

    let bounds = WindowBounds {
        width: size.width,
        height: size.height,
        x: pos.x,
        y: pos.y,
        maximized,
    };
    let state = window.state::<AppState>();
    if let Ok(mut db) = state.db.lock() {
        let _ = save_window_bounds(&mut db, &bounds);
    };
}

fn restore_window_bounds(app: &tauri::App) {
    let Some(win) = app.get_webview_window("main") else {
        return;
    };
    let state = app.state::<AppState>();
    let bounds = {
        let Ok(db) = state.db.lock() else {
            return;
        };
        load_window_bounds(&db)
    };
    if let Some(b) = bounds {
        if b.width >= 800 && b.height >= 560 {
            let _ = win.set_size(PhysicalSize::new(b.width, b.height));
        }
        if b.x > -4000 && b.y > -4000 {
            let _ = win.set_position(PhysicalPosition::new(b.x, b.y));
        }
        if b.maximized {
            let _ = win.maximize();
        }
    }
}

fn setup_system_tray(app: &tauri::App) -> tauri::Result<()> {
    let show_item = MenuItem::with_id(app, "show", "顯示 myNote", true, None::<&str>)?;
    let quick_note_item =
        MenuItem::with_id(app, "quick_note", "快速新增筆記", true, None::<&str>)?;
    let sync_item = MenuItem::with_id(app, "sync_now", "立即雲端同步", true, None::<&str>)?;
    let lock_item = MenuItem::with_id(app, "lock_app", "鎖定應用程式", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "結束 myNote", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &show_item,
            &quick_note_item,
            &sync_item,
            &lock_item,
            &sep,
            &quit_item,
        ],
    )?;

    let mut builder = TrayIconBuilder::with_id("mynote-tray")
        .menu(&menu)
        .tooltip("myNote — 輕量加密筆記")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_main_window(app),
            "quick_note" => {
                show_main_window(app);
                let _ = app.emit("tray-quick-note", ());
            }
            "sync_now" => {
                let state = app.state::<AppState>();
                state.trigger_sync_soon();
            }
            "lock_app" => {
                let state = app.state::<AppState>();
                let _ = sync::lock_vault(&state);
                let _ = app.emit("app-lock-triggered", ());
            }
            "quit" => {
                let state = app.state::<AppState>();
                state.is_quitting.store(true, Ordering::SeqCst);
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    builder.build(app)?;
    app.state::<AppState>()
        .tray_ready
        .store(true, Ordering::SeqCst);
    Ok(())
}

#[cfg(target_os = "linux")]
fn ensure_linux_desktop_icon() {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| std::path::PathBuf::from(h).join(".local").join("share"))
        });
    let Some(base) = data_home else {
        return;
    };

    let icon_128_dir = base.join("icons/hicolor/128x128/apps");
    let icon_256_dir = base.join("icons/hicolor/256x256/apps");
    let apps_dir = base.join("applications");

    if std::fs::create_dir_all(&icon_128_dir).is_err()
        || std::fs::create_dir_all(&icon_256_dir).is_err()
        || std::fs::create_dir_all(&apps_dir).is_err()
    {
        return;
    }

    let _ = std::fs::write(
        icon_128_dir.join("mynote.png"),
        include_bytes!("../icons/128x128.png"),
    );
    let icon_256_path = icon_256_dir.join("mynote.png");
    let _ = std::fs::write(&icon_256_path, include_bytes!("../icons/128x128@2x.png"));

    let icon_str = icon_256_path.to_string_lossy();
    for (desktop_name, wm_class) in [
        ("mynote-desktop.desktop", "mynote-desktop"),
        ("com.mynote.app.desktop", "com.mynote.app"),
    ] {
        let content = format!(
            "[Desktop Entry]\nType=Application\nName=myNote\nIcon={icon_str}\nStartupWMClass={wm_class}\nNoDisplay=true\n"
        );
        let _ = std::fs::write(apps_dir.join(desktop_name), content);
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn setup_global_shortcut(app: &tauri::App) {
    use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

    let enabled = {
        let state = app.state::<AppState>();
        state
            .db
            .lock()
            .ok()
            .and_then(|db| read_app_preferences(&db).ok())
            .map(|p| p.global_shortcut_enabled)
            .unwrap_or(true)
    };
    if !enabled {
        return;
    }

    let plugin = tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, _shortcut, event| {
            if event.state() == ShortcutState::Pressed {
                show_main_window(app);
                let _ = app.emit("tray-quick-note", ());
            }
        })
        .build();

    if let Err(err) = app.handle().plugin(plugin) {
        eprintln!("Warning: global shortcut plugin failed to init: {err}");
        return;
    }

    if let Err(err) = app.global_shortcut().register("CmdOrCtrl+Shift+Alt+N") {
        eprintln!("Warning: failed to register global shortcut CmdOrCtrl+Shift+Alt+N: {err}");
    }
}

fn spawn_background_sync(app_handle: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            let notify = {
                let state = app_handle.state::<AppState>();
                state.sync_notify.clone()
            };

            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(45)) => {}
                _ = notify.notified() => {
                    tokio::time::sleep(Duration::from_secs(4)).await;
                }
            }

            let state = app_handle.state::<AppState>();
            let should_sync = sync::read_sync_status(&state)
                .map(|s| s.configured && s.unlocked && s.auto_sync)
                .unwrap_or(false);

            if !should_sync {
                continue;
            }

            let emitted_progress = Arc::new(AtomicBool::new(false));
            let emitted_progress_flag = emitted_progress.clone();
            let app_for_progress = app_handle.clone();
            let cb: sync::SyncProgressCallback = Arc::new(move |ev| {
                emitted_progress_flag.store(true, Ordering::SeqCst);
                let _ = app_for_progress.emit("sync-progress", &ev);
            });
            match sync::run_background_sync_once(&state, Some(cb)).await {
                Ok(summary) => {
                    if emitted_progress.load(Ordering::SeqCst)
                        || summary.pushed > 0
                        || summary.pulled > 0
                        || summary.conflicts > 0
                        || summary.downloaded_attachments > 0
                    {
                        let _ = app_handle.emit("sync-updated", &summary);
                    }
                }
                Err(err) => {
                    let _ = app_handle.emit("sync-failed", err.to_string());
                }
            }
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_shell::init());

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        builder = builder
            .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
                show_main_window(app);
            }))
            .plugin(tauri_plugin_updater::Builder::new().build());
    }

    builder
        .register_uri_scheme_protocol(MEDIA_PROTOCOL_SCHEME, handle_media_request)
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                persist_window_bounds(window);
                if window.label() == "main" {
                    let state = window.state::<AppState>();
                    let quitting = state.is_quitting.load(Ordering::SeqCst);
                    let tray_ready = state.tray_ready.load(Ordering::SeqCst);
                    let close_to_tray = state
                        .db
                        .lock()
                        .ok()
                        .and_then(|db| read_app_preferences(&db).ok())
                        .map(|p| p.close_to_tray)
                        .unwrap_or(false);

                    if !quitting && tray_ready && close_to_tray {
                        api.prevent_close();
                        let _ = window.hide();
                        let _ = window.app_handle().emit("window-visibility", false);
                    }
                }
            }
        })
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            let attachments_dir = data_dir.join("attachments");
            std::fs::create_dir_all(&attachments_dir)?;
            let db_path = data_dir.join("mynote.db");
            let db = Database::open(&db_path)?;
            app.manage(AppState::new(db, attachments_dir));
            let _ = sync::try_auto_unlock_from_device(&app.state::<AppState>());

            #[cfg(target_os = "linux")]
            ensure_linux_desktop_icon();

            if let Some(win) = app.get_webview_window("main") {
                let icon = tauri::include_image!("icons/128x128.png");
                let _ = win.set_icon(icon);
            }

            restore_window_bounds(app);
            if let Err(err) = setup_system_tray(app) {
                eprintln!("Warning: system tray unavailable: {err}");
            }
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            setup_global_shortcut(app);

            spawn_background_sync(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_app_status,
            commands::list_notebooks,
            commands::create_notebook,
            commands::update_notebook,
            commands::delete_notebook,
            commands::list_notes,
            commands::get_note,
            commands::create_note,
            commands::merge_notes,
            commands::update_note,
            commands::trash_note,
            commands::restore_note,
            commands::delete_note_permanently,
            commands::list_tags,
            commands::create_tag,
            commands::rename_tag,
            commands::delete_tag,
            commands::set_note_tags,
            commands::list_note_revisions,
            commands::create_note_revision,
            commands::search_notes,
            #[cfg(target_os = "linux")]
            commands::read_clipboard_image,
            commands::save_attachment_bytes,
            commands::save_attachment_from_path,
            commands::list_note_attachments,
            commands::delete_attachment,
            commands::export_attachment_to_path,
            commands::cleanup_orphan_attachments,
            commands::fetch_web_page,
            commands::localize_remote_images,
            commands::get_sync_status,
            commands::check_remote_vault,
            commands::setup_cloud_vault,
            commands::login_cloud_vault,
            commands::unlock_local_vault,
            commands::lock_vault,
            commands::disconnect_cloud_sync,
            commands::set_auto_sync,
            commands::set_remember_unlock,
            commands::sync_now,
            commands::download_note_attachments,
            commands::get_pdf_ocr,
            commands::google_ocr_pdf_page,
            commands::get_google_oauth_config,
            commands::google_oauth_connect,
            commands::reauthorize_google_drive,
            commands::setup_google_drive_vault,
            commands::login_google_drive_vault,
            commands::get_app_preferences,
            commands::update_app_preferences,
            commands::set_app_lock_passcode,
            commands::clear_app_lock_passcode,
            commands::verify_app_lock_passcode,
            commands::import_upnx_backup,
            commands::import_enex_file,
            commands::detect_upnote_backups,
            commands::read_import_text_file,
            commands::read_import_pdf_bytes,
            commands::import_pdf_note,
            commands::read_pdf_attachment,
            commands::check_for_update,
            commands::install_available_update,
            commands::open_external_url,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
