mod ai;
mod commands;
mod connection_file;
mod credentials;
mod persistence;
mod ssh;
mod updater;

use persistence::Persistence;
use rustls::crypto::ring::default_provider;
use ssh::manager::SessionManager;
use ssh::transfer::TransferManager;
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = default_provider().install_default();
    tauri::Builder::default()
        // 单例插件必须最先注册：再次启动时唤起并聚焦已运行的窗口，禁止多开
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                // 最小化时先还原，再置顶并聚焦，确保已存在实例被显示到前台
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updater::UpdateState::default())
        .manage(ai::Requests::default())
        .manage(SessionManager::default())
        .manage(TransferManager::default())
        .setup(|app| {
            app.manage(Persistence::new(
                app.path().app_data_dir()?,
                app.package_info().version.to_string(),
                app.path()
                    .download_dir()
                    .ok()
                    .and_then(|p| p.into_os_string().into_string().ok())
                    .unwrap_or_default(),
            ));
            // 启动传输进度节流推送循环
            ssh::transfer::start_progress_loop(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            ai::ai_chat,
            ai::ai_cancel,
            ai::ai_confirm_operation,
            ai::ai_save_key,
            ai::ai_read_key,
            ai::ai_delete_key,
            persistence::persistence_prepare,
            persistence::persistence_load,
            persistence::persistence_save,
            updater::updater_environment,
            updater::updater_check,
            updater::updater_download,
            updater::updater_install,
            connection_file::pick_connection_import_file,
            connection_file::save_connection_export_file,
            commands::text_editor_window_exists,
            commands::credentials_set_many,
            commands::credentials_get_connection_password,
            commands::credentials_get_connection_passphrase,
            commands::credentials_get_proxy_password,
            commands::credentials_match_many,
            commands::credentials_delete_many,
            commands::credentials_copy_many,
            commands::ssh_connect,
            commands::ssh_disconnect,
            commands::terminal_open,
            commands::terminal_write,
            commands::terminal_resize,
            commands::path_is_dir,
            commands::monitor_collect,
            commands::process_list,
            commands::process_detail,
            commands::process_terminate,
            commands::sftp_list,
            commands::sftp_home,
            commands::sftp_read,
            commands::sftp_write,
            commands::sftp_create_dir,
            commands::sftp_rename,
            commands::sftp_upload,
            commands::sftp_download,
            commands::sftp_create_archive,
            commands::sftp_extract_archive,
            commands::sftp_decompress_archive_to_tar,
            commands::sftp_remove_entries,
            commands::sftp_set_permissions,
            commands::sftp_cancel_operation,
            commands::sftp_set_sudo,
            commands::sftp_check_writable,
            commands::transfer_upload,
            commands::transfer_download,
            commands::transfer_pack_download,
            commands::transfer_list,
            commands::transfer_pause,
            commands::transfer_resume,
            commands::transfer_remove,
            commands::transfer_retry_failed,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
