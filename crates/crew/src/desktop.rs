//! Tauri commands for the desktop window.
//!
//! A command declared `#[tauri::command]` runs on the main thread, so anything
//! that waits — a daemon round-trip, a daemon start, a child process — freezes
//! the window for as long as it takes. Those are declared
//! `#[tauri::command(async)]` instead, which hands them to a worker. See the
//! test at the bottom of this file, which holds the rule.

use std::sync::Mutex;

use tauri::Manager;

use crate::client;
use crate::config::{
    empty_to_none, resolve_add_cmd, unique_agent_id, AgentCli, AvatarShape, Effort,
};
use crate::groups::SidebarGroup;
use crate::protocol::{SkillUse, AgentInfo, ChatMessage, CloneParts, Event, Request};

fn parse_effort(effort: Option<String>) -> Result<Option<Effort>, String> {
    match effort.as_deref().map(str::trim) {
        None | Some("") => Ok(None),
        Some(name) => Effort::parse(name).map(Some).ok_or_else(|| {
            let all: Vec<&str> = Effort::ALL.iter().map(|e| e.as_str()).collect();
            format!("effort must be one of {} (got {name})", all.join(", "))
        }),
    }
}

fn parse_shape(shape: Option<String>) -> Result<Option<AvatarShape>, String> {
    match shape.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) => AvatarShape::from_key(s)
            .map(Some)
            .map_err(|e| e.to_string()),
    }
}

// Off the main thread: `grok models` is a subprocess, and the picker asks
// for every CLI each time it opens.
#[tauri::command(async)]
pub(crate) fn list_models(cli: String) -> Result<crate::models::ModelList, String> {
    if cli.trim().eq_ignore_ascii_case("custom") {
        return Ok(crate::models::ModelList {
            installed: true,
            ..crate::models::ModelList::default()
        });
    }
    let cli = AgentCli::from_key(&cli).map_err(|e| e.to_string())?;
    crate::models::list_models(cli).map_err(|e| e.to_string())
}

/// The default AI and the ones a turn falls back to, in order. None until
/// the window first saves it, so the old single default can move in.
#[tauri::command]
pub(crate) fn get_fallback_ais() -> Option<Vec<crate::fallback::Candidate>> {
    crate::fallback::load()
}

/// Crew's templates, then the user's, in the app's language.
#[tauri::command]
pub(crate) fn list_templates() -> Vec<crate::templates::Template> {
    crate::templates::list(crate::paths::locale() == "en")
}

/// Returns it as saved, with its id when it is new.
#[tauri::command]
pub(crate) fn save_template(
    template: crate::templates::Template,
) -> Result<crate::templates::Template, String> {
    crate::templates::save(template).map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn remove_template(id: String) -> Result<(), String> {
    crate::templates::remove(id.trim()).map_err(|e| e.to_string())
}

/// Which AIs on that list are out of their limit or on a refused key, in the
/// list's order. Empty when the daemon cannot be asked.
#[tauri::command(async)]
pub(crate) fn get_fallback_standings() -> Vec<crate::fallback::Standing> {
    match client::rpc(Request::FallbackStandings) {
        Ok(Event::FallbackStandings { list }) => list,
        _ => Vec::new(),
    }
}

#[tauri::command]
pub(crate) fn set_fallback_ais(list: Vec<crate::fallback::Candidate>) -> Result<(), String> {
    crate::fallback::save(&list).map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub(crate) fn list_agents() -> Result<Vec<AgentInfo>, String> {
    client::ensure_daemon().map_err(|e| e.to_string())?;
    match client::rpc(Request::List) {
        Ok(Event::Agents { mut agents, .. }) => {
            for a in &mut agents {
                a.avatar = crate::avatar::data_url_for(a.avatar.as_deref());
            }
            Ok(agents)
        }
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn send_message(
    agent: String,
    text: String,
    steer: bool,
    keep_order: Option<bool>,
    id: Option<String>,
    skills: Option<Vec<SkillUse>>,
) -> Result<(), String> {
    match client::rpc(Request::Send {
        agent,
        text,
        steer,
        keep_order: keep_order.unwrap_or(false),
        id,
        skills: skills.unwrap_or_default(),
    }) {
        Ok(Event::Ok) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// Keep a line for a sleeping bot, to send once its AI's limit is over.
#[tauri::command(async)]
pub(crate) fn hold_message(
    agent: String,
    text: String,
    id: Option<String>,
    skills: Option<Vec<SkillUse>>,
) -> Result<(), String> {
    match client::rpc(Request::HoldSend { agent, text, id, skills: skills.unwrap_or_default() }) {
        Ok(Event::Ok) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// Take back a line held for a sleeping bot.
#[tauri::command(async)]
pub(crate) fn cancel_held(agent: String, id: String) -> Result<(), String> {
    match client::rpc(Request::CancelHeld { agent, id }) {
        Ok(Event::Ok) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn stop_agent(agent: String) -> Result<(), String> {
    match client::rpc(Request::Interrupt { agent }) {
        Ok(Event::Ok) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn snooze_choice(
    agent: String,
    message_id: String,
    until: Option<u64>,
    when: String,
) -> Result<(), String> {
    match client::rpc(Request::SnoozeChoice {
        agent,
        message_id,
        until,
        when,
    }) {
        Ok(Event::Ok) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn hand_off_choice(
    agent: String,
    message_id: String,
    to: String,
    note: String,
) -> Result<(), String> {
    match client::rpc(Request::HandOffChoice {
        agent,
        message_id,
        to,
        note,
    }) {
        Ok(Event::Ok) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

fn login_ok(req: Request) -> Result<(), String> {
    match client::rpc(req) {
        Ok(Event::Ok) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn login_start(agent: String) -> Result<(), String> {
    login_ok(Request::LoginStart { agent })
}

#[tauri::command(async)]
pub(crate) fn login_input(agent: String, data: String) -> Result<(), String> {
    login_ok(Request::LoginInput { agent, data })
}

#[tauri::command(async)]
pub(crate) fn login_cancel(agent: String) -> Result<(), String> {
    login_ok(Request::LoginCancel { agent })
}

/// A login's screen and state. It is drawn, never stored.
#[derive(serde::Serialize)]
pub(crate) struct LoginScreen {
    cli: String,
    text: String,
    state: String,
    step: String,
}

#[tauri::command(async)]
pub(crate) fn login_screen(agent: String) -> Result<LoginScreen, String> {
    match client::rpc(Request::LoginScreen { agent }) {
        Ok(Event::LoginScreen { cli, text, state, step }) => Ok(LoginScreen { cli, text, state, step }),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn send_held_now(agent: String, message_id: String) -> Result<(), String> {
    match client::rpc(Request::SendHeldNow { agent, message_id }) {
        Ok(Event::Ok) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn undo_answer(agent: String, message_id: String) -> Result<(), String> {
    match client::rpc(Request::UndoAnswer { agent, message_id }) {
        Ok(Event::Ok) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn cancel_queued(agent: String, message_id: String) -> Result<(), String> {
    match client::rpc(Request::CancelQueued { agent, message_id }) {
        Ok(Event::Ok) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn send_queued(agent: String, message_id: String) -> Result<(), String> {
    match client::rpc(Request::SendQueued { agent, message_id }) {
        Ok(Event::Ok) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn edit_queued(
    agent: String,
    message_id: String,
    text: String,
    skills: Option<Vec<SkillUse>>,
) -> Result<(), String> {
    match client::rpc(Request::EditQueued {
        agent,
        message_id,
        text,
        skills: skills.unwrap_or_default(),
    }) {
        Ok(Event::Ok) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn approve_agent(agent: String, allow: bool, always: bool) -> Result<(), String> {
    match client::rpc(Request::Approve {
        agent,
        allow,
        always,
    }) {
        Ok(Event::Ok) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[allow(clippy::too_many_arguments)]
#[tauri::command(async)]
pub(crate) fn answer_choice(
    agent: String,
    message_id: String,
    answers: Vec<Vec<String>>,
    closed: bool,
    set_aside: Option<bool>,
    note: Option<String>,
    values: Option<Vec<Vec<String>>>,
    others: Option<Vec<String>>,
    attachments: Option<Vec<Vec<String>>>,
    attachment_names: Option<Vec<Vec<String>>>,
    spawn: Option<Vec<crate::protocol::SpawnPick>>,
) -> Result<(), String> {
    match client::rpc(Request::AnswerChoice {
        agent,
        message_id,
        answers,
        values: values.unwrap_or_default(),
        others: others.unwrap_or_default(),
        closed,
        set_aside: set_aside.unwrap_or(false),
        note: note.unwrap_or_default(),
        attachments: attachments.unwrap_or_default(),
        attachment_names: attachment_names.unwrap_or_default(),
        spawn: spawn.unwrap_or_default(),
    }) {
        Ok(Event::Ok) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// The secrets and accounts, names and login ids only (docs/design/secrets.md).
#[derive(serde::Serialize)]
pub(crate) struct SecretsView {
    secrets: Vec<crate::secrets::SecretInfo>,
    accounts: Vec<crate::secrets::AccountInfo>,
    picks: Vec<crate::account_pick::AccountPick>,
}

fn secret_ok(ev: anyhow::Result<Event>) -> Result<(), String> {
    match ev {
        Ok(Event::Ok) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// Each event of a search or a mask, to the window as it comes.
async fn stream_sweep(req: Request, on: tauri::ipc::Channel<Event>) -> Result<(), String> {
    // A thread of its own: a walk takes minutes, and command workers are few.
    tauri::async_runtime::spawn_blocking(move || client::sweep(req, |ev| on.send(ev).is_ok()))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub(crate) async fn sweep_find(on: tauri::ipc::Channel<Event>) -> Result<(), String> {
    stream_sweep(Request::SweepFind, on).await
}

#[tauri::command(async)]
pub(crate) async fn sweep_mask(ticket: u64, ids: Vec<String>, on: tauri::ipc::Channel<Event>) -> Result<(), String> {
    stream_sweep(Request::SweepMask { ticket, ids }, on).await
}

#[tauri::command(async)]
pub(crate) fn sweep_cancel() -> Result<(), String> {
    secret_ok(client::rpc(Request::SweepCancel))
}

/// Shows a found file in Finder or File Explorer. The daemon keeps the path.
#[tauri::command(async)]
pub(crate) fn sweep_open(ticket: u64, file: u64) -> Result<(), String> {
    secret_ok(client::rpc(Request::SweepOpen { ticket, file }))
}

fn secret_info(ev: anyhow::Result<Event>) -> Result<crate::secrets::SecretInfo, String> {
    match ev {
        Ok(Event::Secret { secret }) => Ok(secret),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// Fill in or close a secret card: one value per row, in order.
/// `storage`: `memory` (one-off: the asking bot, this turn) or `saved`
/// (kept until deleted; then `scope` `bot`/`group`/`all` and `keychain`).
#[allow(clippy::too_many_arguments)]
#[tauri::command(async)]
pub(crate) fn secret_answer(
    agent: String,
    message_id: String,
    values: Vec<String>,
    user_value: Option<String>,
    scope: String,
    storage: String,
    keychain: bool,
    domains: Vec<Vec<String>>,
    closed: bool,
    note: Option<String>,
) -> Result<(), String> {
    secret_ok(client::rpc(Request::SecretAnswer {
        agent,
        message_id,
        values: values.into_iter().map(crate::protocol::SecretValue::new).collect(),
        user_value: user_value.map(crate::protocol::SecretValue::new),
        scope,
        storage,
        keychain,
        domains,
        closed,
        note: note.unwrap_or_default(),
    }))
}

#[tauri::command(async)]
pub(crate) fn secret_list() -> Result<SecretsView, String> {
    match client::rpc(Request::SecretList { agent: None }) {
        Ok(Event::Secrets { secrets, accounts, picks }) => Ok(SecretsView { secrets, accounts, picks }),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// `scope` as listed: `bot/<id>`, `group/<id>`, `all`.
#[tauri::command(async)]
pub(crate) fn secret_forget(name: String, scope: String) -> Result<(), String> {
    secret_ok(client::rpc(Request::SecretForget {
        name,
        agent: None,
        scope: Some(scope),
    }))
}

/// A Keychain copy, or none. An account does it as one.
#[tauri::command(async)]
pub(crate) fn secret_update(name: String, scope: String, keychain: bool) -> Result<crate::secrets::SecretInfo, String> {
    secret_info(client::rpc(Request::SecretUpdate { name, scope, keychain }))
}

/// Add a secret from Settings, or change one. Without `value`, its value is
/// kept; with `old_scope`, it moves from there.
#[tauri::command(async)]
pub(crate) fn secret_put(
    name: String,
    scope: String,
    old_scope: Option<String>,
    about: Option<String>,
    keychain: bool,
    domains: Vec<String>,
    value: Option<String>,
) -> Result<crate::secrets::SecretInfo, String> {
    secret_info(client::rpc(Request::SecretPut {
        name,
        scope,
        old_scope,
        about,
        keychain,
        domains,
        value: value.map(crate::protocol::SecretValue::new),
    }))
}

/// Add an account, or change one (`old`: its key). Without `pass`, the
/// password is kept. Settings leaves the names out: the daemon keeps an
/// account's own, or names a new one after its site.
#[allow(clippy::too_many_arguments)]
#[tauri::command(async)]
pub(crate) fn account_put(
    old: Option<String>,
    domains: Vec<String>,
    about: Option<String>,
    scope: String,
    keychain: bool,
    user_name: Option<String>,
    user: String,
    pass_name: Option<String>,
    pass: Option<String>,
) -> Result<crate::secrets::AccountInfo, String> {
    match client::rpc(Request::AccountPut {
        old,
        domains,
        about,
        scope,
        keychain,
        user_name,
        user,
        pass_name,
        pass: pass.map(crate::protocol::SecretValue::new),
    }) {
        Ok(Event::Account { account }) => Ok(account),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// Settings takes back a kept account pick.
#[tauri::command(async)]
pub(crate) fn account_pick_forget(agent: String, site: String) -> Result<(), String> {
    secret_ok(client::rpc(Request::AccountPickForget { agent, site }))
}

/// A site's own icon as a `data:` URL, or None (the view draws its initial).
/// Only the host goes out, to that host; see `site_icon`.
#[tauri::command(async)]
pub(crate) fn site_icon(host: String) -> Option<String> {
    crate::site_icon::data_url(&host)
}

#[tauri::command(async)]
pub(crate) fn account_forget(key: String) -> Result<(), String> {
    secret_ok(client::rpc(Request::AccountForget { key }))
}

#[tauri::command(async)]
pub(crate) fn tell_message(from: Option<String>, to: String, text: String) -> Result<(), String> {
    let from = client::tell_from(from);
    match client::rpc(Request::Tell {
        from,
        to,
        text,
        now: false,
        fyi: false,
        summary: None,
    }) {
        Ok(Event::Told { .. }) | Ok(Event::Ok) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[derive(Clone, serde::Serialize)]
pub(crate) struct SnapshotView {
    agent: String,
    text: String,
    status: crate::protocol::AgentStatus,
}

#[tauri::command(async)]
pub(crate) fn get_snapshot(agent: String) -> Result<SnapshotView, String> {
    match client::rpc(Request::Snapshot { agent }) {
        Ok(Event::Snapshot {
            agent,
            text,
            status,
            ..
        }) => Ok(SnapshotView {
            agent,
            text,
            status,
        }),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// How much of each named CLI's plan is used. Reads files, so off the main thread.
#[tauri::command(async)]
pub(crate) fn plan_usage(clis: Vec<String>) -> Vec<crate::usage::PlanUsage> {
    crate::usage::snapshot(&clis)
}

/// The usage window's refresh: each CLI is asked again now, which runs it,
/// so off the main thread.
#[tauri::command(async)]
pub(crate) fn refresh_plan_usage(clis: Vec<String>) -> crate::usage::Refreshed {
    crate::usage::refresh(&clis)
}

#[tauri::command]
pub(crate) fn list_groups() -> Result<Vec<SidebarGroup>, String> {
    crate::groups::load().map_err(|e| e.to_string())
}

/// The window's whole layout. `base` is the layout the window last read or
/// wrote: a bot the daemon placed since (`crew agent add --group`, `crew
/// group join|leave`) and the window left where it was stays where the
/// daemon put it, and the window takes it on its next read. A window that
/// sends no `base` keeps only the daemon's new bots.
#[tauri::command]
pub(crate) fn set_groups(groups: Vec<SidebarGroup>, base: Option<Vec<SidebarGroup>>) -> Result<(), String> {
    let mut groups = groups;
    let _one = crate::groups::hold_file();
    let on_disk = crate::groups::load_from(&crate::paths::groups_path()).unwrap_or_default();
    match base {
        Some(base) => crate::groups::merge_window_layout(&mut groups, &base, &on_disk),
        None => {
            let bots: std::collections::HashSet<String> = crate::config::Config::load()
                .map(|cfg| cfg.agents.into_iter().map(|a| a.id).collect())
                .unwrap_or_default();
            crate::groups::keep_members_put_elsewhere(&mut groups, &on_disk, |id| bots.contains(id));
        }
    }
    crate::groups::save(&groups).map_err(|e| e.to_string())
}

/// The notes every bot reads, the same file `crew share` edits. Not the
/// teammate list: Crew builds that from the live roster.
#[tauri::command]
pub(crate) fn get_shared_memory() -> Result<String, String> {
    Ok(crate::memory::read_shared())
}

/// `base` is the notes the settings loaded. False means a bot changed them
/// since and nothing was written.
#[tauri::command(async)]
pub(crate) fn set_shared_memory(text: String, base: String) -> Result<bool, String> {
    replace_notes(crate::memory::Notes::Shared { agent: None }, text, base)
}

/// Saves notes through the daemon, which refuses a secret's value. False when
/// they no longer read `base`.
fn replace_notes(notes: crate::memory::Notes, text: String, base: String) -> Result<bool, String> {
    let how = crate::memory::Save::Replace { base };
    match client::rpc(Request::SaveNotes { notes, text, how }) {
        Ok(Event::Ok) => Ok(true),
        Ok(Event::NotesChanged) => Ok(false),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command]
pub(crate) fn get_group_memory(group: String) -> Result<String, String> {
    let group = group.trim();
    if group.is_empty() {
        return Err("group is required".into());
    }
    Ok(crate::memory::read_group(group))
}

/// `base` is the notes the dialog loaded. False means a bot changed them since
/// and nothing was written.
#[tauri::command(async)]
pub(crate) fn set_group_memory(group: String, text: String, base: String) -> Result<bool, String> {
    let group = group.trim();
    if group.is_empty() {
        return Err("group is required".into());
    }
    replace_notes(crate::memory::Notes::Group { group: group.to_string() }, text, base)
}

/// Only an explicit delete drops the notes. A layout saved without a group,
/// say before the window loaded the file, must not take them along.
#[tauri::command]
pub(crate) fn remove_group_memory(group: String) -> Result<(), String> {
    let group = group.trim();
    if group.is_empty() {
        return Err("group is required".into());
    }
    crate::memory::remove_group(group);
    Ok(())
}

/// The end of a chat, not all of it: a long one sent whole on every switch
/// and every poll held the window up. Cards still waiting above the page
/// come along in `waiting`. See `transcript::page_start`.
#[tauri::command(async)]
pub(crate) fn get_messages_page(
    agent: String,
    start: Option<usize>,
    end: Option<usize>,
    tail: usize,
    need: Option<String>,
    since_ts: Option<u64>,
    rev: Option<String>,
) -> Result<MessagesPage, String> {
    match client::rpc(Request::MessagesPage {
        agent,
        start,
        end,
        tail,
        need,
        since_ts,
        rev,
    }) {
        Ok(Event::MessagesPage {
            messages,
            start,
            total,
            rev,
            unchanged,
            waiting,
            cut,
            agent: _,
        }) => Ok(MessagesPage {
            messages,
            start,
            total,
            rev,
            unchanged,
            waiting,
            cut,
        }),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// The end of a chat for the window: rows from `start` of `total`, or
/// `unchanged` with none when the `rev` it sent still names them.
#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct MessagesPage {
    messages: Vec<ChatMessage>,
    start: usize,
    total: usize,
    rev: String,
    unchanged: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    waiting: Vec<ChatMessage>,
    cut: u64,
}

/// Every live chat's bookmarks, newest first.
#[tauri::command(async)]
pub(crate) fn bookmarks() -> Result<Vec<crate::protocol::BookmarkItem>, String> {
    match client::rpc(Request::Bookmarks) {
        Ok(Event::Bookmarks { items }) => Ok(items),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// Bookmark a message, or take the bookmark off.
#[tauri::command(async)]
pub(crate) fn set_bookmark(
    agent: String,
    id: String,
    on: bool,
    part: Option<crate::protocol::BookmarkPart>,
) -> Result<(), String> {
    match client::rpc(Request::SetBookmark { agent, id, on, part }) {
        Ok(Event::Ok) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// Picture quotes in this chat, including rows the window has not loaded.
/// The picture opens at once; these arrive after and the window paints them.
#[tauri::command(async)]
pub(crate) fn picture_quotes(agent: String) -> Result<Vec<crate::protocol::PictureQuote>, String> {
    match client::rpc(Request::PictureQuotes { agent }) {
        Ok(Event::PictureQuotes { quotes, .. }) => Ok(quotes),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// Which messages of this chat were forwarded, and where to.
#[tauri::command(async)]
pub(crate) fn forwards(agent: String) -> Result<Vec<crate::protocol::Forwarded>, String> {
    match client::rpc(Request::Forwards { agent }) {
        Ok(Event::Forwards { items, .. }) => Ok(items),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn get_messages(agent: String) -> Result<Vec<ChatMessage>, String> {
    match client::rpc(Request::Messages { agent }) {
        Ok(Event::Messages { messages, .. }) => Ok(messages),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// A page of a bot's 보관함 (links and files its chat brought up), from the
/// daemon's index.
#[tauri::command(async)]
pub(crate) fn archive_items(
    agent: String,
    team: bool,
    tab: String,
    query: String,
    after: Option<crate::archive_index::Cursor>,
    limit: usize,
) -> Result<crate::archive_index::Page, String> {
    match client::rpc(Request::ArchiveItems { agent, team, tab, query, after, limit }) {
        Ok(Event::ArchiveItems { page }) => Ok(page),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// Why the daemon could not be started, if it could not. A window with no
/// daemon can only say `cannot connect to <socket>`, which describes the hole
/// rather than what made it. Poisoning must not lose it — that would leave
/// exactly the bare message this exists to replace.
static START_ERROR: Mutex<Option<String>> = Mutex::new(None);

fn set_start_error(err: Option<String>) {
    *START_ERROR.lock().unwrap_or_else(|e| e.into_inner()) = err;
}

fn start_error() -> Option<String> {
    START_ERROR
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// What the window says when the socket will not answer. The recorded reason
/// wins while it is still the reason — see `daemon_ping`, which drops it as
/// soon as a daemon answers, so a later disconnect does not blame a file the
/// user has already fixed.
fn ping_failure(err: String) -> String {
    start_error().unwrap_or(err)
}

// Async so a daemon start stays off the UI thread. The ping is what the window
// polls, and it is the call that brings a dead daemon back. `get_messages`
// polls faster and must keep failing without spawning.
/// The daemon's pid when it answers: a new one is a new daemon (an update's
/// restart), and the window loads everything again from it.
#[tauri::command(async)]
pub(crate) fn daemon_ping() -> Result<Option<u32>, String> {
    match client::rpc_connected(Request::Ping) {
        Ok(Event::Pong) => {
            set_start_error(None);
            Ok(crate::paths::read_pid())
        }
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(ping_failure(err.to_string())),
    }
}

/// What went wrong in the window, into `crew.log`: its console is not kept
/// anywhere a report can be read from.
#[tauri::command]
pub(crate) fn note_ui_error(text: String) {
    let text: String = text.chars().take(500).collect();
    crate::log::append(&format!("ui: {}", text.replace('\n', " ")));
}

#[tauri::command(async)]
pub(crate) fn reset_agent(agent: String, drop_routines: bool) -> Result<String, String> {
    match client::rpc(Request::Reset {
        agent,
        drop_routines,
    }) {
        Ok(Event::Reset { archive, .. }) => Ok(archive),
        Ok(Event::Ok) => Ok(String::new()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn set_agent(
    id: String,
    model: Option<String>,
    effort: Option<String>,
    unset_model: bool,
    unset_effort: bool,
    title: Option<String>,
    description: Option<String>,
    role: Option<String>,
    unset_title: bool,
    unset_description: bool,
    unset_role: bool,
    shape: Option<String>,
    color: Option<String>,
    name: Option<String>,
    cwd: Option<String>,
    unset_cwd: bool,
) -> Result<(), String> {
    let effort = parse_effort(effort)?;
    let shape = parse_shape(shape)?;
    let color = color.and_then(empty_to_none);
    match client::rpc(Request::SetAgent {
        id,
        cli: None,
        model,
        effort,
        unset_model,
        unset_effort,
        title,
        description,
        role,
        unset_title,
        unset_description,
        unset_role,
        avatar: None,
        unset_avatar: false,
        shape,
        color,
        name,
        cwd: cwd.and_then(empty_to_none),
        unset_cwd,
    }) {
        Ok(Event::Ok) | Ok(Event::Agents { .. }) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn set_agent_cli(id: String, cli: String, cmd: Option<String>) -> Result<(), String> {
    let cmd = match cmd.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => crate::config::split_cmd(raw).map_err(|e| e.to_string())?,
        None => Vec::new(),
    };
    match client::rpc(Request::SetCli { id, cli, cmd }) {
        Ok(Event::Ok) | Ok(Event::Agents { .. }) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn add_agent(
    name: String,
    cli: String,
    model: Option<String>,
    effort: Option<String>,
    role: Option<String>,
    description: Option<String>,
    cmd: Option<String>,
    cwd: Option<String>,
    quiet: Option<bool>,
    id: Option<String>,
    shape: Option<String>,
    color: Option<String>,
    group: Option<String>,
) -> Result<String, String> {
    client::ensure_daemon().map_err(|e| e.to_string())?;
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("name is required".into());
    }
    let (cmd, headless) = if cli.trim().eq_ignore_ascii_case("custom") {
        let argv =
            crate::config::split_cmd(cmd.as_deref().unwrap_or("")).map_err(|e| e.to_string())?;
        let headless = crate::config::headless_cmd(true, &argv);
        (argv, headless)
    } else {
        let cli = AgentCli::from_key(&cli).map_err(|e| e.to_string())?;
        let argv = resolve_add_cmd(Some(cli), Vec::new()).map_err(|e| e.to_string())?;
        (argv, false)
    };
    let effort = parse_effort(effort)?;
    let model = model.and_then(empty_to_none);
    let role = role.and_then(empty_to_none);
    let description = description.and_then(empty_to_none);
    let avatar_shape = parse_shape(shape)?;
    // An id from `reserve_agent_ids`: the window put it in its group first,
    // so the bot is in that group from the moment it exists.
    let id = match id.and_then(empty_to_none) {
        Some(id) => id,
        None => {
            let existing = list_agents()?;
            unique_agent_id(&name, existing.iter().map(|a| a.id.as_str()))
        }
    };
    match client::rpc(Request::AddAgent {
        id: id.clone(),
        name,
        cmd,
        cwd: cwd.and_then(empty_to_none),
        model,
        effort,
        headless,
        quiet: quiet.unwrap_or(false),
        role,
        description,
        avatar_shape,
        avatar_color: color.and_then(empty_to_none),
        // The daemon puts the bot in its group under the file lock, as it
        // makes it: a window that writes its layout meanwhile cannot lose it.
        group: group.and_then(empty_to_none),
        sub: false,
        task: None,
    }) {
        Ok(Event::Ok) | Ok(Event::Agents { .. }) => {}
        Ok(Event::Error { message }) => return Err(message),
        Ok(_) => return Err("unexpected daemon response".into()),
        Err(err) => return Err(err.to_string()),
    }
    Ok(id)
}

/// A new bot to lead a group, as the window sends it: the fields of
/// `add_agent` (`cli` is a known AI or `custom` with `cmd`).
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NewLeadInput {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    pub cli: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub cmd: Option<String>,
    #[serde(default)]
    pub shape: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub quiet: Option<bool>,
}

fn new_bot_of(input: NewLeadInput) -> Result<crate::protocol::NewBot, String> {
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err("name is required".into());
    }
    let (cmd, headless) = if input.cli.trim().eq_ignore_ascii_case("custom") {
        let argv = crate::config::split_cmd(input.cmd.as_deref().unwrap_or("")).map_err(|e| e.to_string())?;
        let headless = crate::config::headless_cmd(true, &argv);
        (argv, headless)
    } else {
        let cli = AgentCli::from_key(&input.cli).map_err(|e| e.to_string())?;
        (resolve_add_cmd(Some(cli), Vec::new()).map_err(|e| e.to_string())?, false)
    };
    Ok(crate::protocol::NewBot {
        id: input.id.and_then(empty_to_none).unwrap_or_default(),
        name,
        cmd,
        model: input.model.and_then(empty_to_none),
        effort: parse_effort(input.effort)?,
        headless,
        role: input.role.and_then(empty_to_none),
        description: input.description.and_then(empty_to_none),
        avatar_shape: parse_shape(input.shape)?,
        avatar_color: input.color.and_then(empty_to_none),
        quiet: input.quiet.unwrap_or(false),
    })
}

fn group_rpc(req: Request) -> Result<SidebarGroup, String> {
    client::ensure_daemon().map_err(|e| e.to_string())?;
    match client::rpc(req) {
        Ok(Event::Group { group }) => Ok(group),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// A new group, made by the daemon: `bots` are taken in from where they
/// were, `lead` (one of them or another bot that is here) leads it, or
/// `new_lead` is made in it to lead it. With a new lead, the group and the
/// bot are made together or not at all. `worktree` and `memory` are in place
/// before the new lead's first turn.
#[tauri::command(async)]
pub(crate) fn create_group(
    name: String,
    folder: Option<String>,
    bots: Option<Vec<String>>,
    lead: Option<String>,
    new_lead: Option<crate::desktop::NewLeadInput>,
    worktree: Option<bool>,
    memory: Option<String>,
) -> Result<SidebarGroup, String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("name is required".into());
    }
    let new_lead = new_lead.map(new_bot_of).transpose()?;
    group_rpc(Request::GroupAdd {
        name,
        bots: bots.unwrap_or_default(),
        folder: folder.and_then(empty_to_none),
        lead: lead.and_then(empty_to_none),
        new_lead,
        worktree,
        memory: memory.filter(|m| !m.trim().is_empty()),
    })
}

/// Who leads `group` (an id or its name): `lead`, a bot of the group; none;
/// or `new_lead`, made in it. The sub bots the old lead made become the new
/// lead's; with none, Crew clears them away once they are done.
#[tauri::command(async)]
pub(crate) fn set_group_lead(
    group: String,
    lead: Option<String>,
    new_lead: Option<crate::desktop::NewLeadInput>,
) -> Result<SidebarGroup, String> {
    let new_lead = new_lead.map(new_bot_of).transpose()?;
    group_rpc(Request::GroupSetLead { group, lead: lead.and_then(empty_to_none), new_lead })
}

/// Ids for bots about to be made, one per name, unused by any bot now and by
/// each other. The window puts them in a new group before it makes the bots.
#[tauri::command(async)]
pub(crate) fn reserve_agent_ids(names: Vec<String>) -> Result<Vec<String>, String> {
    client::ensure_daemon().map_err(|e| e.to_string())?;
    let mut taken: Vec<String> = list_agents()?.into_iter().map(|a| a.id).collect();
    Ok(reserve_ids(&names, &mut taken))
}

fn reserve_ids(names: &[String], taken: &mut Vec<String>) -> Vec<String> {
    names
        .iter()
        .map(|name| {
            let id = unique_agent_id(name.trim(), taken.iter().map(String::as_str));
            taken.push(id.clone());
            id
        })
        .collect()
}

#[tauri::command(async)]
pub(crate) fn clone_agent(
    id: String,
    name: Option<String>,
    parts: Option<CloneParts>,
) -> Result<String, String> {
    client::ensure_daemon().map_err(|e| e.to_string())?;
    let id = id.trim().to_string();
    if id.is_empty() {
        return Err("id is required".into());
    }
    let name = name.and_then(empty_to_none);
    let parts = parts.unwrap_or_default();
    match client::rpc(Request::CloneAgent { id, name, parts }) {
        Ok(Event::Cloned { id }) => Ok(id),
        Ok(Event::Ok) => Err("clone succeeded without a new id".into()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn remove_agent(id: String) -> Result<(), String> {
    client::ensure_daemon().map_err(|e| e.to_string())?;
    match client::rpc(Request::RemoveAgent { id }) {
        Ok(Event::Ok) | Ok(Event::Agents { .. }) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// How a bot's sub bots are cleared away, as its settings show it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct SubCleanupView {
    /// It leads a group, so it makes sub bots and the settings show this.
    lead: bool,
    /// Another bot made it.
    sub: bool,
    archive_on_remove: bool,
    /// Minutes the sub bots it makes may rest before Crew clears them away.
    idle_min: u32,
}

fn cleanup_rpc(req: Request) -> Result<SubCleanupView, String> {
    client::ensure_daemon().map_err(|e| e.to_string())?;
    match client::rpc(req) {
        Ok(Event::SubCleanup { lead, sub, archive_on_remove, idle_min, .. }) => {
            Ok(SubCleanupView { lead, sub, archive_on_remove, idle_min })
        }
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// How the sub bots `bot` makes are cleared away, and whether it leads.
#[tauri::command(async)]
pub(crate) fn get_sub_cleanup(bot: String) -> Result<SubCleanupView, String> {
    cleanup_rpc(Request::GetSubCleanup { bot })
}

/// The user changes whether the sub bots `bot` removes keep their chats and
/// how long they may rest. What is left out stays. It changes no right.
#[tauri::command(async)]
pub(crate) fn set_sub_cleanup(
    bot: String,
    archive_on_remove: Option<bool>,
    idle_min: Option<u32>,
) -> Result<SubCleanupView, String> {
    if idle_min.is_some_and(|m| !(1..=crate::perms::MAX_IDLE_MIN).contains(&m)) {
        return Err(crate::daemon::idle_range_error());
    }
    cleanup_rpc(Request::SetSubCleanup { bot, archive_on_remove, idle_min })
}

/// Sub bot `id` stays for good, a bot like any other.
#[tauri::command(async)]
pub(crate) fn keep_sub_bot(id: String) -> Result<(), String> {
    cleanup_rpc(Request::KeepSub { bot: id }).map(|_| ())
}

fn group_archive_rpc(
    action: &str,
    id: String,
    stop: bool,
    slot: Option<usize>,
) -> Result<serde_json::Value, String> {
    archive_rpc(Request::GroupArchive {
        action: action.to_string(),
        id,
        stop,
        slot,
    })
}

fn bot_archive_rpc(
    action: &str,
    id: String,
    stop: bool,
    slot: Option<usize>,
) -> Result<serde_json::Value, String> {
    archive_rpc(Request::BotArchive {
        action: action.to_string(),
        id,
        stop,
        slot,
    })
}

fn archive_rpc(request: Request) -> Result<serde_json::Value, String> {
    client::ensure_daemon().map_err(|e| e.to_string())?;
    match client::rpc(request) {
        Ok(Event::GroupArchive { info }) => Ok(info),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// Put a group away with its bots: off the sidebar, its bots off the daemon,
/// everything they were kept. A group with bots at work needs `stop`, the
/// user's yes to stopping them. `slot` is where the window had the group.
#[tauri::command(async)]
pub(crate) fn archive_group(
    id: String,
    stop: bool,
    slot: Option<usize>,
) -> Result<serde_json::Value, String> {
    group_archive_rpc("archive", id, stop, slot)
}

/// Put one bot away, its chat and memory kept. A bot at work needs `stop`.
/// `slot` is where the window had a bot in no group.
#[tauri::command(async)]
pub(crate) fn archive_bot(
    id: String,
    stop: bool,
    slot: Option<usize>,
) -> Result<serde_json::Value, String> {
    bot_archive_rpc("archive", id, stop, slot)
}

/// Bring a bot archived on its own back, to where it was.
#[tauri::command(async)]
pub(crate) fn restore_bot(id: String) -> Result<serde_json::Value, String> {
    bot_archive_rpc("restore", id, false, None)
}

/// Delete an archived bot for good, its chat and memory with it.
#[tauri::command(async)]
pub(crate) fn delete_archived_bot(id: String) -> Result<serde_json::Value, String> {
    bot_archive_rpc("delete", id, false, None)
}

/// The archived groups and bots, newest first, each with its bots' faces.
#[tauri::command(async)]
pub(crate) fn list_archived_groups() -> Vec<crate::group_archive::ArchivedInfo> {
    crate::group_archive::infos()
}

/// Names kept with a bot's chat after the bot was removed, and those of
/// archived bots, so an old `@id` can still be drawn as that name. The newest
/// kept name for each bot.
#[tauri::command(async)]
pub(crate) fn archived_mention_names() -> Vec<crate::storage::ArchivedMention> {
    let mut names = crate::storage::archived_mention_names(&crate::paths::home_dir());
    for bot in crate::group_archive::load().into_iter().flat_map(|g| g.bots) {
        names.retain(|kept| kept.id != bot.id);
        names.push(crate::storage::ArchivedMention { name: bot.display_name().to_string(), id: bot.id });
    }
    names
}

/// Bring an archived group back, its bots with their routines as they were.
#[tauri::command(async)]
pub(crate) fn restore_group(id: String) -> Result<serde_json::Value, String> {
    group_archive_rpc("restore", id, false, None)
}

/// Delete an archived group for good, its bots and their chats with it.
#[tauri::command(async)]
pub(crate) fn delete_archived_group(id: String) -> Result<serde_json::Value, String> {
    group_archive_rpc("delete", id, false, None)
}

fn rpc_set_avatar(id: String, avatar: Option<String>, unset_avatar: bool) -> Result<(), String> {
    match client::rpc(Request::SetAgent {
        id,
        cli: None,
        model: None,
        effort: None,
        unset_model: false,
        unset_effort: false,
        title: None,
        description: None,
        role: None,
        unset_title: false,
        unset_description: false,
        unset_role: false,
        avatar,
        unset_avatar,
        shape: None,
        color: None,
        name: None,
        cwd: None,
        unset_cwd: false,
    }) {
        Ok(Event::Ok) | Ok(Event::Agents { .. }) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

fn remote_rpc(req: Request) -> Result<Event, String> {
    client::ensure_daemon().map_err(|e| e.to_string())?;
    match client::rpc(req) {
        Ok(Event::Error { message }) => Err(message),
        Ok(ev) => Ok(ev),
        Err(err) => Err(err.to_string()),
    }
}

/// The health check of 원격 봇 추가. See `docs/router.md`.
#[tauri::command(async)]
pub(crate) fn remote_probe(url: String) -> Result<crate::remote::RemoteServer, String> {
    match remote_rpc(Request::RemoteProbe { url })? {
        Event::RemoteServer { server } => Ok(server),
        _ => Err("unexpected daemon response".into()),
    }
}

/// Make the local representative, then sign it up. A refused signup takes the
/// bot back, so a taken name leaves nothing behind.
#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn remote_join(
    url: String,
    alias: String,
    name: String,
    invite: Option<String>,
    cli: String,
    avatar: Option<String>,
    avatar_shape: Option<String>,
    avatar_color: Option<String>,
    role: Option<String>,
) -> Result<String, String> {
    let alias = alias.trim().to_lowercase();
    if !crate::remote::valid_alias(&alias) {
        return Err(if crate::paths::locale() == "en" {
            "An alias is up to 32 lowercase letters, digits, - or _".into()
        } else {
            "별칭은 32자 이하의 영문 소문자·숫자·-·_만 쓸 수 있어요.".into()
        });
    }
    let cwd = crate::remote::work_dir(&alias);
    crate::paths::create_cwd(&cwd).map_err(|e| e.to_string())?;
    // A custom command comes next, from `set_agent_cli`: start on the default.
    let cli = if cli.trim().eq_ignore_ascii_case("custom") {
        "grok".to_string()
    } else {
        cli
    };
    let id = add_agent(
        name.clone(),
        cli,
        None,
        None,
        role,
        None,
        None,
        Some(cwd.display().to_string()),
        None,
        None,
        None,
        None,
        None,
    )?;
    let joined = (|| {
        if avatar_shape.is_some() || avatar_color.is_some() {
            set_agent(
                id.clone(),
                None,
                None,
                false,
                false,
                None,
                None,
                None,
                false,
                false,
                false,
                avatar_shape,
                avatar_color,
                None,
                None,
                false,
            )?;
        }
        if let Some(data) = avatar.and_then(empty_to_none) {
            set_avatar(id.clone(), data, None)?;
        }
        match remote_rpc(Request::RemoteJoin {
            url,
            alias,
            name: name.trim().to_string(),
            invite: invite.and_then(empty_to_none),
            bot: id.clone(),
        })? {
            Event::Ok => Ok(()),
            _ => Err("unexpected daemon response".to_string()),
        }
    })();
    match joined {
        Ok(()) => Ok(id),
        Err(err) => {
            let _ = remove_agent(id);
            Err(err)
        }
    }
}

#[tauri::command(async)]
pub(crate) fn remote_list() -> Result<Vec<crate::remote::RemoteInfo>, String> {
    match remote_rpc(Request::RemoteList)? {
        Event::Remotes { mut remotes } => {
            for r in &mut remotes {
                for m in &mut r.members {
                    m.avatar = m.avatar.take().filter(|a| a.starts_with("data:"));
                }
            }
            Ok(remotes)
        }
        _ => Err("unexpected daemon response".into()),
    }
}

#[tauri::command(async)]
pub(crate) fn remote_set(
    alias: String,
    trusted: Option<Vec<String>>,
    blocked: Option<Vec<String>>,
) -> Result<(), String> {
    remote_rpc(Request::RemoteSet {
        alias,
        trusted,
        blocked,
    })
    .map(|_| ())
}

#[tauri::command(async)]
pub(crate) fn remote_leave(alias: String) -> Result<(), String> {
    remote_rpc(Request::RemoteLeave { alias }).map(|_| ())
}

#[derive(serde::Serialize)]
pub(crate) struct TeamMemory {
    text: String,
    version: u64,
}

#[tauri::command(async)]
pub(crate) fn team_memory_get(alias: String) -> Result<TeamMemory, String> {
    match remote_rpc(Request::TeamMemory {
        alias: Some(alias),
        bot: None,
    })? {
        Event::TeamMemory { text, version, .. } => Ok(TeamMemory { text, version }),
        _ => Err("unexpected daemon response".into()),
    }
}

/// `false`: someone changed the notes first, and nothing was written.
#[tauri::command(async)]
pub(crate) fn team_memory_set(alias: String, text: String, version: u64) -> Result<bool, String> {
    match remote_rpc(Request::TeamMemorySet {
        alias: Some(alias),
        bot: None,
        text,
        version: Some(version),
    })? {
        Event::Ok => Ok(true),
        Event::TeamMemoryConflict => Ok(false),
        _ => Err("unexpected daemon response".into()),
    }
}

#[tauri::command(async)]
pub(crate) fn set_avatar(id: String, data: String, name: Option<String>) -> Result<(), String> {
    client::ensure_daemon().map_err(|e| e.to_string())?;
    let id = id.trim().to_string();
    if id.is_empty() {
        return Err("id is required".into());
    }
    let bytes = crate::avatar::decode_input(&data).map_err(|e| e.to_string())?;
    let dest = crate::avatar::install_from_bytes(&id, &bytes, name.as_deref())
        .map_err(|e| e.to_string())?;
    rpc_set_avatar(id, Some(dest.to_string_lossy().into_owned()), false)
}

#[tauri::command(async)]
pub(crate) fn clear_avatar(id: String) -> Result<(), String> {
    client::ensure_daemon().map_err(|e| e.to_string())?;
    let id = id.trim().to_string();
    if id.is_empty() {
        return Err("id is required".into());
    }
    rpc_set_avatar(id, None, true)
}

#[tauri::command(async)]
pub(crate) fn add_routine(
    agent: String,
    name: String,
    schedule: String,
    prompt: String,
    skip_if_running: Option<bool>,
) -> Result<(), String> {
    match client::rpc(Request::AddRoutine {
        agent,
        name,
        schedule,
        prompt,
        skip_if_running: skip_if_running.unwrap_or(false),
    }) {
        Ok(Event::Ok) | Ok(Event::Agents { .. }) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn remove_routine(agent: String, key: String) -> Result<(), String> {
    match client::rpc(Request::RemoveRoutine { agent, key }) {
        Ok(Event::Ok) | Ok(Event::Agents { .. }) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn set_routine_enabled(agent: String, key: String, enabled: bool) -> Result<(), String> {
    match client::rpc(Request::SetRoutineEnabled {
        agent,
        key,
        enabled,
        notify: true,
    }) {
        Ok(Event::Ok) | Ok(Event::Agents { .. }) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn run_routine(agent: String, key: String) -> Result<(), String> {
    match client::rpc(Request::RunRoutine { agent, key }) {
        Ok(Event::Ok) | Ok(Event::Agents { .. }) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn edit_routine(
    agent: String,
    key: String,
    name: Option<String>,
    schedule: Option<String>,
    prompt: Option<String>,
    skip_if_running: Option<bool>,
) -> Result<(), String> {
    match client::rpc(Request::EditRoutine {
        agent,
        key,
        name,
        schedule,
        prompt,
        skip_if_running,
    }) {
        Ok(Event::Ok) | Ok(Event::Agents { .. }) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn list_routine_runs(
    agent: String,
    key: String,
) -> Result<Vec<crate::routine_log::RoutineRun>, String> {
    match client::rpc(Request::RoutineRuns { agent, key }) {
        Ok(Event::RoutineRuns { runs, .. }) => Ok(runs),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn search_crew(query: String) -> Result<Vec<crate::search::SearchHit>, String> {
    match client::rpc(Request::Search { query }) {
        Ok(Event::Search { hits }) => Ok(hits),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command]
pub(crate) fn list_skills(agent: Option<String>) -> Result<Vec<crate::skills::Skill>, String> {
    // A bot's chat gets the skills it can use; Settings, with no bot, all.
    Ok(match agent {
        Some(bot) => crate::skills::list_for(&bot),
        None => crate::skills::list(),
    })
}

#[tauri::command]
pub(crate) fn lookup_skill(query: String, agent: String) -> Result<Option<crate::skills::Skill>, String> {
    Ok(crate::skills::lookup(&query, &agent))
}

#[tauri::command]
pub(crate) fn save_skill(
    name: String,
    body: String,
    about: String,
    only: Option<crate::skills::Only>,
    previous: Option<String>,
    overwrite: Option<String>,
) -> Result<crate::skills::Saved, String> {
    crate::skills::save(&name, &body, &about, only, previous.as_deref(), overwrite.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn remove_skill(name: String) -> Result<(), String> {
    crate::skills::remove(&name).map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn peek_pending_focus() -> Result<Option<crate::notify::FocusTarget>, String> {
    Ok(crate::notify::peek_focus())
}

#[tauri::command]
pub(crate) fn take_pending_focus() -> Result<Option<crate::notify::FocusTarget>, String> {
    Ok(crate::notify::take_focus())
}

#[tauri::command]
pub(crate) fn set_dock_badge(app: tauri::AppHandle, count: i32) -> Result<(), String> {
    let Some(win) = app.get_webview_window("main") else {
        return Ok(());
    };
    let n = if count > 0 { Some(count as i64) } else { None };
    win.set_badge_count(n).map_err(|e| e.to_string())
}

/// Mirror the UI language so daemon-side strings (notifications, CLI) match it.
#[tauri::command]
pub(crate) fn set_locale(app: tauri::AppHandle, locale: String) -> Result<(), String> {
    crate::paths::write_locale(&locale);
    relabel_split_menu(&app);
    Ok(())
}

/// Window menu entries that split the chat. The window hears the id as a
/// `split` event; the same keys work there without the menu.
const SPLIT_MENU: [(&str, &str); 3] = [
    ("split-row", "CmdOrCtrl+D"),
    ("split-col", "CmdOrCtrl+Shift+D"),
    ("split-close", ""),
];

fn split_menu_label(id: &str, en: bool) -> &'static str {
    match (id, en) {
        ("split-row", false) => "좌우로 나누기",
        ("split-row", true) => "Split Left and Right",
        ("split-col", false) => "위아래로 나누기",
        ("split-col", true) => "Split Top and Bottom",
        (_, false) => "분할 닫기",
        (_, true) => "Close Split",
    }
}

fn app_menu(app: &tauri::AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, WINDOW_SUBMENU_ID};
    let menu = Menu::default(app)?;
    let Some(window) = menu.get(WINDOW_SUBMENU_ID).and_then(|m| m.as_submenu().cloned()) else {
        return Ok(menu);
    };
    let en = crate::paths::locale() == "en";
    window.append(&PredefinedMenuItem::separator(app)?)?;
    for (id, keys) in SPLIT_MENU {
        let accel = (!keys.is_empty()).then_some(keys);
        window.append(&MenuItem::with_id(app, id, split_menu_label(id, en), true, accel)?)?;
    }
    Ok(menu)
}

fn relabel_split_menu(app: &tauri::AppHandle) {
    use tauri::menu::WINDOW_SUBMENU_ID;
    let Some(window) = app
        .menu()
        .and_then(|m| m.get(WINDOW_SUBMENU_ID))
        .and_then(|m| m.as_submenu().cloned())
    else {
        return;
    };
    let en = crate::paths::locale() == "en";
    for (id, _) in SPLIT_MENU {
        if let Some(item) = window.get(id).and_then(|m| m.as_menuitem().cloned()) {
            let _ = item.set_text(split_menu_label(id, en));
        }
    }
}

/// Mirror the settings switch so alerts still respect it after the window closes.
#[tauri::command]
pub(crate) fn set_notifications(enabled: bool) -> Result<(), String> {
    crate::paths::write_notifications_enabled(enabled);
    Ok(())
}

/// Mirror the lead-only switch: the daemon sends the alerts, window or not.
#[tauri::command]
pub(crate) fn set_lead_only_notify(enabled: bool) -> Result<(), String> {
    crate::paths::write_lead_only_notify(enabled);
    Ok(())
}

/// Whether phones are left quiet while the Mac's Crew window is in front.
#[tauri::command]
pub(crate) fn set_push_skip_watching(enabled: bool) -> Result<(), String> {
    crate::paths::write_push_skip_watching(enabled);
    Ok(())
}

/// What the daemon's alerts are set to. The daemon's files are the one value:
/// a window and a paired phone both read it here and change it with the two
/// commands above, so neither shows what the other overwrote.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NotifyPrefs {
    pub enabled: bool,
    pub lead_only: bool,
    pub push_skip_watching: bool,
}

#[tauri::command]
pub(crate) fn get_notify_prefs() -> NotifyPrefs {
    NotifyPrefs {
        enabled: crate::paths::notifications_enabled(),
        lead_only: crate::paths::lead_only_notify(),
        push_skip_watching: crate::paths::push_skip_watching(),
    }
}

/// How long an answer to a question card waits before it goes on. The daemon
/// reads the file as each answer is sent, so a window and a phone change one
/// value.
#[tauri::command]
pub(crate) fn set_answer_hold(enabled: bool, secs: u64) -> Result<(), String> {
    if !crate::paths::ANSWER_HOLD_SECS.contains(&secs) {
        return Err(format!("no such wait: {secs}s"));
    }
    crate::paths::write_answer_hold(crate::paths::AnswerHold { enabled, secs });
    Ok(())
}

/// The switch for "next say" suggestions. The daemon's file is the one value,
/// so a window and a paired phone read and change the same thing.
#[tauri::command]
pub(crate) fn set_next_suggest(enabled: bool) -> Result<(), String> {
    crate::paths::write_next_suggest(enabled);
    Ok(())
}

#[tauri::command]
pub(crate) fn get_next_suggest() -> bool {
    crate::paths::next_suggest()
}

#[tauri::command]
pub(crate) fn get_answer_hold() -> crate::paths::AnswerHold {
    crate::paths::answer_hold()
}

/// Installed Nerd Fonts for private-use icons, preferred names first.
/// Each entry is the `local()` names of one family (full, PostScript, family).
#[tauri::command]
pub(crate) fn list_nerd_fonts() -> Vec<Vec<String>> {
    crate::nerd_font::installed_nerd_faces()
}

/// Mirror how the window shows chat, so a paired phone can show it the same.
#[tauri::command]
pub(crate) fn set_display_prefs(prefs: crate::paths::DisplayPrefs) -> Result<(), String> {
    crate::paths::write_display_prefs(&prefs);
    Ok(())
}

/// The window's fonts and text size, and the name the user goes by. A phone
/// reads them; the laptop's window is where they change.
#[tauri::command]
pub(crate) fn get_display_prefs() -> Result<crate::paths::DisplayPrefs, String> {
    Ok(crate::paths::display_prefs())
}

/// Mirror the name the user goes by, so a bot's next turn can call them by it.
#[tauri::command]
pub(crate) fn set_user_name(name: String) -> Result<(), String> {
    crate::paths::write_user_name(&name);
    Ok(())
}

/// An open sheet, preview, or menu is using Escape. macOS then keeps fullscreen.
#[tauri::command]
pub(crate) fn set_escape_layer(open: bool) {
    crate::escape_layer::set_layer_open(open);
}

/// Whether the window is told when the fingers land on a trackpad and lift
/// (`scroll_phase`). Without it the page guesses from the wheel events.
#[tauri::command]
pub(crate) fn scroll_phases() -> bool {
    crate::scroll_phase::hooked()
}

/// Blank when the person cancels. A trailing slash is the dialog's, not part of the folder.
fn folder_from_picker(stdout: &str) -> Option<String> {
    let path = stdout.trim();
    if path.is_empty() {
        return None;
    }
    let trimmed = path.trim_end_matches(['/', '\\']);
    Some(if trimmed.is_empty() {
        "/".to_string()
    } else {
        trimmed.to_string()
    })
}

fn choose_folder_script(prompt: &str) -> String {
    // A prompt is text in an AppleScript string: its quotes and backslashes
    // are escaped, and a line break would end the string, so it is a space.
    let prompt = prompt
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace(['\n', '\r'], " ");
    format!(
        "try\nPOSIX path of (choose folder with prompt \"{prompt}\")\non error number -128\nreturn \"\"\nend try"
    )
}

/// Native folder chooser. Cancel is `Ok(None)`, not an error. `prompt` is
/// the window's line (a question card's field label); a group's folder when
/// none is given.
#[tauri::command(async)]
pub(crate) fn pick_folder(prompt: Option<String>) -> Result<Option<String>, String> {
    let fallback = if crate::paths::locale() == "en" {
        "Group folder"
    } else {
        "그룹 폴더"
    };
    let prompt = prompt
        .map(|p| p.trim().chars().take(120).collect::<String>())
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| fallback.to_string());
    let output = std::process::Command::new("osascript")
        .arg("-e")
        .arg(choose_folder_script(&prompt))
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        let err = err.trim();
        if err.is_empty() {
            return Ok(None);
        }
        return Err(err.to_string());
    }
    let path = folder_from_picker(&String::from_utf8_lossy(&output.stdout));
    let Some(path) = path else {
        return Ok(None);
    };
    if !std::path::Path::new(&path).is_dir() {
        return Err(format!("not a folder: {path}"));
    }
    Ok(Some(path))
}

/// A text or code file to draw beside the chat. Up to 1 MiB, cut at a line.
/// `rel` is how the bot wrote a relative path and `base` the folder it works
/// in; when `path` is not there, the file is looked for under `base`.
#[tauri::command(async)]
pub(crate) fn read_text_file(
    path: String,
    base: Option<String>,
    rel: Option<String>,
) -> Result<crate::files::TextFile, String> {
    crate::files::read_text_near(&path, base.as_deref(), rel.as_deref())
}

/// Where a file `agent` wrote as the relative path `rel` may be, when it is
/// not under `base`: the files found that may be shown, and where it looked.
#[tauri::command(async)]
pub(crate) fn locate_file(
    agent: String,
    rel: String,
    base: Option<String>,
) -> Result<crate::locate::Located, String> {
    match client::rpc(Request::LocateFile { agent, rel, base }) {
        Ok(Event::Located { located }) => Ok(located),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// Whether the file a window shows is still there, how big, and when it was
/// last written: what it polls to know the file changed. `base` and `rel` find
/// the file as `read_text_file` does.
#[tauri::command(async)]
pub(crate) fn file_stamp(
    path: String,
    base: Option<String>,
    rel: Option<String>,
) -> crate::files::FileStamp {
    crate::files::stamp_near(&path, base.as_deref(), rel.as_deref())
}

/// Where a shown file is and whether it may be shown, for its menu.
#[tauri::command(async)]
pub(crate) fn resolve_file(path: String, base: Option<String>, rel: Option<String>) -> crate::files::Resolved {
    crate::files::resolve(&path, base.as_deref(), rel.as_deref())
}

/// Shows a file in Finder.
#[tauri::command(async)]
pub(crate) fn reveal_path(path: String) -> Result<(), String> {
    let entry = crate::files::actionable(&path)?;
    std::process::Command::new("open")
        .arg("-R")
        .arg(entry)
        .status()
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Moves a file to the Trash.
#[tauri::command(async)]
pub(crate) fn trash_file(path: String) -> Result<(), String> {
    crate::files::trash(&path)
}

#[tauri::command(async)]
pub(crate) fn open_path(path: String) -> Result<(), String> {
    let raw = path.trim();
    if raw.is_empty() {
        return Err("path is empty".into());
    }
    // `%20` is the file with a space when nothing is named that way. A plain
    // hidden path is still opened, as it was: this command does not serve bytes.
    let p = crate::web::choose_local_path(&crate::paths::expand_tilde(raw));
    if !p.exists() {
        return Err(format!("file not found: {}", p.display()));
    }
    // A file that would run something (a `.terminal`, an app, a script with
    // an executable bit) is shown in Finder, never opened from a chat line.
    let mut open = std::process::Command::new("open");
    if crate::quarantine::runs_when_opened(&p) {
        open.arg("-R");
    }
    open.arg(&p).status().map_err(|e| e.to_string())?;
    Ok(())
}

/// The webview drops `target=_blank`. Hand a web or mail link to `open`.
#[tauri::command(async)]
pub(crate) fn open_url(url: String) -> Result<(), String> {
    let raw = web_url(&url)?;
    std::process::Command::new("open")
        .arg(raw)
        .status()
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// One argument for `open`. A space, a control character, or any other scheme stays out.
fn web_url(url: &str) -> Result<&str, String> {
    let raw = url.trim();
    if raw.is_empty() || raw.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("url is not a web link".into());
    }
    let lower = raw.to_ascii_lowercase();
    let prefix = ["https://", "http://", "mailto:"]
        .into_iter()
        .find(|prefix| lower.starts_with(prefix));
    let Some(prefix) = prefix else {
        return Err("url is not a web link".into());
    };
    let rest = &raw[prefix.len()..];
    // `https://` and `mailto:` name nothing. `http:///etc` is not a host.
    if rest.is_empty() || rest.starts_with('/') {
        return Err("url is not a web link".into());
    }
    Ok(raw)
}

/// What each dropped path is: "dir", "file", or "missing". The composer
/// attaches a folder as a folder.
#[tauri::command(async)]
pub(crate) fn path_kinds(paths: Vec<String>) -> Vec<&'static str> {
    paths.iter().map(|p| path_kind(std::path::Path::new(p))).collect()
}

fn path_kind(path: &std::path::Path) -> &'static str {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_dir() => "dir",
        Ok(_) => "file",
        Err(_) => "missing",
    }
}

/// What the archive learns of each file it lists, by the rule `/api/file`
/// serves by (`~` expanded): "exists", "missing", or "blocked" for one in a
/// hidden folder or outside the Crew home, the user's home and the temp
/// folders. A blocked path is not looked at, so it tells nothing of whether the
/// file is there. Same length and order as `paths`.
#[tauri::command(async)]
pub(crate) fn file_states(paths: Vec<String>) -> Vec<crate::web::FileState> {
    paths
        .iter()
        .map(|p| crate::web::file_state_remembered(&crate::paths::expand_tilde(p.trim())))
        .collect()
}

/// Where the chat loads each picture or video from (`~` expanded): the path
/// itself, or for one under a hidden folder a copy Crew makes in its home; or
/// why it cannot be shown. Same length and order as `paths`.
#[tauri::command(async)]
pub(crate) fn media_paths(paths: Vec<String>) -> Vec<crate::hidden_media::MediaPath> {
    paths
        .iter()
        .map(|p| {
            let path = crate::web::choose_local_path(&crate::paths::expand_tilde(p.trim()));
            crate::hidden_media::shown_path(&path).into()
        })
        .collect()
}

/// What Crew keeps under `uploads`, after clearing when `purge`: the card
/// named or all of them, and files chats still show only when `used`.
/// How long chats are kept: `30`, `forever`, or None when the setting cannot
/// be read and nothing is removed.
#[tauri::command(async)]
pub(crate) fn get_chat_retention() -> Result<Option<String>, String> {
    match client::rpc(Request::ChatRetention) {
        Ok(Event::ChatRetention { keep }) => Ok(keep),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// How much keeping chats for `keep` would remove now.
#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct ChatRetentionPreview {
    rows: u64,
    chats: u64,
    cutoff: u64,
}

#[tauri::command(async)]
pub(crate) fn preview_chat_retention(keep: String) -> Result<ChatRetentionPreview, String> {
    match client::rpc(Request::ChatRetentionPreview { keep }) {
        Ok(Event::ChatRetentionPreview { rows, chats, cutoff }) => Ok(ChatRetentionPreview { rows, chats, cutoff }),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn set_chat_retention(keep: String, cutoff: Option<u64>) -> Result<(), String> {
    match client::rpc(Request::SetChatRetention { keep, cutoff }) {
        Ok(Event::Ok) => Ok(()),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command(async)]
pub(crate) fn storage_files(
    purge: bool,
    card: Option<String>,
    used: bool,
    older_than_days: Option<u32>,
) -> Result<crate::protocol::StorageReport, String> {
    match client::rpc(Request::Storage {
        purge,
        card,
        used,
        older_than_days,
    }) {
        Ok(Event::Storage { report }) => Ok(report),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// Open, merged or closed, and the title, of each GitHub pull request or issue
/// link, read with `gh`. Same length and order as `urls`; a link `gh` cannot
/// read, or that is not one, has no state.
#[tauri::command(async)]
pub(crate) fn link_states(urls: Vec<String>) -> Vec<crate::link_state::LinkState> {
    crate::link_state::link_states(&urls)
}

/// The files the user locked, as full paths.
#[tauri::command(async)]
pub(crate) fn file_locks() -> Result<Vec<String>, String> {
    crate::file_locks::list()
}

/// Lock or unlock a file Crew keeps; the locked files after.
#[tauri::command(async)]
pub(crate) fn set_file_lock(path: String, locked: bool) -> Result<Vec<String>, String> {
    crate::file_locks::set(&path, locked)
}

/// The keys pinned in a bot's archive tab, oldest first.
#[tauri::command(async)]
pub(crate) fn get_pins(agent: String) -> Vec<String> {
    crate::pins::get(&agent)
}

/// Pin or unpin one key of a bot's archive tab; the bot's pins after.
#[tauri::command(async)]
pub(crate) fn set_pin(agent: String, key: String, pinned: bool) -> Result<Vec<String>, String> {
    crate::pins::set(&agent, &key, pinned)
}

/// Forget all of a bot's pins.
#[tauri::command(async)]
pub(crate) fn clear_pins(agent: String) -> Result<(), String> {
    crate::pins::clear(&agent)
}

/// Archive rows the user took off the sheet because the file was gone.
#[tauri::command(async)]
pub(crate) fn get_archive_drops(agent: String) -> Vec<String> {
    crate::archive_drops::get(&agent)
}

/// Take these archive rows off the sheet, and unpin them. The chat is left as it is.
#[tauri::command(async)]
pub(crate) fn drop_archive_items(agent: String, keys: Vec<String>) -> Result<Vec<String>, String> {
    let now = crate::archive_drops::add(&agent, &keys)?;
    crate::pins::forget(&agent, &keys)?;
    Ok(now)
}

/// A bot's marks on its replies and the lessons drawn from them.
#[tauri::command(async)]
pub(crate) fn feedback_get(agent: String) -> crate::feedback::BotFeedback {
    crate::feedback::get(&agent)
}

/// Leaves, changes or (`up: null`) takes back the mark on one reply.
#[tauri::command(async)]
pub(crate) fn feedback_rate(
    agent: String,
    id: String,
    up: Option<bool>,
    reason: Option<String>,
    quote: Option<String>,
) -> Result<crate::feedback::BotFeedback, String> {
    let (reason, quote) = (reason.unwrap_or_default(), quote.unwrap_or_default());
    save_feedback(Request::FeedbackRate { agent: agent.clone(), id, up, reason, quote }, &agent)
}

/// Writes feedback through the daemon, which refuses a secret's value, and
/// reads back what the bot now has.
fn save_feedback(req: Request, agent: &str) -> Result<crate::feedback::BotFeedback, String> {
    match client::rpc(req) {
        Ok(Event::Ok) => Ok(crate::feedback::get(agent)),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// The user writes a lesson line (`id: null`) or rewrites one.
#[tauri::command(async)]
pub(crate) fn feedback_lesson_put(
    agent: String,
    id: Option<String>,
    text: String,
    keep: bool,
) -> Result<crate::feedback::BotFeedback, String> {
    save_feedback(Request::LessonPut { agent: agent.clone(), id, text, keep }, &agent)
}

#[tauri::command(async)]
pub(crate) fn feedback_lesson_pin(agent: String, id: String, pinned: bool) -> Result<crate::feedback::BotFeedback, String> {
    crate::feedback::lesson_pin(&agent, &id, pinned)
}

#[tauri::command(async)]
pub(crate) fn feedback_lesson_remove(agent: String, id: String) -> Result<crate::feedback::BotFeedback, String> {
    crate::feedback::lesson_remove(&agent, &id)
}

/// Puts a line that was pushed out back among the ones the bot reads.
#[tauri::command(async)]
pub(crate) fn feedback_lesson_restore(agent: String, id: String) -> Result<crate::feedback::BotFeedback, String> {
    crate::feedback::lesson_restore(&agent, &id)
}

/// The lesson block as the bot gets it.
#[tauri::command(async)]
pub(crate) fn feedback_reads(agent: String) -> String {
    crate::feedback::block(&agent)
}

/// How far each chat has been read, on any device, by chat key.
#[tauri::command(async)]
pub(crate) fn get_read_marks() -> crate::read_marks::Marks {
    crate::read_marks::get()
}

/// Move a chat's read mark forward to `ts`; the mark after.
#[tauri::command(async)]
pub(crate) fn mark_read(key: String, ts: u64) -> Result<u64, String> {
    crate::read_marks::mark(&key, ts)
}

const DOWNLOAD_LIMIT: u64 = 80 * 1024 * 1024;

fn downloads_dir() -> Result<std::path::PathBuf, String> {
    let home = std::env::var("HOME").map_err(|_| "no home directory".to_string())?;
    Ok(std::path::PathBuf::from(home).join("Downloads"))
}

/// Put a picture or clip in Downloads. `path` is copied; otherwise `data` is
/// the file as a data URL. A name already there gets a numeric suffix.
#[tauri::command(async)]
pub(crate) fn save_to_downloads(
    path: Option<String>,
    name: String,
    data: Option<String>,
) -> Result<String, String> {
    use std::io::Write;
    let dir = downloads_dir()?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // Reject a bad source before creating the file, so a failed save leaves
    // nothing in Downloads.
    enum Source {
        Copy(std::path::PathBuf),
        Bytes(Vec<u8>),
    }
    let source = if let Some(path) = path.filter(|p| !p.is_empty()) {
        // Only what `/api/file` shows: a phone asks through here too, and a
        // copy in Downloads would be served from there.
        let src = crate::web::file_allowed(&crate::paths::expand_tilde(&path))
            .ok_or_else(|| format!("blocked: {path}"))?;
        let meta = std::fs::metadata(&src).map_err(|e| e.to_string())?;
        if !meta.is_file() {
            return Err("not a file".into());
        }
        if meta.len() > DOWNLOAD_LIMIT {
            return Err("file is too large".into());
        }
        Source::Copy(src)
    } else if let Some(data) = data {
        let bytes = crate::avatar::decode_input(&data).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > DOWNLOAD_LIMIT {
            return Err("file is too large".into());
        }
        Source::Bytes(bytes)
    } else {
        return Err("nothing to save".into());
    };
    let (dest, mut file) = crate::paths::create_fresh_file(&dir, &name).map_err(|e| e.to_string())?;
    let written = match source {
        Source::Copy(src) => {
            drop(file);
            std::fs::copy(&src, &dest).map(|_| ())
        }
        Source::Bytes(bytes) => {
            let result = file.write_all(&bytes);
            drop(file);
            result
        }
    };
    if let Err(err) = written {
        let _ = std::fs::remove_file(&dest);
        return Err(err.to_string());
    }
    Ok(dest.to_string_lossy().into_owned())
}

#[tauri::command]
pub(crate) fn save_upload(name: String, data: String) -> Result<String, String> {
    let bytes = crate::avatar::decode_input(&data).map_err(|e| e.to_string())?;
    let dir = crate::paths::home_dir().join("uploads");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stamp = crate::paths::utc_timestamp();
    let safe = crate::paths::safe_agent_id(&name);
    let path =
        crate::paths::write_new_file(&dir, &stamp, &safe, &bytes).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

/// Keeps a long paste as a text file for the bot, as `save_upload` keeps an
/// attachment. Nothing is written when it holds a secret's value: a message
/// is checked as it is sent, and a file it links to is not.
#[tauri::command(async)]
pub(crate) fn save_paste(text: String) -> Result<String, String> {
    save_checked_paste(&text, |text| {
        match client::rpc(Request::SecretCheck { text: text.to_string() }) {
            Ok(Event::Ok) => Ok(()),
            Ok(Event::Error { message }) => Err(message),
            Ok(_) => Err("unexpected daemon response".into()),
            Err(err) => Err(err.to_string()),
        }
    })
}

fn save_checked_paste(
    text: &str,
    check: impl FnOnce(&str) -> Result<(), String>,
) -> Result<String, String> {
    check(text)?;
    crate::web::save_bytes_as("pasted.txt", text.as_bytes()).map_err(|e| e.to_string())
}

/// The app's config and its built UI. The daemon reads the same UI from here
/// to serve it to a phone (`web.rs`), so it is embedded once.
pub(crate) fn context() -> tauri::Context<tauri::Wry> {
    tauri::generate_context!()
}

fn mobile(action: &str, arg: Option<String>) -> Result<serde_json::Value, String> {
    client::ensure_daemon().map_err(|e| e.to_string())?;
    match client::rpc(Request::Mobile {
        action: action.to_string(),
        arg,
    }) {
        Ok(Event::Mobile { info }) => Ok(info),
        Ok(Event::Error { message }) => Err(message),
        Ok(_) => Err("unexpected daemon response".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// Mobile access as it stands: on or off, its addresses, paired devices.
#[tauri::command(async)]
fn mobile_status() -> Result<serde_json::Value, String> {
    mobile("status", None)
}

#[tauri::command(async)]
fn mobile_set(enabled: bool) -> Result<serde_json::Value, String> {
    mobile(if enabled { "on" } else { "off" }, None)
}

/// A new pairing code with its address and QR code.
#[tauri::command(async)]
fn mobile_pair() -> Result<serde_json::Value, String> {
    mobile("pair", None)
}

#[tauri::command(async)]
fn mobile_revoke(id: String) -> Result<serde_json::Value, String> {
    mobile("revoke", Some(id))
}

/// Set or change (`password`, which turns it on) the password a new phone
/// gives with its connection code, or turn the saved one on or off (`None`,
/// `on`). `drop_devices` disconnects the phones
/// already connected. The window's alone: a phone has no `mobile_` command.
#[tauri::command(async)]
fn mobile_password(password: Option<String>, on: bool, drop_devices: bool) -> Result<serde_json::Value, String> {
    let arg = serde_json::json!({ "password": password, "on": on, "dropDevices": drop_devices });
    mobile("password", Some(arg.to_string()))
}

/// Listen with https on the Tailscale name too (port 47824), so a phone can
/// take web notifications. http stays as it is.
#[tauri::command(async)]
fn mobile_set_https(on: bool) -> Result<serde_json::Value, String> {
    mobile(if on { "https_on" } else { "https_off" }, None)
}

/// Stop or resume web notifications to one connected device. Its
/// subscription is kept, so turning it back on needs nothing on the phone.
#[tauri::command(async)]
fn mobile_device_push(id: String, on: bool) -> Result<serde_json::Value, String> {
    mobile(if on { "push_on" } else { "push_off" }, Some(id))
}

/// The window says whether it is the one in front. A phone is not notified
/// of what the user is looking at on the Mac.
#[tauri::command]
pub(crate) fn set_window_active(active: bool) {
    crate::paths::write_window_active(active);
}

/// The `.app` a binary at `Contents/MacOS/<name>` sits in.
fn app_bundle(exe: &std::path::Path) -> Option<std::path::PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    let named = |p: &std::path::Path, n: &str| p.file_name().is_some_and(|f| f == n);
    (named(macos, "MacOS")
        && named(contents, "Contents")
        && bundle.extension().is_some_and(|e| e == "app"))
    .then(|| bundle.to_path_buf())
}

/// Start the app again after an update installed it, the way opening it
/// does: through LaunchServices, without this process's environment. Tauri
/// 2.11's restart ran the new binary as a child of this one. That child was
/// no app to macOS until its window came up, so a click on the Dock icon
/// meanwhile started a second Crew, and it inherited CREW_AGENT_ID from a
/// window opened in a bot's shell.
#[tauri::command(async)]
pub(crate) fn relaunch_app(app: tauri::AppHandle) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if let Some(bundle) = app_bundle(&exe) {
        match std::process::Command::new("/usr/bin/open")
            .arg("-n")
            .arg(&bundle)
            .env_remove("CREW_AGENT_ID")
            .stdin(std::process::Stdio::null())
            .output()
        {
            Ok(out) if out.status.success() => {
                app.exit(0);
                return Ok(());
            }
            Ok(out) => crate::log::append(&format!(
                "relaunch: open {} failed ({}): {}",
                bundle.display(),
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            )),
            Err(err) => crate::log::append(&format!("relaunch: open {}: {err}", bundle.display())),
        }
    }
    // Not in a bundle (a dev build), or LaunchServices refused it.
    app.restart()
}

/// Drop what marks a process as a bot's. Called first, before any thread.
fn forget_agent_env() {
    std::env::remove_var("CREW_AGENT_ID");
}

/// Keep why the daemon would not start, for the window and the log.
fn note_start(start: Result<(), String>) {
    set_start_error(match start {
        Ok(()) => None,
        Err(err) => {
            // A bundled .app discards stderr, so the log is where this stays
            // readable after the fact. The error includes the log tail for the
            // window; writing that tail back into the log duplicated every line.
            eprintln!("crew: {err}");
            let summary = err.lines().next().unwrap_or(err.as_str());
            crate::log::append(&format!("crew: {summary}"));
            Some(err)
        }
    });
}

pub fn run() -> anyhow::Result<()> {
    // The window is the user's, never a bot's. Opened from a bot's shell it
    // inherited CREW_AGENT_ID, took an older daemon as good enough (a bot
    // must not restart it), and passed the id on to every relaunch after an
    // update, so the new version kept talking to the old daemon.
    forget_agent_env();
    // Before anything that makes the window: WebKit finds its page data by the
    // app's bundle identifier, so what the old identifier left is copied first.
    crate::webview_data::carry_over_at_start();
    // A daemon that will not start is a window that opens disconnected, not an
    // app that fails to launch. Returning either of these built nothing at all,
    // so a config this binary cannot parse — or a home directory that cannot be
    // created — looked like the app refusing to open, with no window left to
    // fix it from. Nothing here may use `?` for the same reason.
    //
    // `ensure_home` was reached through `ensure_daemon`, and `setup` writes
    // `ui.pid` into that directory and swallows the failure — on a first launch
    // the pid would go unwritten and the window would notify as if it were
    // closed.
    //
    // The daemon starts beside the window, not before it. Replacing an older
    // daemon after an update waits for it to stop, and a window that waited
    // too looked like an app that never came back; the window shows its
    // connecting state meanwhile, and its ping waits on this same start.
    match crate::paths::ensure_home()
        // `File exists (os error 17)` alone does not say which path, and this
        // is the text the window will be showing.
        .map_err(|err| format!("create {}: {err:#}", crate::paths::home_dir().display()))
    {
        Err(err) => note_start(Err(err)),
        Ok(_) => {
            std::thread::spawn(|| note_start(client::ensure_daemon().map_err(|err| format!("{err:#}"))));
        }
    }
    #[cfg(debug_assertions)]
    crate::ui_dev::ensure_vite()?;
    #[cfg(target_os = "macos")]
    crate::macos_escape::install();
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        // Reads the clipboard for a secret card's 클립보드에서 붙여넣기 without WebKit's paste prompt.
        .plugin(tauri_plugin_clipboard_manager::init())
        .setup(|app| {
            crate::paths::write_ui_pid();
            #[cfg(debug_assertions)]
            crate::ui_dev::attach(app)?;
            #[cfg(target_os = "macos")]
            crate::scroll_phase::install(app);
            let _ = app;
            Ok(())
        })
        .menu(app_menu)
        .on_menu_event(|app, event| {
            use tauri::Emitter;
            let id = event.id().as_ref();
            if let Some(dir) = id.strip_prefix("split-") {
                let _ = app.emit("split", dir);
            }
        })
        .on_window_event(|_window, event| {
            if matches!(event, tauri::WindowEvent::Destroyed) {
                crate::paths::clear_ui_pid();
            }
        })
        .invoke_handler(tauri::generate_handler![
            list_agents,
            send_message,
            hold_message,
            cancel_held,
            stop_agent,
            cancel_queued,
            edit_queued,
            send_queued,
            approve_agent,
            answer_choice,
            undo_answer,
            send_held_now,
            login_start,
            login_input,
            login_cancel,
            login_screen,
            snooze_choice,
            hand_off_choice,
            secret_answer,
            secret_list,
            secret_forget,
            secret_update,
            secret_put,
            account_put,
            account_forget,
            account_pick_forget,
            sweep_find,
            sweep_mask,
            sweep_cancel,
            sweep_open,
            site_icon,
            tell_message,
            get_snapshot,
            get_messages,
            picture_quotes,
            forwards,
            bookmarks,
            set_bookmark,
            get_messages_page,
            daemon_ping,
            note_ui_error,
            reset_agent,
            set_agent,
            set_agent_cli,
            add_agent,
            clone_agent,
            remove_agent,
            set_avatar,
            clear_avatar,
            add_routine,
            remove_routine,
            set_routine_enabled,
            run_routine,
            edit_routine,
            list_routine_runs,
            get_shared_memory,
            set_shared_memory,
            get_group_memory,
            set_group_memory,
            remove_group_memory,
            list_groups,
            set_groups,
            create_group,
            set_group_lead,
            archive_group,
            list_archived_groups,
            archived_mention_names,
            restore_group,
            delete_archived_group,
            archive_bot,
            restore_bot,
            delete_archived_bot,
            get_sub_cleanup,
            set_sub_cleanup,
            keep_sub_bot,
            plan_usage,
            refresh_plan_usage,
            list_models,
            get_fallback_ais,
            get_fallback_standings,
            set_fallback_ais,
            list_templates,
            save_template,
            remove_template,
            search_crew,
            list_skills,
            lookup_skill,
            save_skill,
            remove_skill,
            save_upload,
            save_paste,
            save_to_downloads,
            peek_pending_focus,
            take_pending_focus,
            read_text_file,
            file_stamp,
            locate_file,
            resolve_file,
            reveal_path,
            trash_file,
            file_locks,
            set_file_lock,
            open_path,
            open_url,
            pick_folder,
            path_kinds,
            file_states,
            media_paths,
            storage_files,
            get_chat_retention,
            preview_chat_retention,
            set_chat_retention,
            link_states,
            get_pins,
            set_pin,
            clear_pins,
            get_archive_drops,
            archive_items,
            drop_archive_items,
            feedback_get,
            feedback_rate,
            feedback_lesson_put,
            feedback_lesson_pin,
            feedback_lesson_remove,
            feedback_lesson_restore,
            feedback_reads,
            get_read_marks,
            mark_read,
            set_dock_badge,
            relaunch_app,
            set_locale,
            set_notifications,
            set_lead_only_notify,
            set_push_skip_watching,
            get_notify_prefs,
            set_answer_hold,
            get_answer_hold,
            set_next_suggest,
            get_next_suggest,
            set_user_name,
            set_display_prefs,
            get_display_prefs,
            list_nerd_fonts,
            set_escape_layer,
            scroll_phases,
            remote_probe,
            remote_join,
            remote_list,
            remote_set,
            remote_leave,
            team_memory_get,
            team_memory_set,
            reserve_agent_ids,
            mobile_status,
            mobile_set,
            mobile_pair,
            mobile_revoke,
            mobile_device_push,
            mobile_set_https,
            mobile_password,
            set_window_active
        ])
        .build(context())
        .map_err(|e| anyhow::anyhow!(e))?
        .run(|_, event| {
            // The daemon keeps running; this says the window went, and when.
            if let tauri::RunEvent::Exit = event {
                crate::log::append("ui: the app quit");
            }
        });
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_window_sets_any_effort_a_cli_names() {
        use super::*;
        assert_eq!(parse_effort(None), Ok(None));
        assert_eq!(parse_effort(Some(String::new())), Ok(None));
        for effort in Effort::ALL {
            assert_eq!(parse_effort(Some(effort.as_str().into())), Ok(Some(effort)));
        }
        let err = parse_effort(Some("careful".into())).unwrap_err();
        assert!(err.contains("none, minimal, low, medium, high, xhigh, max, ultra") && err.contains("careful"), "{err}");
    }

    #[test]
    fn a_long_paste_is_written_only_after_the_secret_check() {
        use super::*;
        crate::paths::testing::with_home("save-paste", || {
            let uploads = crate::paths::home_dir().join("uploads");
            let refused = save_checked_paste("a log\nnot-a-real-secret\n", |text| {
                assert!(text.contains("not-a-real-secret"));
                Err("secret-in-text:PW".into())
            });
            assert_eq!(refused, Err("secret-in-text:PW".into()));
            assert!(!uploads.exists(), "a refused paste leaves nothing on disk");

            let text = "`src/a.ts`\r\n\n\n  <br> &amp; **굵게**\t한글 \u{a0}끝 \n\n";
            let path = save_checked_paste(text, |_| Ok(())).unwrap();
            assert!(path.ends_with("-pasted.txt"), "{path}");
            assert_eq!(std::fs::read(&path).unwrap(), text.as_bytes());
        });
    }

    /// The window's new lead is read as `add_agent` reads a new bot.
    #[test]
    fn a_new_lead_from_the_window_is_read_as_a_new_bot() {
        use super::*;
        let input = |cli: &str| NewLeadInput { name: " 대표 ".into(), cli: cli.into(), ..NewLeadInput::default() };
        let bot = new_bot_of(NewLeadInput { effort: Some("high".into()), color: Some(" ".into()), ..input("claude") }).unwrap();
        assert_eq!((bot.name.as_str(), bot.cmd.clone(), bot.effort, bot.headless), ("대표", AgentCli::Claude.default_cmd(), Some(Effort::High), false));
        assert_eq!(bot.avatar_color, None);
        assert!(bot.id.is_empty());
        let custom = new_bot_of(NewLeadInput { cmd: Some("my-ai --print".into()), ..input("custom") }).unwrap();
        assert_eq!(custom.cmd, vec!["my-ai".to_string(), "--print".into()]);
        assert!(new_bot_of(input("bash")).is_err());
        assert!(new_bot_of(NewLeadInput { effort: Some("careful".into()), ..input("claude") }).is_err());
        assert!(new_bot_of(NewLeadInput { shape: Some("blob".into()), ..input("claude") }).is_err());
        assert!(new_bot_of(NewLeadInput { name: "  ".into(), ..input("claude") }).is_err());
        // What the window sends, camel-cased.
        let sent: NewLeadInput = serde_json::from_value(serde_json::json!({"name": "a", "cli": "codex", "quiet": true})).unwrap();
        assert_eq!(sent.quiet, Some(true));
    }

    #[test]
    fn a_relaunch_opens_the_bundle_the_binary_is_in() {
        use std::path::{Path, PathBuf};
        assert_eq!(
            app_bundle(Path::new("/Applications/Crew.app/Contents/MacOS/crew")),
            Some(PathBuf::from("/Applications/Crew.app"))
        );
        // A dev build or a bare binary is no bundle: the plain restart runs it.
        assert_eq!(app_bundle(Path::new("/repo/target/debug/crew")), None);
        assert_eq!(app_bundle(Path::new("/x/Crew/Contents/MacOS/crew")), None);
        assert_eq!(app_bundle(Path::new("/x/Crew.app/Contents/Resources/crew")), None);
    }

    use super::*;

    /// Serialised: `START_ERROR` is process-wide.
    /// The window declares an ACL, so a command in `generate_handler!` that
    /// never makes it into `build.rs` and `capabilities/default.json` is
    /// rejected on every call. Shared memory shipped that way.
    #[test]
    fn every_window_command_is_granted() {
        let src = include_str!("desktop.rs");
        let start = src.find("generate_handler![").expect("handler") + "generate_handler![".len();
        let end = src[start..].find("])").expect("handler end");
        let names: Vec<&str> = src[start..start + end]
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with("//"))
            .map(|line| line.trim_end_matches(','))
            .collect();
        assert!(names.len() > 10, "the handler list was not parsed");
        let build = include_str!("../build.rs");
        let caps = include_str!("../capabilities/default.json");
        for name in names {
            assert!(
                build.contains(&format!("\"{name}\"")),
                "{name} is missing from build.rs"
            );
            let allow = format!("\"allow-{}\"", name.replace('_', "-"));
            assert!(
                caps.contains(&allow),
                "{name} is missing from capabilities ({allow})"
            );
        }
    }

    /// The window runs only the app's own scripts, and the asset protocol shows
    /// of the Crew home only what `/api/file` shows: no keys, settings or logs.
    #[test]
    fn the_window_keeps_to_its_csp_and_asset_scope() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let sec = &conf["app"]["security"];
        let script = sec["csp"]["script-src"].as_str().expect("a CSP");
        assert!(!script.contains("unsafe-inline") && !script.contains("unsafe-eval"), "{script}");
        assert_eq!(sec["csp"]["object-src"], "'none'");
        assert_eq!(sec["csp"]["frame-ancestors"], "'none'");
        let deny: Vec<&str> = sec["assetProtocol"]["scope"]["deny"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d.as_str().unwrap())
            .collect();
        let crew = "$HOME/Library/Application Support/crew";
        assert!(deny.contains(&format!("{crew}/*").as_str()), "the Crew home's own files");
        for dir in ["tls", "secret-sessions", "transcripts", "cli-sessions"] {
            assert!(deny.contains(&format!("{crew}/{dir}/**").as_str()), "{dir}");
        }
        for shown in crate::web::SHOWN_IN_CREW_HOME {
            assert!(!deny.iter().any(|d| d.contains(&format!("/crew/{shown}"))), "{shown} is shown");
        }
        assert!(deny.contains(&"$HOME/Library/Keychains/**"));
        assert_eq!(sec["assetProtocol"]["scope"]["requireLiteralLeadingDot"], true);
    }

    /// Windows reads the same scope rules as the Mac: a leading dot is matched
    /// literally (`.ssh`, `.aws` …), the Crew home's private folders are denied,
    /// and the credentials `AppData` holds are denied too.
    #[test]
    fn the_windows_asset_scope_is_as_shut_as_the_macs() {
        let mac: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let win: serde_json::Value = serde_json::from_str(include_str!("../tauri.windows.conf.json")).unwrap();
        let scope = &win["app"]["security"]["assetProtocol"]["scope"];
        assert_eq!(scope["requireLiteralLeadingDot"], true);
        let deny = |v: &serde_json::Value| -> Vec<String> {
            v["app"]["security"]["assetProtocol"]["scope"]["deny"]
                .as_array()
                .unwrap()
                .iter()
                .map(|d| d.as_str().unwrap().to_string())
                .collect()
        };
        let (mac_deny, win_deny) = (deny(&mac), deny(&win));
        // Every private folder of the Crew home the Mac denies, Windows denies.
        for d in mac_deny.iter().filter_map(|d| d.split_once("/crew/").map(|(_, rest)| rest)) {
            assert!(win_deny.iter().any(|w| w.ends_with(&format!("/crew/{d}"))), "{d}");
        }
        for want in ["$HOME/_netrc", "$APPDATA/gcloud/**", "$APPDATA/GitHub CLI/**", "$APPDATA/Microsoft/Credentials/**"] {
            assert!(win_deny.iter().any(|d| d == want), "{want}");
        }
    }

    /// A window and a phone read the alert switches from the daemon's files, and
    /// the two setters write them: one value, whoever changed it last.
    #[test]
    fn the_alert_switches_are_the_daemons_files() {
        crate::paths::testing::with_home("notify-prefs", || {
            let now = |p: NotifyPrefs| (p.enabled, p.lead_only);
            assert_eq!(now(get_notify_prefs()), (true, false), "a first launch");
            set_lead_only_notify(true).unwrap();
            assert_eq!(now(get_notify_prefs()), (true, true));
            set_notifications(false).unwrap();
            assert_eq!(now(get_notify_prefs()), (false, true));
            set_lead_only_notify(false).unwrap();
            set_notifications(true).unwrap();
            assert_eq!(now(get_notify_prefs()), (true, false));
            // As the window reads it.
            set_lead_only_notify(true).unwrap();
            let json = serde_json::to_string(&get_notify_prefs()).unwrap();
            assert_eq!(json, r#"{"enabled":true,"leadOnly":true,"pushSkipWatching":true}"#);
            set_push_skip_watching(false).unwrap();
            assert!(!get_notify_prefs().push_skip_watching);
            set_push_skip_watching(true).unwrap();
            assert!(get_notify_prefs().push_skip_watching);
        });
    }

    /// The archive asks the window's own rule for each file, and a path the
    /// rule shuts out is blocked without a look at the disk, so a hidden file
    /// that is there and one that is not answer alike.
    #[cfg(unix)]
    #[test]
    fn file_states_say_exists_missing_or_blocked() {
        let _home = crate::paths::testing::temp_home("desktop");
        use crate::web::FileState::*;
        let dir = std::env::temp_dir().join(format!("cw-fe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".hidden")).unwrap();
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        std::fs::write(dir.join(".hidden/b.txt"), "b").unwrap();
        std::os::unix::fs::symlink("/etc/hosts", dir.join("out.txt")).unwrap();
        let p = |name: &str| dir.join(name).to_string_lossy().into_owned();
        let got = file_states(vec![
            p("a.txt"),
            p("missing.txt"),
            p(".hidden/b.txt"),
            p(".hidden/none.txt"),
            p("sub"),
            p("out.txt"),
            format!("{}/sub/../../../../../../../../../etc/hosts", dir.display()),
            "/etc/hosts".into(),
            "/etc/not-there-at-all".into(),
            format!("  {}  ", p("a.txt")),
            "relative/a.txt".into(),
            String::new(),
        ]);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            got,
            vec![
                Exists, Missing, Blocked, Blocked, Missing, Blocked, Blocked, Blocked, Blocked,
                Exists, Missing, Missing,
            ]
        );
        let json = serde_json::to_string(&got[..3]).unwrap();
        assert_eq!(json, r#"["exists","missing","blocked"]"#);
    }

    /// Ids for a template's bots are free now and of each other, even when two
    /// bots share a name.
    #[test]
    fn reserved_ids_do_not_collide() {
        let mut taken = vec!["dev".to_string()];
        let ids = reserve_ids(&["Dev".into(), "Dev".into(), "QA".into()], &mut taken);
        assert_eq!(ids.len(), 3);
        assert!(!ids.contains(&"dev".to_string()), "{ids:?}");
        let mut seen = ids.clone();
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), 3, "{ids:?}");
        assert!(ids.iter().all(|id| crate::config::valid_agent_id(id)), "{ids:?}");
    }

    #[test]
    fn a_dropped_path_is_a_folder_a_file_or_gone() {
        let dir = std::env::temp_dir().join(format!("crew-path-kind-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("13_쿠폰팩 1.png");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(path_kind(&dir), "dir");
        assert_eq!(path_kind(&file), "file");
        assert_eq!(path_kind(&dir.join("gone")), "missing");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_recorded_start_reason_outranks_the_bare_socket_error() {
        set_start_error(Some("parse agents.json: expected value".into()));
        assert_eq!(
            ping_failure("cannot connect to daemon at /x/crew.sock".into()),
            "parse agents.json: expected value"
        );

        // Cleared once a daemon has answered: a later disconnect is a new
        // failure, and the old note would blame a file already fixed.
        set_start_error(None);
        assert_eq!(
            ping_failure("cannot connect to daemon at /x/crew.sock".into()),
            "cannot connect to daemon at /x/crew.sock"
        );
    }

    #[test]
    fn a_picked_folder_keeps_root_and_drops_a_cancel() {
        assert_eq!(folder_from_picker("").as_deref(), None);
        assert_eq!(folder_from_picker("  \n").as_deref(), None);
        assert_eq!(
            folder_from_picker("/Users/a/app/\n").as_deref(),
            Some("/Users/a/app")
        );
        assert_eq!(folder_from_picker("/\n").as_deref(), Some("/"));
        let script = choose_folder_script("그룹 폴더");
        assert!(script.contains("그룹 폴더"));
        assert!(script.contains("-128"));
    }

    #[test]
    fn a_folder_prompt_cannot_end_the_applescript_string() {
        let script = choose_folder_script("작업 \"폴더\" \\ 골라\n줘");
        assert!(script.contains(r#"prompt "작업 \"폴더\" \\ 골라 줘")"#), "{script}");
    }

    #[test]
    fn a_web_or_mail_link_is_one_open_argument() {
        assert_eq!(
            web_url("https://example.com/a?b=1#c").unwrap(),
            "https://example.com/a?b=1#c"
        );
        assert_eq!(
            web_url("  HTTP://Example.com  ").unwrap(),
            "HTTP://Example.com"
        );
        assert_eq!(
            web_url("mailto:a@b.co?subject=hi").unwrap(),
            "mailto:a@b.co?subject=hi"
        );
    }

    #[test]
    fn anything_but_a_web_link_stays_closed() {
        for bad in [
            "",
            "   ",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "https://example.com extra",
            "https://example.com\nopen",
            "https://",
            "http:///",
            "mailto:",
            "/tmp/x",
            "notes.md",
        ] {
            assert!(web_url(bad).is_err(), "{bad}");
        }
    }

    /// The rule from the module header, checked against the file itself: a
    /// command that waits on the daemon or a child process must not hold the
    /// main thread. Adding one is a single missing token away from freezing
    /// the window, and the symptom — a UI that stops repainting while a daemon
    /// is slow — reads as anything but a missing attribute.
    #[test]
    fn no_command_waits_on_the_main_thread() {
        let src = include_str!("desktop.rs");
        let mut offenders = Vec::new();
        for block in src.split("#[tauri::command]\n").skip(1) {
            let body = block.split("\n}\n").next().unwrap_or(block);
            if body.contains("client::rpc")
                || body.contains("client::ensure_daemon")
                || body.contains("process::Command")
            {
                let name = body
                    .split_once("fn ")
                    .and_then(|(_, rest)| rest.split_once(['(', '<']))
                    .map(|(name, _)| name)
                    .unwrap_or("?");
                offenders.push(name.to_string());
            }
        }
        assert!(
            offenders.is_empty(),
            "these wait on the main thread; \
             declare them #[tauri::command(async)]: {offenders:?}"
        );
    }
}
