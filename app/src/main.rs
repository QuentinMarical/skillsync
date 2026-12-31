//! Fenêtre et icône de SkillSync. La synchro planifiée reste assurée par `skillsyncw`.

#![cfg_attr(windows, windows_subsystem = "windows")]

mod commands;

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};

fn show(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn main() {
    skillsync_core::setup::refresh_path();
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show(app)))
        .invoke_handler(tauri::generate_handler![
            commands::overview,
            commands::sync_now,
            commands::skills,
            commands::deleted,
            commands::restore,
            commands::save_settings,
            commands::login,
            commands::share_lines,
            commands::share_preview,
            commands::share_publish,
        ])
        .setup(|app| {
            let sync =
                MenuItem::with_id(app, "sync", "Synchroniser maintenant", true, None::<&str>)?;
            let open = MenuItem::with_id(app, "open", "Ouvrir SkillSync", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quitter", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&sync, &open, &quit])?;
            let mut tray = TrayIconBuilder::new()
                .tooltip("SkillSync")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "sync" => {
                        show(app);
                        let _ = app.emit("sync-requested", ());
                    }
                    "open" => show(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show(tray.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            if !std::env::args().any(|a| a == "--hidden") {
                show(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Fermer la fenêtre la range près de l'horloge.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .run(tauri::generate_context!())
        .expect("impossible de démarrer SkillSync");
}
