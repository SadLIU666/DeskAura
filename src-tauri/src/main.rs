#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod clipboard_watch;
mod commands;
mod desktop;
mod diag;
mod file_actions;
mod hotkeys;
mod icons;
mod models;
mod mouse_hook;
mod organizer;
mod pinyin;
mod search_index;
mod shortcut;
mod single_instance;
mod uri_schemes;
mod util;

use crate::clipboard_watch::spawn_clipboard_listener;
use crate::desktop::{
    apply_virtual_screen_bounds, configure_desktop_layer, persist_icons_hidden_flag,
    recover_if_dirty_shutdown, run_watchdog_if_requested, set_native_desktop_icons_visible,
    set_window_peek_mode,
};
use crate::models::{AppState, HitRect};
use crate::mouse_hook::spawn_mouse_layer;
use crate::organizer::spawn_auto_organizer;
use notify::{RecommendedWatcher, Watcher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, RunEvent, WindowEvent};
use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, GetLastError, BOOL, ERROR_ALREADY_EXISTS, HWND};
use windows::Win32::System::Console::SetConsoleCtrlHandler;
use windows::Win32::System::Threading::CreateMutexW;

unsafe extern "system" fn console_ctrl_handler(_ctrl_type: u32) -> BOOL {
    persist_icons_hidden_flag(false);
    set_native_desktop_icons_visible(true);
    BOOL(0)
}

/// 预览模式：用普通窗口加载界面，不铺满桌面、不置底、不挂钩子、不隐藏原生图标。
/// 仅供开发时看布局，可用 DESKAURA_PREVIEW=1 启动，完全不影响正在使用的桌面。
pub fn is_preview_mode() -> bool {
    std::env::var("DESKAURA_PREVIEW")
        .map(|v| v != "0" && !v.is_empty())
        .unwrap_or(false)
}

fn main() {
    if run_watchdog_if_requested() {
        return;
    }

    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // 预览模式绝不碰桌面图标状态，避免关掉预览时正式实例的隐藏状态被打乱
        if !is_preview_mode() {
            persist_icons_hidden_flag(false);
            set_native_desktop_icons_visible(true);
        }
        prev_hook(info);
    }));

    unsafe {
        let _ = SetConsoleCtrlHandler(Some(console_ctrl_handler), true);
    }

    let preview_mode = is_preview_mode();
    let mutex_handle = unsafe {
        let h = if preview_mode {
            // 预览实例使用独立互斥体，可与正式实例并存
            CreateMutexW(None, true, w!("Local\\DeskAura_Preview_Mutex"))
        } else {
            CreateMutexW(None, true, w!("Local\\DeskAura_SingleInstance_Mutex"))
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(valid) = h {
                let _ = CloseHandle(valid);
            }
            // 不静默退出：让已在运行的那个实例把设置窗口亮出来
            single_instance::signal_running_instance();
            return;
        }
        h.ok()
    };

    // 若上次被强杀/崩溃导致桌面图标仍隐藏，启动时自动恢复基线（预览模式不参与）
    if !preview_mode {
        let _ = recover_if_dirty_shutdown();
    }

    diag::log(
        "main",
        format!(
            "启动 v{}，预览模式={}",
            env!("CARGO_PKG_VERSION"),
            preview_mode
        ),
    );

    let hit_rects = Arc::new(Mutex::new(Vec::<HitRect>::new()));
    let hit_rects_for_thread = Arc::clone(&hit_rects);
    let is_interacting = Arc::new(AtomicBool::new(false));
    let interacting_for_thread = Arc::clone(&is_interacting);
    let is_peeking = Arc::new(AtomicBool::new(false));
    let peeking_for_thread = Arc::clone(&is_peeking);
    let peeking_for_auto = Arc::clone(&is_peeking);

    let hidden_for_auto = Arc::new(AtomicBool::new(false));
    let auto_enabled = Arc::new(AtomicBool::new(true));
    let search_index = search_index::SearchIndex::start();
    let search_for_fs = search_index.clone();

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        // 图标 / 剪贴板缩略图走自定义协议：页面只拿短 URL，图片本体由后端按需读盘，
        // WebView2 自己缓存 —— 不再把 base64 塞进 JS 堆
        .register_asynchronous_uri_scheme_protocol("icon", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            // 请求体在 WebView 的回调线程上处理，抽取 / 读盘都放到阻塞线程池，
            // 丢掉 JoinHandle 即表示「不等结果」，任务照样跑完
            drop(tauri::async_runtime::spawn_blocking(move || {
                responder.respond(uri_schemes::handle_icon(&app, &request));
            }));
        })
        .register_asynchronous_uri_scheme_protocol("clipimg", |_ctx, request, responder| {
            drop(tauri::async_runtime::spawn_blocking(move || {
                responder.respond(uri_schemes::handle_clipimg(&request));
            }));
        })
        .manage(AppState {
            rects: hit_rects,
            is_interacting,
            is_peeking,
            allowed_icon_roots: Mutex::new(Vec::new()),
            search_index,
            icon_gen: std::sync::atomic::AtomicU64::new(0),
            watcher: Mutex::new(None),
            watched_paths: Mutex::new(Vec::new()),
            desktop_icons_hidden: Arc::clone(&hidden_for_auto),
            auto_organize: Arc::clone(&auto_enabled),
            modal_foreground: Arc::new(AtomicBool::new(false)),
            system_dialog_open: Arc::new(AtomicBool::new(false)),
        })
        .setup(move |app| {
            // 主窗口由 tauri.conf.json 声明，正常一定存在；缺失属于配置错误，
            // 与其在这里 panic 出一堆无上下文的回溯，不如给出可读的启动错误。
            let Some(window) = app.get_webview_window("main") else {
                return Err("主窗口 main 未创建，请检查 tauri.conf.json".into());
            };
            let preview = is_preview_mode();

            // 图标缓存清理放后台线程：删超龄 / 超量的 PNG 和旧版遗留的 base64 JSON 缓存
            std::thread::spawn(crate::icons::prune_icon_cache_dir);

            if !preview {
                // 老版本可能把调试版注册成了自启动（开机就会弹黑窗口），启动时纠正一次
                commands::heal_stale_autostart();

                // 后续实例启动时通过命名管道送来激活信号，在这里把设置窗口亮出来
                single_instance::spawn_activation_listener(app.handle().clone());

                // 启动时把桌面快捷方式图标显式绑定到当前 exe，并刷新 Shell 图标缓存。
                // 放在独立线程里做，COM 初始化不会干扰主线程，失败也不阻塞启动。
                std::thread::spawn(|| {
                    std::thread::sleep(Duration::from_millis(800));
                    let _ = crate::shortcut::refresh_deskaura_shortcuts();
                });
            }

            if preview {
                // 普通窗口：带边框、固定尺寸、可正常点击，不参与桌面层级
                let _ = window.set_decorations(true);
                let _ = window.set_always_on_bottom(false);
                let _ = window.set_skip_taskbar(false);
                let _ = window.set_size(tauri::LogicalSize::new(1000.0, 720.0));
                let _ = window.set_position(tauri::LogicalPosition::new(180.0, 90.0));
                let _ = window.set_title("DeskAura 预览（不影响桌面）");
                // 默认「安静启动」：不抢焦点、直接最小化，屏幕中间不会弹出任何东西，
                // 只在任务栏留一个条目；需要肉眼看界面时再设 DESKAURA_PREVIEW_SHOW=1
                let show_window = std::env::var("DESKAURA_PREVIEW_SHOW")
                    .map(|v| v != "0" && !v.is_empty())
                    .unwrap_or(false);
                if show_window {
                    let _ = window.set_focus();
                } else {
                    // 挪到屏幕外的不可见区域：渲染照常跑（可自检），但用户看不见窗口
                    let _ = window.set_skip_taskbar(true);
                    let _ = window.set_position(tauri::LogicalPosition::new(-4000.0, -4000.0));
                }
                // 给前端打一个预览标记，前端会把渲染结果写进窗口标题，
                // 这样开发时不用把窗口摆到屏幕上也能确认界面是否正常渲染
                let w_probe = window.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(1500));
                    let _ = w_probe.eval("window.__DESKAURA_PREVIEW__ = true;");
                });
            } else {
                apply_virtual_screen_bounds(&window);

                if let Ok(raw_hwnd) = window.hwnd() {
                    configure_desktop_layer(HWND(raw_hwnd.0));
                }
            }

            let app_handle_fs = app.handle().clone();
            let (fs_tx, fs_rx) = mpsc::channel::<()>();
            // 文件系统通知用「尾部触发」：等事件流静默 320ms 后才发一次 fs-changed。
            // 不能用固定节流 —— 下载/保存的收尾动作（.crdownload 改名、写入完成）往往
            // 紧跟在第一个事件之后几百毫秒内，节流会把这最后一次丢掉，界面就停在旧状态。
            std::thread::spawn(move || loop {
                if fs_rx.recv().is_err() {
                    return;
                }
                while fs_rx.recv_timeout(Duration::from_millis(320)).is_ok() {}
                let _ = app_handle_fs.emit("fs-changed", ());
            });
            let search_for_watcher = search_for_fs.clone();
            if let Ok(watcher) = RecommendedWatcher::new(
                move |res: notify::Result<notify::Event>| {
                    if let Ok(ev) = res {
                        for p in &ev.paths {
                            search_for_watcher.note_fs_event(p);
                        }
                        let relevant = ev.paths.iter().any(|p| {
                            p.file_name()
                                .and_then(|n| n.to_str())
                                .map(|n| {
                                    !n.eq_ignore_ascii_case("desktop.ini") && !n.starts_with('.')
                                })
                                .unwrap_or(true)
                        });
                        if relevant {
                            // 只记账不通知：由下方线程在事件流静默后统一发一次
                            let _ = fs_tx.send(());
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

            if !preview {
                spawn_auto_organizer(
                    app.handle().clone(),
                    Arc::clone(&hidden_for_auto),
                    peeking_for_auto,
                    Arc::clone(&auto_enabled),
                );
                spawn_clipboard_listener(app.handle().clone());

                // 可自定义全局热键（默认 Alt+Space / Alt+F / Alt+H）
                hotkeys::spawn_hotkey_layer(
                    app.handle().clone(),
                    window.clone(),
                    Arc::clone(&peeking_for_thread),
                );

                // 事件驱动的鼠标穿透 / 桌面空白右键检测（WH_MOUSE_LL 钩子）
                spawn_mouse_layer(
                    app.handle().clone(),
                    window.clone(),
                    Arc::clone(&hit_rects_for_thread),
                    Arc::clone(&interacting_for_thread),
                    Arc::clone(&peeking_for_thread),
                );
            }

            // 设置窗口：点关闭时隐藏而非销毁，二次打开秒开
            if let Some(settings_win) = app.get_webview_window("settings") {
                let sw_clone = settings_win.clone();
                settings_win.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = sw_clone.hide();
                    }
                });
            }

            let m_settings =
                MenuItem::with_id(app, "open_settings", "⚙ 打开设置", true, None::<&str>)?;
            let m_peek = MenuItem::with_id(
                app,
                "peek_mode",
                "⚡ 顶层呼出 / 退回桌面",
                true,
                None::<&str>,
            )?;
            let m_toggle = MenuItem::with_id(
                app,
                "toggle_boxes",
                "👁️ 显示 / 隐藏盒子",
                true,
                None::<&str>,
            )?;
            let m_arrange =
                MenuItem::with_id(app, "arrange_boxes", "📐 一键整齐排列", true, None::<&str>)?;
            let m_desk_icons = MenuItem::with_id(
                app,
                "toggle_desk_icons",
                "🖥️ 隐藏 / 恢复原桌面图标",
                true,
                None::<&str>,
            )?;
            let m_new_text =
                MenuItem::with_id(app, "new_text", "📄 新建文本文档", true, None::<&str>)?;
            let m_new_folder =
                MenuItem::with_id(app, "new_folder", "📁 新建文件夹", true, None::<&str>)?;
            let m_open_bundle = MenuItem::with_id(
                app,
                "open_bundle",
                "📂 打开「新建文件」文件夹",
                true,
                None::<&str>,
            )?;
            let m_quit = MenuItem::with_id(app, "quit", "✕ 退出 DeskAura", true, None::<&str>)?;
            let tray_menu = Menu::with_items(
                app,
                &[
                    &m_settings,
                    &m_peek,
                    &m_toggle,
                    &m_arrange,
                    &m_desk_icons,
                    &m_new_text,
                    &m_new_folder,
                    &m_open_bundle,
                    &m_quit,
                ],
            )?;

            // 默认窗口图标在个别精简镜像 / 资源打包异常时可能缺失；
            // 托盘图标是可选装饰，缺了就退化为无图标托盘，绝不能让启动 panic。
            let mut tray_builder =
                TrayIconBuilder::new().tooltip("DeskAura 桌面整理 (点击图标打开设置)");
            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            let _tray = tray_builder
                .menu(&tray_menu)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open_settings" => {
                        if let Some(sw) = app.get_webview_window("settings") {
                            let _ = sw.unminimize();
                            let _ = sw.show();
                            let _ = sw.set_focus();
                        }
                    }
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
                    "new_text" => {
                        let _ = app.emit("create-desktop-item", "text");
                    }
                    "new_folder" => {
                        let _ = app.emit("create-desktop-item", "folder");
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
                        // 点击托盘图标打开设置窗口
                        let handle = tray.app_handle();
                        if let Some(sw) = handle.get_webview_window("settings") {
                            let _ = sw.unminimize();
                            let _ = sw.show();
                            let _ = sw.set_focus();
                        }
                    }
                })
                .build(app)?;

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_desktop_items,
            commands::get_folder_items,
            commands::search_all,
            commands::pick_folder,
            commands::open_item,
            commands::open_as_admin,
            commands::rename_item,
            commands::trash_item,
            commands::delete_item_permanent,
            commands::reveal_in_explorer,
            commands::move_item_to_folder,
            commands::find_move_conflict,
            file_actions::copy_files_to_clipboard,
            file_actions::get_clipboard_files,
            file_actions::paste_clipboard_files,
            file_actions::copy_text_file_content,
            file_actions::show_item_properties,
            file_actions::print_item,
            file_actions::open_with_notepad,
            file_actions::set_desktop_wallpaper,
            file_actions::extract_archive,
            commands::export_config_json,
            commands::import_config_json,
            commands::toggle_native_desktop_icons,
            commands::get_native_desktop_icons_hidden,
            commands::set_peek_mode,
            commands::set_modal_foreground,
            commands::get_autostart,
            commands::set_autostart,
            commands::watch_directories,
            commands::update_hit_rects,
            commands::set_context_menu_open,
            commands::set_interacting,
            commands::show_native_desktop_menu_at_cursor,
            commands::refresh_shortcut_icons,
            commands::focus_window,
            commands::clear_icon_cache,
            commands::create_new_file_folder,
            commands::create_desktop_item,
            commands::check_bundle_folder,
            commands::set_clipboard_watch,
            commands::write_clipboard_text,
            clipboard_watch::write_clipboard_image_file,
            clipboard_watch::list_clip_image_names,
            commands::save_note_to_bundle,
            commands::open_settings_window,
            commands::set_auto_organize,
            commands::get_auto_organize,
            commands::get_app_version,
            commands::get_wallpaper_tint,
            commands::save_app_state_atomic,
            commands::load_app_state_atomic,
            commands::save_widgets_state_atomic,
            commands::check_update,
            commands::install_update,
            commands::uninstall_available,
            commands::uninstall_app,
            commands::notify_todo,
            commands::quit_app,
            diag::export_diag_log,
            diag::log_perf,
            hotkeys::get_hotkeys,
            hotkeys::set_hotkeys,
            hotkeys::reset_hotkeys
        ])
        .build(tauri::generate_context!())
        .expect("error while building DeskAura");

    app.run(move |_app_handle, event| {
        if let RunEvent::Exit = event {
            if !is_preview_mode() {
                persist_icons_hidden_flag(false);
                set_native_desktop_icons_visible(true);
                mouse_hook::unhook_mouse_hook();
            }
            unsafe {
                if let Some(h) = mutex_handle {
                    let _ = CloseHandle(h);
                }
            }
        }
    });
}
