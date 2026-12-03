/**
 * Tauri 后端入口库
 * 负责应用启动与插件注册
 */

// git 命令封装模块
pub mod git;
// Tauri command 处理模块
pub mod commands;
// 文件监听模块
pub mod watcher;
// 前端项目脚本、日志和构建产物目录
pub mod project_commands;

use std::sync::Mutex;

use tauri::Manager;

use watcher::WatcherState;

/// 应用启动入口
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .manage(Mutex::new(WatcherState::default()))
        .manage(project_commands::ProjectCommandsState::default())
        .invoke_handler(tauri::generate_handler![
            project_commands::project_get_command_info,
            project_commands::project_get_command_task,
            project_commands::project_attach_command_terminal,
            project_commands::project_run_command,
            project_commands::project_run_shell_command,
            project_commands::project_write_command_input,
            project_commands::project_resize_command_terminal,
            project_commands::project_stop_command,
            project_commands::project_open_dist,
            project_commands::project_open_file,
            commands::git_detect_version,
            commands::git_get_user_name,
            commands::git_is_valid_repo,
            commands::git_find_repository_root,
            commands::git_get_status,
            commands::git_get_log,
            commands::git_list_recent_commit_authors,
            commands::git_get_commit_activity,
            commands::git_get_commit_count,
            commands::git_get_working_diff,
            commands::git_get_staged_diff,
            commands::git_get_commit_diff,
            commands::git_get_commit_range_diff,
            commands::git_get_commits_diff,
            commands::git_blame_file,
            commands::git_list_branches,
            commands::git_get_branch_info,
            commands::git_list_tags,
            commands::git_get_current_branch,
            commands::git_create_branch,
            commands::git_checkout_branch,
            commands::git_stash_changes,
            commands::git_list_stashes,
            commands::git_create_stash,
            commands::git_apply_stash,
            commands::git_drop_stash,
            commands::git_show_stash,
            commands::git_create_branch_from_remote,
            commands::git_delete_branch,
            commands::git_rename_branch,
            commands::git_merge_branch,
            commands::git_set_upstream,
            commands::git_merge_continue,
            commands::git_compare_branches,
            commands::git_cherry_pick,
            commands::git_cherry_pick_continue,
            commands::git_cherry_pick_abort,
            commands::git_get_integration_undo_target,
            commands::git_undo_integration,
            commands::git_revert_continue,
            commands::git_pull,
            commands::git_fetch,
            commands::git_push,
            commands::git_push_upstream,
            commands::git_push_delete_remote,
            commands::git_fetch_branch_ff,
            commands::git_sync_branch_upstream,
            commands::git_check_conflict,
            commands::git_list_conflicted_files,
            commands::git_mark_resolved,
            commands::git_abort_operation,
            commands::git_get_operation_state,
            commands::git_add,
            commands::git_unstage,
            commands::git_add_all,
            commands::git_unstage_all,
            commands::git_discard_file,
            commands::git_discard_all,
            commands::git_commit,
            commands::git_apply_hunk,
            commands::git_cherry_pick_no_commit,
            commands::git_reset_soft,
            commands::git_check_conflict_markers,
            commands::git_reset_hard,
            watcher::watcher_start,
            watcher::watcher_stop
        ])
        .setup(|_app| {
            #[cfg(debug_assertions)]
            {
                // 开发模式自动打开 DevTools
                if let Some(window) = _app.get_webview_window("main") {
                    window.open_devtools();
                }
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("运行 Tauri 应用时出错")
        .run(|app, event| {
            // 退出应用时回收脚本进程树，日志状态随本次应用会话一起释放。
            if matches!(event, tauri::RunEvent::Exit) {
                app.state::<project_commands::ProjectCommandsState>().shutdown();
            }
        });
}
