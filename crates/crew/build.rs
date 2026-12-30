use std::path::Path;
use std::process::Command;
use tauri_build::{AppManifest, Attributes};

fn main() {
    build_frontend();
    tauri_build::try_build(
        Attributes::new().app_manifest(AppManifest::new().commands(&[
            "list_agents",
            "send_message",
            "hold_message",
            "cancel_held",
            "stop_agent",
            "cancel_queued",
            "edit_queued",
            "send_queued",
            "approve_agent",
            "answer_choice",
            "undo_answer",
            "send_held_now",
            "login_start",
            "login_input",
            "login_cancel",
            "login_screen",
            "snooze_choice",
            "hand_off_choice",
            "secret_answer",
            "secret_list",
            "secret_forget",
            "secret_update",
            "secret_put",
            "account_put",
            "account_forget",
            "account_pick_forget",
            "sweep_find",
            "sweep_mask",
            "sweep_cancel",
            "sweep_open",
            "site_icon",
            "tell_message",
            "get_snapshot",
            "get_messages",
            "picture_quotes",
            "forwards",
            "bookmarks",
            "set_bookmark",
            "get_messages_page",
            "daemon_ping",
            "note_ui_error",
            "reset_agent",
            "set_agent",
            "set_agent_cli",
            "add_agent",
            "clone_agent",
            "remove_agent",
            "set_avatar",
            "clear_avatar",
            "add_routine",
            "remove_routine",
            "set_routine_enabled",
            "run_routine",
            "edit_routine",
            "list_routine_runs",
            "get_shared_memory",
            "set_shared_memory",
            "get_group_memory",
            "set_group_memory",
            "remove_group_memory",
            "list_groups",
            "set_groups",
            "create_group",
            "set_group_lead",
            "archive_group",
            "list_archived_groups",
            "archived_mention_names",
            "restore_group",
            "delete_archived_group",
            "archive_bot",
            "restore_bot",
            "delete_archived_bot",
            "get_sub_cleanup",
            "set_sub_cleanup",
            "keep_sub_bot",
            "plan_usage",
            "refresh_plan_usage",
            "list_models",
            "get_fallback_ais",
            "get_fallback_standings",
            "set_fallback_ais",
            "list_templates",
            "save_template",
            "remove_template",
            "search_crew",
            "list_skills",
            "lookup_skill",
            "save_skill",
            "remove_skill",
            "save_upload",
            "save_paste",
            "save_to_downloads",
            "peek_pending_focus",
            "take_pending_focus",
            "read_text_file",
            "file_stamp",
            "locate_file",
            "resolve_file",
            "reveal_path",
            "trash_file",
            "file_locks",
            "set_file_lock",
            "open_path",
            "open_url",
            "pick_folder",
            "path_kinds",
            "file_states",
            "media_paths",
            "storage_files",
            "get_chat_retention",
            "preview_chat_retention",
            "set_chat_retention",
            "link_states",
            "get_pins",
            "set_pin",
            "clear_pins",
            "get_archive_drops",
            "archive_items",
            "drop_archive_items",
            "feedback_get",
            "feedback_rate",
            "feedback_lesson_put",
            "feedback_lesson_pin",
            "feedback_lesson_remove",
            "feedback_lesson_restore",
            "feedback_reads",
            "get_read_marks",
            "mark_read",
            "set_dock_badge",
            "relaunch_app",
            "set_locale",
            "set_notifications",
            "set_lead_only_notify",
            "set_push_skip_watching",
            "get_notify_prefs",
            "set_answer_hold",
            "get_answer_hold",
            "set_next_suggest",
            "get_next_suggest",
            "set_user_name",
            "set_display_prefs",
            "get_display_prefs",
            "list_nerd_fonts",
            "set_escape_layer",
            "scroll_phases",
            "remote_probe",
            "remote_join",
            "remote_list",
            "remote_set",
            "remote_leave",
            "team_memory_get",
            "team_memory_set",
            "reserve_agent_ids",
            "mobile_status",
            "mobile_set",
            "mobile_pair",
            "mobile_revoke",
            "mobile_device_push",
            "mobile_set_https",
            "mobile_password",
            "set_window_active",
        ])),
    )
    .expect("failed to run tauri build");
}

fn build_frontend() {
    let ui = Path::new("ui");
    let debug = std::env::var("PROFILE").ok().as_deref() == Some("debug");
    println!("cargo:rerun-if-changed=ui/package.json");
    println!("cargo:rerun-if-changed=ui/package-lock.json");
    println!("cargo:rerun-if-changed=ui/vite.config.ts");
    println!("cargo:rerun-if-changed=ui/tsconfig.json");
    if debug {
        // UI edits are served by Vite HMR; do not rebuild dist on every src change.
        println!("cargo:rerun-if-changed=ui/dist/index.html");
    } else {
        println!("cargo:rerun-if-changed=ui/src");
        println!("cargo:rerun-if-changed=ui/index.html");
    }

    if std::env::var_os("SKIP_UI_BUILD").is_some() {
        let dist = ui.join("dist/index.html");
        if !dist.exists() {
            panic!("SKIP_UI_BUILD set but {} is missing", dist.display());
        }
        return;
    }

    if debug && ui.join("dist/index.html").exists() {
        return;
    }

    if !ui.join("package.json").exists() {
        panic!("React UI package.json missing at {}", ui.display());
    }
    if !ui.join("package-lock.json").exists() {
        panic!("package-lock.json missing at {}; npm ci needs it", ui.display());
    }

    npm(ui, &["ci"]);
    npm(ui, &["run", "build"]);

    let dist = ui.join("dist/index.html");
    if !dist.exists() {
        panic!("Vite build did not produce {}", dist.display());
    }
}

fn npm(dir: &Path, args: &[&str]) {
    // This runs on the machine that builds, and on Windows npm is a `.cmd`
    // file, which `Command` does not find under the bare name.
    let program = if cfg!(windows) { "npm.cmd" } else { "npm" };
    let mut cmd = Command::new(program);
    cmd.args(args).current_dir(dir).env("CI", "true");
    let status = cmd
        .status()
        .unwrap_or_else(|err| panic!("failed to run npm {}: {err}", args.join(" ")));
    if !status.success() {
        panic!("npm {} failed with {status}", args.join(" "));
    }
}
