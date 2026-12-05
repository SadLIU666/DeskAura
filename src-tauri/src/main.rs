#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod clipboard_watch;
mod commands;
mod desktop;
mod icons;
mod models;
mod organizer;

use crate::desktop::{
    apply_virtual_screen_bounds, configure_desktop_layer, is_desktop_surface_point,
    persist_icons_hidden_flag, recover_if_dirty_shutdown, run_watchdog_if_requested,
    set_native_desktop_icons_visible, set_window_peek_mode,
};
use crate::icons::{get_cache_file_path, load_disk_cache};
use crate::models::{AppState, HitRect};
use crate::clipboard_watch::spawn_clipboard_listener;
use crate::organizer::spawn_auto_organizer;
use notify::{RecommendedWatcher, Watcher};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, PhysicalPosition, RunEvent};
use windows::core::w;
use windows::Win32::Foundation::{BOOL, CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HWND, POINT};
use windows::Win32::System::Console::SetConsoleCtrlHandler;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, VK_RBUTTON, MOD_ALT, MOD_NOREPEAT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, PeekMessageW, MSG, PM_REMOVE, WM_HOTKEY,
};

unsafe extern "system" fn console_ctrl_handler(_ctrl_type: u32) -> BOOL {
    persist_icons_hidden_flag(false);
    set_native_desktop_icons_visible(true);
    BOOL(0)
}

fn main() {
    if run_watchdog_if_requested() {
        return;
    }

    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        persist_icons_hidden_flag(false);
        set_native_desktop_icons_visible(true);
        prev_hook(info);
    }));

    unsafe {
        let _ = SetConsoleCtrlHandler(Some(console_ctrl_handler), true);
    }

    let mutex_handle = unsafe {
        let h = CreateMutexW(None, true, w!("Local\\DeskAura_SingleInstance_Mutex"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(valid) = h {
                let _ = CloseHandle(valid);
            }
            return;
        }
        h.ok()
    };

    // 若上次被强杀/崩溃导致桌面图标仍隐藏，启动时自动恢复基线
    let _ = recover_if_dirty_shutdown();

    let hit_rects = Arc::new(Mutex::new(Vec::<HitRect>::new()));
    let hit_rects_for_thread = Arc::clone(&hit_rects);
    let is_interacting = Arc::new(AtomicBool::new(false));
    let interacting_for_thread = Arc::clone(&is_interacting);
    let is_peeking = Arc::new(AtomicBool::new(false));
    let peeking_for_thread = Arc::clone(&is_peeking);
    let peeking_for_auto = Arc::clone(&is_peeking);

    let cache_file = get_cache_file_path();
    let initial_cache = load_disk_cache(&cache_file);
    let hidden_for_auto = Arc::new(AtomicBool::new(false));

    let app = tauri::Builder::default()
        .manage(AppState {
            rects: hit_rects,
            is_interacting,
            is_peeking,
            icon_cache: Mutex::new(initial_cache),
            cache_file,
            cache_seq: std::sync::atomic::AtomicU64::new(0),
            watcher: Mutex::new(None),
            watched_paths: Mutex::new(Vec::new()),
            desktop_icons_hidden: Arc::clone(&hidden_for_auto),
        })
        .setup(move |app| {
            let window = app.get_webview_window("main").unwrap();
            apply_virtual_screen_bounds(&window);

            if let Ok(raw_hwnd) = window.hwnd() {
                configure_desktop_layer(HWND(raw_hwnd.0));
            }

            let app_handle_fs = app.handle().clone();
            let last_emit = Arc::new(Mutex::new(Instant::now() - Duration::from_secs(5)));
            if let Ok(watcher) = RecommendedWatcher::new(
                move |res: notify::Result<notify::Event>| {
                    if let Ok(ev) = res {
                        let relevant = ev.paths.iter().any(|p| {
                            p.file_name()
                                .and_then(|n| n.to_str())
                                .map(|n| !n.eq_ignore_ascii_case("desktop.ini") && !n.starts_with('.'))
                                .unwrap_or(true)
                        });
                        if !relevant {
                            return;
                        }
                        if let Ok(mut guard) = last_emit.lock() {
                            if guard.elapsed() > Duration::from_millis(450) {
                                *guard = Instant::now();
                                let _ = app_handle_fs.emit("fs-changed", ());
                            }
                        }
                    }
                },
                notify::Config::default(),
            ) {
                let state = app.state::<AppState>();
                if let Ok(mut w_guard) = state.watcher.lock() {
                    *w_guard = Some(watcher);
                };
            }

            spawn_auto_organizer(
                app.handle().clone(),
                Arc::clone(&hidden_for_auto),
                peeking_for_auto,
            );
            spawn_clipboard_listener(app.handle().clone());

            let app_handle_hk = app.handle().clone();
            let win_hk = window.clone();
            let peek_hk = Arc::clone(&peeking_for_thread);
            thread::spawn(move || unsafe {
                let _ = RegisterHotKey(HWND::default(), 1, MOD_ALT | MOD_NOREPEAT, 0x20);
                let _ = RegisterHotKey(HWND::default(), 2, MOD_ALT | MOD_NOREPEAT, 0x46);
                let _ = RegisterHotKey(HWND::default(), 3, MOD_ALT | MOD_NOREPEAT, 0x48);

                let mut msg = MSG::default();
                loop {
                    while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                        if msg.message == WM_HOTKEY {
                            match msg.wParam.0 {
                                1 => {
                                    let next = !peek_hk.load(Ordering::SeqCst);
                                    peek_hk.store(next, Ordering::SeqCst);
                                    if let Ok(raw) = win_hk.hwnd() {
                                        set_window_peek_mode(HWND(raw.0), next);
                                    }
                                    let _ = app_handle_hk.emit("peek-state", next);
                                }
                                2 => {
                                    peek_hk.store(true, Ordering::SeqCst);
                                    if let Ok(raw) = win_hk.hwnd() {
                                        set_window_peek_mode(HWND(raw.0), true);
                                    }
                                    let _ = app_handle_hk.emit("global-search", ());
                                }
                                3 => {
                                    let _ = app_handle_hk.emit("tray-action", "toggle_boxes");
                                }
                                _ => {}
                            }
                        }
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            });

            let m_peek = MenuItem::with_id(app, "peek_mode", "⚡ 顶层呼出 / 退回桌面 (Alt+Space)", true, None::<&str>)?;
            let m_toggle = MenuItem::with_id(app, "toggle_boxes", "👁️ 显示 / 隐藏盒子 (Alt+H)", true, None::<&str>)?;
            let m_arrange = MenuItem::with_id(app, "arrange_boxes", "📐 一键整齐排列", true, None::<&str>)?;
            let m_desk_icons = MenuItem::with_id(app, "toggle_desk_icons", "🖥️ 隐藏 / 恢复原桌面图标", true, None::<&str>)?;
            let m_new_file = MenuItem::with_id(app, "new_file", "📝 在「新建文件」中新建文本文档", true, None::<&str>)?;
            let m_open_bundle = MenuItem::with_id(app, "open_bundle", "📂 打开「新建文件」文件夹", true, None::<&str>)?;
            let m_quit = MenuItem::with_id(app, "quit", "✕ 退出 DeskAura", true, None::<&str>)?;
            let tray_menu = Menu::with_items(
                app,
                &[&m_peek, &m_toggle, &m_arrange, &m_desk_icons, &m_new_file, &m_open_bundle, &m_quit],
            )?;

            let _tray = TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip("DeskAura 桌面整理 (Alt+Space 随时呼出)")
                .menu(&tray_menu)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "peek_mode" => {
                        let state = app.state::<AppState>();
                        let next = !state.is_peeking.load(Ordering::SeqCst);
                        state.is_peeking.store(next, Ordering::SeqCst);
                        if next {
                            if let Ok(mut guard) = state.rects.lock() {
                                guard.clear();
                            }
                        }
                        if let Some(win) = app.get_webview_window("main") {
                            if let Ok(raw) = win.hwnd() {
                                set_window_peek_mode(HWND(raw.0), next);
                            }
                        }
                        let _ = app.emit("peek-state", next);
                    }
                    "toggle_boxes" => {
                        let _ = app.emit("tray-action", "toggle_boxes");
                    }
                    "arrange_boxes" => {
                        let _ = app.emit("tray-action", "arrange_boxes");
                    }
                    "toggle_desk_icons" => {
                        let state = app.state::<AppState>();
                        let next = !state.desktop_icons_hidden.load(Ordering::SeqCst);
                        state.desktop_icons_hidden.store(next, Ordering::SeqCst);
                        persist_icons_hidden_flag(next);
                        set_native_desktop_icons_visible(!next);
                        let _ = app.emit("desktop-icons-state", next);
                    }
                    "new_file" => {
                        let _ = app.emit("tray-action", "new_file");
                    }
                    "open_bundle" => {
                        let _ = app.emit("tray-action", "open_bundle");
                    }
                    "quit" => {
                        persist_icons_hidden_flag(false);
                        set_native_desktop_icons_visible(true);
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
                        let _ = tray.app_handle().emit("tray-action", "toggle_boxes");
                    }
                })
                .build(app)?;

            let win_clone = window.clone();
            let app_handle_ctx = app.handle().clone();
            thread::spawn(move || {
                let mut last_ignore = win_clone.set_ignore_cursor_events(true).is_ok();
                let mut right_down = false;

                loop {
                    thread::sleep(Duration::from_millis(24));

                    let rbutton = unsafe { (GetAsyncKeyState(VK_RBUTTON.0 as i32) as u16 & 0x8000) != 0 };
                    let right_pressed = rbutton && !right_down;
                    right_down = rbutton;

                    if interacting_for_thread.load(Ordering::SeqCst) {
                        if last_ignore {
                            if win_clone.set_ignore_cursor_events(false).is_ok() {
                                last_ignore = false;
                            }
                        }
                        continue;
                    }

                    let mut pt = POINT::default();
                    if unsafe { GetCursorPos(&mut pt).is_err() } {
                        continue;
                    }

                    let scale = win_clone.scale_factor().unwrap_or(1.0);
                    let win_pos = win_clone
                        .outer_position()
                        .unwrap_or(PhysicalPosition::new(0, 0));
                    let rel_x = (pt.x - win_pos.x) as f64 / scale;
                    let rel_y = (pt.y - win_pos.y) as f64 / scale;

                    let is_over_ui = if let Ok(rects) = hit_rects_for_thread.lock() {
                        rects.iter().any(|r| {
                            rel_x >= r.x
                                && rel_x <= r.x + r.width
                                && rel_y >= r.y
                                && rel_y <= r.y + r.height
                        })
                    } else {
                        false
                    };

                    if right_pressed && !is_over_ui {
                        let own_hwnd = win_clone
                            .hwnd()
                            .map(|h| HWND(h.0))
                            .unwrap_or_default();
                        if is_desktop_surface_point(pt, own_hwnd) {
                            let _ = app_handle_ctx.emit(
                                "blank-context-menu",
                                json!({ "x": rel_x, "y": rel_y }),
                            );
                        }
                    }

                    let should_ignore = !is_over_ui;
                    if should_ignore != last_ignore {
                        if win_clone.set_ignore_cursor_events(should_ignore).is_ok() {
                            last_ignore = should_ignore;
                        }
                    }
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_desktop_items,
            commands::get_folder_items,
            commands::pick_folder,
            commands::open_item,
            commands::open_as_admin,
            commands::rename_item,
            commands::trash_item,
            commands::reveal_in_explorer,
            commands::move_item_to_folder,
            commands::export_config_json,
            commands::import_config_json,
            commands::toggle_native_desktop_icons,
            commands::get_native_desktop_icons_hidden,
            commands::set_peek_mode,
            commands::get_autostart,
            commands::set_autostart,
            commands::watch_directories,
            commands::update_hit_rects,
            commands::set_interacting,
            commands::focus_window,
            commands::clear_icon_cache,
            commands::create_new_file_folder,
            commands::check_bundle_folder,
            commands::set_clipboard_watch,
            commands::write_clipboard_text,
            commands::save_note_to_bundle,
            commands::quit_app
        ])
        .build(tauri::generate_context!())
        .expect("error while building DeskAura");

    app.run(move |_app_handle, event| {
        if let RunEvent::Exit = event {
            persist_icons_hidden_flag(false);
            set_native_desktop_icons_visible(true);
            unsafe {
                let _ = UnregisterHotKey(HWND::default(), 1);
                let _ = UnregisterHotKey(HWND::default(), 2);
                let _ = UnregisterHotKey(HWND::default(), 3);
                if let Some(h) = mutex_handle {
                    let _ = CloseHandle(h);
                }
            }
        }
    });
}
