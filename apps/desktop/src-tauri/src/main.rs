#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod linux_env;
mod state;
mod watcher;

use smartpatch_core::config::resolve_config_paths;
use state::AppState;
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

fn main() {
    // Must execute single-threaded before GTK/WebKitGTK or Tauri initialization
    linux_env::configure_webkit_environment();

    let cfg_paths = resolve_config_paths();
    let initial_cli_arg = std::env::args().nth(1);

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.show();
                let _ = win.unminimize();
                let _ = win.set_focus();
            }
            if let Some(path_arg) = argv.get(1) {
                let _ = app.emit("smartpatch://open-project-request", path_arg.clone());
            }
        }))
        .manage(AppState::new())
        .setup(move |app| {
            let mut win_builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title("SmartPatch Studio")
                .inner_size(1380.0, 880.0)
                .min_inner_size(1000.0, 640.0)
                .resizable(true);

            if let Some(webview_dir) = cfg_paths.webview_dir.clone() {
                let _ = std::fs::create_dir_all(&webview_dir);
                win_builder = win_builder.data_directory(webview_dir);
            }
            win_builder.build()?;

            if let Some(path_arg) = initial_cli_arg.clone() {
                if std::path::Path::new(&path_arg).is_dir() {
                    let _ = app.emit("smartpatch://open-project-request", path_arg);
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_workspace_snapshot,
            commands::open_project,
            commands::rescan_project,
            commands::update_file_modes,
            commands::run_auto_skeleton,
            commands::preview_file,
            commands::match_paths_query,
            commands::apply_path_query_selection,
            commands::scan_selected_secrets,
            commands::execute_bundle_action,
            commands::paste_payload_block,
            commands::remove_payload_block,
            commands::toggle_patch_item_or_block,
            commands::select_patch_items_mode,
            commands::commit_patch_queue,
            commands::copy_patch_fix_prompt,
            commands::copy_item_unified_diff,
            commands::inspect_tx_diff,
            commands::save_tx_note,
            commands::get_rewind_impact,
            commands::execute_rewind,
            commands::restore_tx_single_file,
            commands::save_project_rules,
            commands::set_theme_and_preferences,
            commands::copy_prompt_template,
            commands::open_wwtxt_folder,
            commands::read_clipboard,
            commands::get_git_modified_files,
            commands::inspect_patch_failure,
            commands::suggest_related_outlines,
        ])
        .run(tauri::generate_context!())
        .expect("error while running SmartPatch Studio");
}
