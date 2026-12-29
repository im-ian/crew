use std::fs;
use std::path::Path;

use anyhow::bail;
use serde::de::Deserializer;
use serde::{Deserialize, Serialize, Serializer};

use crate::paths;

/// Saved order of bots that sit in no folder. Not a group a person named.
pub const UNGROUPED_ID: &str = "__ungrouped";

/// Whether bots in a group work in a git worktree.
/// `Unset` is an old group with no value yet. The first load writes `On` or
/// `Off` from the legacy app file and does not follow that file again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorktreeChoice {
    On,
    Off,
    #[default]
    Unset,
}

impl WorktreeChoice {
    fn is_unset(&self) -> bool {
        *self == Self::Unset
    }
}

impl Serialize for WorktreeChoice {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(match self {
            Self::On => "on",
            Self::Off => "off",
            // Not written on a group: `is_unset` skips the field.
            Self::Unset => "unset",
        })
    }
}

impl<'de> Deserialize<'de> for WorktreeChoice {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Ok(match raw.as_str() {
            "on" => Self::On,
            "off" => Self::Off,
            _ => Self::Unset,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidebarGroup {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub items: Vec<String>,
    /// Working folder for the group's bots. A group need not have one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The bot id that leads this group. Its row stays shown when the group
    /// is collapsed. Not the router "representative", which is per router.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead: Option<String>,
    /// `On` or `Off`. `Unset` is filled in once from the legacy app file.
    #[serde(default, skip_serializing_if = "WorktreeChoice::is_unset")]
    pub worktree: WorktreeChoice,
}

pub fn load() -> anyhow::Result<Vec<SidebarGroup>> {
    let path = paths::groups_path();
    let mut groups = load_from(&path)?;
    if stamp_unset_worktrees(&mut groups) {
        save_to(&path, &groups)?;
    }
    Ok(groups)
}

/// The first time a group is read with no choice, write the app setting it
/// was following. `$CREW_HOME/worktree` of `on` is on. A missing file, or
/// any other contents, is off. A group that already says on or off stays.
fn stamp_unset_worktrees(groups: &mut [SidebarGroup]) -> bool {
    let choice = if paths::worktrees_enabled() {
        WorktreeChoice::On
    } else {
        WorktreeChoice::Off
    };
    let mut changed = false;
    for group in groups.iter_mut() {
        if group.id == UNGROUPED_ID || group.worktree != WorktreeChoice::Unset {
            continue;
        }
        group.worktree = choice;
        changed = true;
    }
    changed
}

pub fn save(groups: &[SidebarGroup]) -> anyhow::Result<()> {
    paths::ensure_home()?;
    save_to(&paths::groups_path(), groups)
}

pub fn load_from(path: &Path) -> anyhow::Result<Vec<SidebarGroup>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(path)?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let mut groups: Vec<SidebarGroup> = serde_json::from_str(trimmed)?;
    drop_channel_items(&mut groups);
    drop_stray_leads(&mut groups);
    Ok(groups)
}

/// Old sidebar folders could point at a group chat. Those chats are gone,
/// so a `channel:` key would render as an empty row.
fn drop_channel_items(groups: &mut [SidebarGroup]) {
    for group in groups {
        group.items.retain(|item| !item.starts_with("channel:"));
    }
}

/// A lead has to sit in its group. A bot that moved out or was deleted
/// leads nothing.
fn drop_stray_leads(groups: &mut [SidebarGroup]) {
    for group in groups {
        let held = group
            .lead
            .as_deref()
            .is_some_and(|lead| holds(group, lead));
        if !held {
            group.lead = None;
        }
    }
}

/// Append a folder. `name` gains a ` 2` suffix when that name is taken.
/// Each bot is removed from every other folder, including `__ungrouped`,
/// so it sits in the new one only.
pub fn add_group(
    groups: &mut Vec<SidebarGroup>,
    name: &str,
    bot_ids: &[String],
    now_ms: u128,
) -> anyhow::Result<SidebarGroup> {
    let name = name.trim();
    if name.is_empty() {
        bail!("group name is empty");
    }
    let name = unique_group_name(groups, name);
    let id = new_group_id(groups, now_ms);
    let mut items = Vec::new();
    for bot in bot_ids {
        let key = format!("agent:{bot}");
        if items.iter().any(|item: &String| item == &key) {
            continue;
        }
        for group in groups.iter_mut() {
            group.items.retain(|item| item != &key);
        }
        items.push(key);
    }
    let created = SidebarGroup {
        id,
        name,
        collapsed: false,
        items,
        path: None,
        lead: None,
        worktree: WorktreeChoice::On,
    };
    groups.push(created.clone());
    drop_stray_leads(groups);
    Ok(created)
}

/// Put bot `bot` in group `to`, out of every other group and the loose rows,
/// or with `None` take it out of its group and put it last among the loose
/// rows. A lead that leaves its group leads it no more. False: it was
/// already there, and nothing changed.
pub fn move_member(
    groups: &mut Vec<SidebarGroup>,
    bot: &str,
    to: Option<&str>,
) -> anyhow::Result<bool> {
    let key = format!("agent:{bot}");
    match to {
        Some(to) => {
            let Some(at) = groups
                .iter()
                .position(|g| g.id == to && g.id != UNGROUPED_ID)
            else {
                bail!("There is no group {to}. Check the id with crew group list.");
            };
            if groups[at].items.contains(&key) {
                return Ok(false);
            }
            for group in groups.iter_mut() {
                group.items.retain(|item| item != &key);
            }
            groups[at].items.push(key);
        }
        None => {
            if group_of(groups, bot).is_none() {
                return Ok(false);
            }
            for group in groups.iter_mut() {
                group.items.retain(|item| item != &key);
            }
            match groups.last_mut().filter(|g| g.id == UNGROUPED_ID) {
                Some(loose) => loose.items.push(key),
                None => groups.push(SidebarGroup {
                    id: UNGROUPED_ID.into(),
                    name: String::new(),
                    collapsed: false,
                    items: vec![key],
                    path: None,
                    lead: None,
                    worktree: WorktreeChoice::Unset,
                }),
            }
        }
    }
    drop_stray_leads(groups);
    Ok(true)
}

/// Take bot `bot` out of every group and the loose rows: it was not made.
pub fn forget_member(groups: &mut [SidebarGroup], bot: &str) -> bool {
    let key = format!("agent:{bot}");
    let mut changed = false;
    for group in groups.iter_mut() {
        let before = group.items.len();
        group.items.retain(|item| item != &key);
        changed |= group.items.len() != before;
    }
    drop_stray_leads(groups);
    changed
}

/// Where a bot sits in a layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    In(String),
    Loose,
    Nowhere,
}

/// Where bot `bot` sits in `groups`.
pub fn place_of(groups: &[SidebarGroup], bot: &str) -> Place {
    let key = format!("agent:{bot}");
    if let Some(g) = group_of(groups, bot) {
        return Place::In(g.id.clone());
    }
    if groups.iter().any(|g| g.id == UNGROUPED_ID && g.items.contains(&key)) {
        return Place::Loose;
    }
    Place::Nowhere
}

/// Put bot `bot` where `place` says: last among the loose rows for
/// `Loose`, out of every row for `Nowhere` or a group that is gone.
pub fn put_at(groups: &mut Vec<SidebarGroup>, bot: &str, place: &Place) {
    forget_member(groups, bot);
    match place {
        Place::In(id) if groups.iter().any(|g| g.id == *id && g.id != UNGROUPED_ID) => {
            let _ = move_member(groups, bot, Some(id));
        }
        Place::Loose => {
            let key = format!("agent:{bot}");
            match groups.last_mut().filter(|g| g.id == UNGROUPED_ID) {
                Some(loose) => loose.items.push(key),
                None => groups.push(SidebarGroup {
                    id: UNGROUPED_ID.into(),
                    name: String::new(),
                    collapsed: false,
                    items: vec![key],
                    path: None,
                    lead: None,
                    worktree: WorktreeChoice::Unset,
                }),
            }
        }
        _ => {}
    }
}

/// The sidebar's top level of `groups`, as the window shows it: each group,
/// and each loose bot, in order.
pub fn rail_index(groups: &[SidebarGroup], bot: &str) -> Option<usize> {
    let key = format!("agent:{bot}");
    let mut at = 0;
    for group in groups {
        if group.id != UNGROUPED_ID {
            at += 1;
            continue;
        }
        if let Some(i) = group.items.iter().position(|item| item == &key) {
            return Some(at + i);
        }
        at += group.items.len();
    }
    None
}

/// Put bot `bot` back at place `at`: among group `to`'s bots, or with `None`
/// among the sidebar's groups and loose bots. No place, or one past the end,
/// is last. A group that is gone leaves it loose, last.
pub fn place_back(groups: &mut Vec<SidebarGroup>, bot: &str, to: Option<&str>, at: Option<usize>) {
    forget_member(groups, bot);
    let key = format!("agent:{bot}");
    let mut at = at;
    if let Some(to) = to {
        if let Some(group) = groups.iter_mut().find(|g| g.id == to && g.id != UNGROUPED_ID) {
            let at = at.unwrap_or(usize::MAX).min(group.items.len());
            group.items.insert(at, key);
            return;
        }
        at = None;
    }
    let loose = |items: Vec<String>| SidebarGroup {
        id: UNGROUPED_ID.into(),
        name: String::new(),
        collapsed: false,
        items,
        path: None,
        lead: None,
        worktree: WorktreeChoice::Unset,
    };
    let mut left = at.unwrap_or(usize::MAX);
    for i in 0..groups.len() {
        if groups[i].id == UNGROUPED_ID {
            if left <= groups[i].items.len() {
                groups[i].items.insert(left, key);
                return;
            }
            left -= groups[i].items.len();
        } else if left == 0 {
            groups.insert(i, loose(vec![key]));
            return;
        } else {
            left -= 1;
        }
    }
    match groups.last_mut().filter(|g| g.id == UNGROUPED_ID) {
        Some(last) => last.items.push(key),
        None => groups.push(loose(vec![key])),
    }
}

/// The window's layout, written over what is on disk now. `base` is the
/// layout the window last read or wrote. A bot someone else placed since
/// (the daemon's `crew agent add --group`, `crew group join|leave`, a failed
/// make taking it out), and that the window left where `base` had it, keeps
/// the place it has on disk; a group someone else made since, that the
/// window does not have, is kept. What the window changed itself stands.
pub fn merge_window_layout(incoming: &mut Vec<SidebarGroup>, base: &[SidebarGroup], on_disk: &[SidebarGroup]) {
    let ids = |gs: &[SidebarGroup]| -> std::collections::HashSet<String> {
        gs.iter().filter(|g| g.id != UNGROUPED_ID).map(|g| g.id.clone()).collect()
    };
    let (in_base, in_window) = (ids(base), ids(incoming));
    for g in on_disk.iter().filter(|g| g.id != UNGROUPED_ID) {
        if !in_base.contains(&g.id) && !in_window.contains(&g.id) {
            // Its bots come in one by one below, where the window left them.
            incoming.push(SidebarGroup { items: Vec::new(), ..g.clone() });
        }
    }
    let bots: std::collections::BTreeSet<String> = on_disk
        .iter()
        .chain(base)
        .flat_map(|g| g.items.iter())
        .filter_map(|k| k.strip_prefix("agent:").map(str::to_string))
        .collect();
    for bot in bots {
        let (was, now, theirs) = (place_of(base, &bot), place_of(incoming, &bot), place_of(on_disk, &bot));
        // A bot the window has not placed yet shows loose. That is no choice
        // of the window's: a group someone else put it in since stands.
        let shown_loose = was == Place::Nowhere && now == Place::Loose && matches!(theirs, Place::In(_));
        if theirs == was || (now != was && !shown_loose) {
            continue;
        }
        // Into a group the window took away: it stays where the window has it.
        if let Place::In(id) = &theirs {
            if !incoming.iter().any(|g| g.id == *id) {
                continue;
            }
        }
        put_at(incoming, &bot, &theirs);
    }
    // A lead that came with a group someone else made, and its bot.
    for g in on_disk.iter().filter(|g| !in_base.contains(&g.id) && !in_window.contains(&g.id)) {
        if let Some(there) = incoming.iter_mut().find(|x| x.id == g.id) {
            there.lead = g.lead.clone();
        }
    }
    // A lead someone else changed since the window read the file stands,
    // unless the window changed that group's lead too.
    for g in on_disk.iter().filter(|g| g.id != UNGROUPED_ID) {
        let Some(was) = base.iter().find(|b| b.id == g.id) else {
            continue;
        };
        if let Some(there) = incoming.iter_mut().find(|x| x.id == g.id) {
            if g.lead != was.lead && there.lead == was.lead {
                there.lead = g.lead.clone();
                // It sits first, as the daemon put it.
                if let Some(lead) = &g.lead {
                    lead_first(there, lead);
                }
            }
        }
    }
    drop_stray_leads(incoming);
}

/// The window saves the whole layout as it has it. A bot the daemon put in a
/// group since the window last read the file is not in that layout at all,
/// so writing it as it is would drop the bot from its group. Each such bot,
/// one that exists and sits in a group of `on_disk` the window still has,
/// stays there. A bot the window has anywhere is the window's to place.
pub fn keep_members_put_elsewhere(
    incoming: &mut [SidebarGroup],
    on_disk: &[SidebarGroup],
    exists: impl Fn(&str) -> bool,
) {
    let mut placed: std::collections::HashSet<String> = incoming
        .iter()
        .flat_map(|g| g.items.iter().cloned())
        .collect();
    for group in on_disk.iter().filter(|g| g.id != UNGROUPED_ID) {
        for key in &group.items {
            let Some(bot) = key.strip_prefix("agent:") else {
                continue;
            };
            if placed.contains(key) || !exists(bot) {
                continue;
            }
            if let Some(there) = incoming.iter_mut().find(|g| g.id == group.id) {
                there.items.push(key.clone());
                placed.insert(key.clone());
            }
        }
    }
}

/// Puts `lead`'s row first in `group`, the rest in their order. A bot not
/// in the group changes nothing.
pub fn lead_first(group: &mut SidebarGroup, lead: &str) {
    let key = format!("agent:{lead}");
    if let Some(at) = group.items.iter().position(|k| *k == key) {
        let row = group.items.remove(at);
        group.items.insert(0, row);
    }
}

/// Holds `groups.json.lock` until dropped, so the daemon, the window's app
/// and the CLI read, change and write the file one at a time.
pub struct FileHold {
    file: Option<fs::File>,
}

impl Drop for FileHold {
    fn drop(&mut self) {
        if let Some(file) = self.file.take() {
            crate::sys::lock::unlock(&file);
        }
    }
}

/// Waits for the other writers. A lock file that cannot be opened holds
/// nothing, and the write goes on as it did before there was one.
pub fn hold_file() -> FileHold {
    hold_path(paths::groups_path().with_extension("json.lock"))
}

/// The same for another file of the Crew home, by the lock file beside it.
pub(crate) fn hold_path(path: std::path::PathBuf) -> FileHold {
    let _ = paths::ensure_home();
    let file = fs::OpenOptions::new().create(true).truncate(false).write(true).open(path).ok();
    let file = file.filter(crate::sys::lock::lock_waiting);
    FileHold { file }
}

/// Read, change and write `groups.json`, one change at a time across the
/// daemon, the window and the CLI.
pub fn update<R>(f: impl FnOnce(&mut Vec<SidebarGroup>) -> anyhow::Result<R>) -> anyhow::Result<R> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _all = hold_file();
    let mut groups = load()?;
    let out = f(&mut groups)?;
    save(&groups)?;
    Ok(out)
}

/// The folder `agent_id` sits in, read from disk. Loose bots have none.
pub fn folder_of(agent_id: &str) -> Option<SidebarGroup> {
    let groups = load().ok()?;
    group_of(&groups, agent_id).cloned()
}

/// Whether bot `agent_id` sits in `folder`.
pub fn holds(folder: &SidebarGroup, agent_id: &str) -> bool {
    let key = format!("agent:{agent_id}");
    folder.items.iter().any(|item| item == &key)
}

/// The folder `agent_id` sits in, out of `groups`. Loose bots have none.
pub fn group_of<'a>(groups: &'a [SidebarGroup], agent_id: &str) -> Option<&'a SidebarGroup> {
    let key = format!("agent:{agent_id}");
    groups
        .iter()
        .find(|g| g.id != UNGROUPED_ID && g.items.iter().any(|item| item == &key))
}

/// Bot `agent_id` sits in a group another bot leads. With lead-only
/// notifications on, its finishes stay quiet and the lead speaks for it.
pub fn led_by_another(groups: &[SidebarGroup], agent_id: &str) -> bool {
    group_of(groups, agent_id)
        .and_then(|g| g.lead.as_deref())
        .is_some_and(|lead| lead != agent_id)
}

pub(crate) fn unique_group_name(groups: &[SidebarGroup], base: &str) -> String {
    let taken: std::collections::HashSet<&str> = groups.iter().map(|g| g.name.as_str()).collect();
    if !taken.contains(base) {
        return base.to_string();
    }
    let mut n = 2u32;
    loop {
        let cand = format!("{base} {n}");
        if !taken.contains(cand.as_str()) {
            return cand;
        }
        n += 1;
    }
}

pub(crate) fn new_group_id(groups: &[SidebarGroup], now_ms: u128) -> String {
    let taken: std::collections::HashSet<&str> = groups.iter().map(|g| g.id.as_str()).collect();
    let base = format!("g{now_ms:x}");
    if !taken.contains(base.as_str()) {
        return base;
    }
    let mut n = 2u32;
    loop {
        let cand = format!("{base}-{n}");
        if !taken.contains(cand.as_str()) {
            return cand;
        }
        n += 1;
    }
}

pub fn save_to(path: &Path, groups: &[SidebarGroup]) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut groups = groups.to_vec();
    drop_channel_items(&mut groups);
    drop_stray_leads(&mut groups);
    let raw = serde_json::to_string_pretty(&groups)?;
    // Whole or not at all: the window and the daemon both read it.
    paths::write_atomic(path, (raw + "\n").as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_is_empty() {
        let dir = std::env::temp_dir().join(format!("crew-groups-{}", std::process::id()));
        let path = dir.join("missing.json");
        let _ = fs::remove_file(&path);
        assert!(load_from(&path).unwrap().is_empty());
    }

    #[test]
    fn roundtrip() {
        let dir = std::env::temp_dir().join(format!("crew-groups-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("groups.json");
        let groups = vec![SidebarGroup {
            id: "g1".into(),
            name: "작업".into(),
            collapsed: true,
            items: vec!["agent:grok".into(), "channel:room".into()],
            path: None,
            lead: None,
            worktree: WorktreeChoice::On,
        }];
        save_to(&path, &groups).unwrap();
        let loaded = load_from(&path).unwrap();
        assert_eq!(loaded[0].id, "g1");
        assert_eq!(loaded[0].items, vec!["agent:grok".to_string()]);
        let _ = fs::remove_file(&path);
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn defaults_collapsed_and_items() {
        let groups: Vec<SidebarGroup> =
            serde_json::from_str(r#"[{"id":"g1","name":"개인"}]"#).unwrap();
        assert!(!groups[0].collapsed);
        assert!(groups[0].items.is_empty());
    }

    #[test]
    fn add_group_moves_bots_and_uniquifies_the_name() {
        let mut groups = vec![
            SidebarGroup {
                id: UNGROUPED_ID.into(),
                name: String::new(),
                collapsed: false,
                items: vec!["agent:a2".into()],
                path: None,
                lead: None,
                worktree: WorktreeChoice::On,
            },
            SidebarGroup {
                id: "g1".into(),
                name: "작업".into(),
                collapsed: false,
                items: vec!["agent:a1".into(), "channel:room".into()],
                path: None,
                lead: None,
                worktree: WorktreeChoice::On,
            },
        ];
        let created = add_group(
            &mut groups,
            "작업",
            &["a1".into(), "a2".into(), "a1".into()],
            0xabc,
        )
        .unwrap();
        assert_eq!(created.id, "gabc");
        assert_eq!(created.name, "작업 2");
        assert_eq!(
            created.items,
            vec!["agent:a1".to_string(), "agent:a2".to_string()]
        );
        assert_eq!(groups[0].items, Vec::<String>::new());
        assert_eq!(groups[1].items, vec!["channel:room".to_string()]);
        assert_eq!(groups[2].id, "gabc");
    }

    #[test]
    fn add_group_rejects_a_blank_name_and_avoids_a_taken_id() {
        let mut groups = vec![SidebarGroup {
            id: "g1".into(),
            name: "개인".into(),
            collapsed: false,
            items: vec![],
            path: None,
            lead: None,
            worktree: WorktreeChoice::On,
        }];
        assert!(add_group(&mut groups, "  ", &[], 1).is_err());
        assert_eq!(groups.len(), 1);
        let created = add_group(&mut groups, "다른", &[], 1).unwrap();
        assert_eq!(created.id, "g1-2");
        assert_eq!(created.name, "다른");
    }

    #[test]
    fn a_group_folder_roundtrips_and_an_old_group_has_none() {
        let plain: Vec<SidebarGroup> =
            serde_json::from_str(r#"[{"id":"g1","name":"개인"}]"#).unwrap();
        assert_eq!(plain[0].path, None);
        let dir = std::env::temp_dir().join(format!("crew-groups-path-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("groups.json");
        let groups = vec![SidebarGroup {
            id: "g1".into(),
            name: "app".into(),
            collapsed: false,
            items: vec![],
            path: Some("/tmp/app".into()),
            lead: None,
            worktree: WorktreeChoice::On,
        }];
        save_to(&path, &groups).unwrap();
        let loaded = load_from(&path).unwrap();
        assert_eq!(loaded[0].path.as_deref(), Some("/tmp/app"));
        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains("/tmp/app"));
        let _ = fs::remove_file(&path);
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn group_of_skips_loose_bots() {
        let groups = vec![
            SidebarGroup {
                id: UNGROUPED_ID.into(),
                name: String::new(),
                collapsed: false,
                items: vec!["agent:loose".into()],
                path: None,
                lead: None,
                worktree: WorktreeChoice::On,
            },
            SidebarGroup {
                id: "g1".into(),
                name: "app".into(),
                collapsed: false,
                items: vec!["agent:a1".into()],
                path: Some("/tmp/app".into()),
                lead: None,
                worktree: WorktreeChoice::On,
            },
        ];
        assert_eq!(group_of(&groups, "a1").map(|g| g.id.as_str()), Some("g1"));
        assert!(group_of(&groups, "loose").is_none());
        assert!(group_of(&groups, "a").is_none());
    }

    #[test]
    fn load_drops_channel_items() {
        let groups: Vec<SidebarGroup> = serde_json::from_str(
            r#"[{"id":"g1","name":"작업","items":["agent:grok","channel:room"]}]"#,
        )
        .unwrap();
        let mut groups = groups;
        drop_channel_items(&mut groups);
        assert_eq!(groups[0].items, vec!["agent:grok".to_string()]);
    }

    #[test]
    fn a_lead_roundtrips_and_one_outside_its_group_is_dropped() {
        let dir = std::env::temp_dir().join(format!("crew-groups-lead-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("groups.json");
        let groups = vec![
            SidebarGroup {
                id: "g1".into(),
                name: "app".into(),
                collapsed: true,
                items: vec!["agent:a1".into(), "agent:a2".into()],
                path: None,
                lead: Some("a2".into()),
                worktree: WorktreeChoice::On,
            },
            SidebarGroup {
                id: "g2".into(),
                name: "web".into(),
                collapsed: false,
                items: vec!["agent:b1".into()],
                path: None,
                lead: Some("gone".into()),
                worktree: WorktreeChoice::On,
            },
        ];
        save_to(&path, &groups).unwrap();
        let loaded = load_from(&path).unwrap();
        assert_eq!(loaded[0].lead.as_deref(), Some("a2"));
        assert_eq!(loaded[1].lead, None);
        let raw = fs::read_to_string(&path).unwrap();
        assert_eq!(raw.matches("\"lead\"").count(), 1);
        let _ = fs::remove_file(&path);
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn only_a_bot_another_one_leads_is_led() {
        let group = |id: &str, items: &[&str], lead: Option<&str>| SidebarGroup {
            id: id.into(),
            name: id.into(),
            collapsed: false,
            items: items.iter().map(|b| format!("agent:{b}")).collect(),
            path: None,
            lead: lead.map(Into::into),
            worktree: WorktreeChoice::On,
        };
        let groups = vec![
            group("g1", &["a1", "a2"], Some("a2")),
            group("g2", &["b1"], None),
            group(UNGROUPED_ID, &["c1"], None),
        ];
        assert!(led_by_another(&groups, "a1"));
        assert!(!led_by_another(&groups, "a2"), "the lead itself");
        assert!(!led_by_another(&groups, "b1"), "a group with no lead");
        assert!(!led_by_another(&groups, "c1"), "a bot in no group");
        assert!(!led_by_another(&groups, "zz"), "a bot the layout lacks");
    }

    #[test]
    fn an_unset_group_copies_the_old_app_setting_once() {
        let plain: Vec<SidebarGroup> =
            serde_json::from_str(r#"[{"id":"g1","name":"개인"}]"#).unwrap();
        assert_eq!(plain[0].worktree, WorktreeChoice::Unset);
        let unknown: Vec<SidebarGroup> =
            serde_json::from_str(r#"[{"id":"g1","name":"개인","worktree":"later"}]"#).unwrap();
        assert_eq!(unknown[0].worktree, WorktreeChoice::Unset);

        crate::paths::testing::with_home("wt-migrate", || {
            let path = crate::paths::groups_path();
            let write = |body: &str| fs::write(&path, body).unwrap();
            let has = |want: &str| {
                let raw = fs::read_to_string(&path).unwrap();
                assert!(raw.contains(&format!("\"worktree\": \"{want}\"")), "{raw}");
                assert!(!raw.contains("unset"), "{raw}");
            };

            write(
                r#"[{"id":"__ungrouped","name":"","items":["agent:loose"]},{"id":"g1","name":"개인"},{"id":"kept","name":"유지","worktree":"off"}]"#,
            );
            crate::paths::write_worktrees_enabled(true);
            let loaded = load().unwrap();
            assert_eq!(loaded[0].worktree, WorktreeChoice::Unset, "loose rows are not a group");
            assert_eq!(loaded[1].worktree, WorktreeChoice::On);
            assert_eq!(loaded[2].worktree, WorktreeChoice::Off, "a set group stays");
            has("on");
            crate::paths::write_worktrees_enabled(false);
            assert_eq!(load().unwrap()[1].worktree, WorktreeChoice::On, "already copied");

            write(r#"[{"id":"g1","name":"개인"}]"#);
            assert_eq!(load().unwrap()[0].worktree, WorktreeChoice::Off);
            has("off");

            write(r#"[{"id":"g1","name":"개인"}]"#);
            fs::remove_file(crate::paths::worktree_path()).unwrap();
            assert_eq!(load().unwrap()[0].worktree, WorktreeChoice::Off, "no file is off");
            has("off");
        });
    }

    #[test]
    fn a_new_group_starts_with_worktrees_on() {
        let mut groups = Vec::new();
        let created = add_group(&mut groups, "새", &[], 1).unwrap();
        assert_eq!(created.worktree, WorktreeChoice::On);
    }

    #[test]
    fn a_group_without_a_lead_reads_as_none() {
        let groups: Vec<SidebarGroup> =
            serde_json::from_str(r#"[{"id":"g1","name":"개인"}]"#).unwrap();
        assert_eq!(groups[0].lead, None);
    }

    fn g(id: &str, items: &[&str], lead: Option<&str>) -> SidebarGroup {
        SidebarGroup {
            id: id.into(),
            name: id.into(),
            collapsed: false,
            items: items.iter().map(|b| format!("agent:{b}")).collect(),
            path: None,
            lead: lead.map(Into::into),
            worktree: WorktreeChoice::On,
        }
    }

    #[test]
    fn a_bot_is_put_back_at_its_place_in_the_sidebar() {
        // Rail: x, g1, y, z, g2.
        let rail = || {
            vec![
                g(UNGROUPED_ID, &["x"], None),
                g("g1", &["a", "b"], None),
                g(UNGROUPED_ID, &["y", "z"], None),
                g("g2", &[], None),
            ]
        };
        assert_eq!(rail_index(&rail(), "x"), Some(0));
        assert_eq!(rail_index(&rail(), "z"), Some(3));
        assert_eq!(rail_index(&rail(), "a"), None);
        for bot in ["x", "y", "z"] {
            let mut groups = rail();
            let at = rail_index(&groups, bot);
            forget_member(&mut groups, bot);
            place_back(&mut groups, bot, None, at);
            assert_eq!(rail_index(&groups, bot), at, "{bot}");
        }
        let mut groups = rail();
        place_back(&mut groups, "n", Some("g1"), Some(1));
        assert_eq!(bots(&groups[1]), ["a", "n", "b"]);
        // Between two groups there is no loose row yet: one is made.
        let mut groups = vec![g("g1", &[], None), g("g2", &[], None)];
        place_back(&mut groups, "n", None, Some(1));
        assert_eq!(groups.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["g1", UNGROUPED_ID, "g2"]);
        // Past the end, or a group that is gone: loose, last.
        for (to, at) in [(None, Some(99)), (Some("gone"), Some(0)), (None, None)] {
            let mut groups = rail();
            place_back(&mut groups, "n", to, at);
            assert_eq!(rail_index(&groups, "n"), Some(5), "{to:?} {at:?}");
        }
    }

    fn bots(group: &SidebarGroup) -> Vec<&str> {
        group.items.iter().filter_map(|i| i.strip_prefix("agent:")).collect()
    }

    /// A bot sits in one group: a join takes it out of the other one and
    /// the loose rows, a leave puts it last among the loose rows, and a lead
    /// that goes leads no more.
    #[test]
    fn a_bot_joins_and_leaves_one_group_at_a_time() {
        let mut groups = vec![
            g(UNGROUPED_ID, &["loose"], None),
            g("g1", &["a1", "lead"], Some("lead")),
            g("g2", &["b1"], None),
        ];
        assert!(move_member(&mut groups, "a1", Some("g2")).unwrap());
        assert_eq!(bots(&groups[1]), ["lead"]);
        assert_eq!(bots(&groups[2]), ["b1", "a1"]);
        assert!(!move_member(&mut groups, "a1", Some("g2")).unwrap(), "already there");
        assert_eq!(bots(&groups[2]), ["b1", "a1"]);
        assert!(move_member(&mut groups, "loose", Some("g1")).unwrap());
        assert!(groups[0].items.is_empty(), "out of the loose rows");
        // The lead leaves: its group has none.
        assert!(move_member(&mut groups, "lead", Some("g2")).unwrap());
        assert_eq!(groups[1].lead, None);
        // A leave goes last among the loose rows, in a row of its own when
        // the last one is a group.
        assert!(move_member(&mut groups, "a1", None).unwrap());
        assert_eq!(groups.last().map(|x| (x.id.as_str(), bots(x))), Some((UNGROUPED_ID, vec!["a1"])));
        assert!(group_of(&groups, "a1").is_none());
        assert!(!move_member(&mut groups, "a1", None).unwrap(), "in no group already");
        assert!(!move_member(&mut groups, "nobody", None).unwrap());
        assert!(move_member(&mut groups, "b1", None).unwrap());
        assert_eq!(bots(groups.last().unwrap()), ["a1", "b1"], "the same loose row");
        assert!(move_member(&mut groups, "a1", Some("nope")).is_err());
        assert!(move_member(&mut groups, "a1", Some(UNGROUPED_ID)).is_err(), "the loose rows are no group");
        let held: usize = groups.iter().map(|x| x.items.iter().filter(|i| *i == "agent:lead").count()).sum();
        assert_eq!(held, 1, "one place only");
        assert!(forget_member(&mut groups, "lead"));
        assert!(groups.iter().all(|x| !x.items.contains(&"agent:lead".to_string())));
        assert!(!forget_member(&mut groups, "lead"));
    }

    /// The window writes its whole layout. A bot the daemon put in a group
    /// since the window last read the file stays there, if it exists and the
    /// window still has that group; anything the window placed is its own.
    #[test]
    fn a_window_write_keeps_a_bot_the_daemon_put_in_a_group() {
        let on_disk = vec![g("g1", &["a1", "new", "gone"], None), g("g2", &["b1"], None), g("g3", &["c1"], None)];
        let mut incoming = vec![g(UNGROUPED_ID, &["b1"], None), g("g1", &["a1"], None), g("g2", &[], None)];
        keep_members_put_elsewhere(&mut incoming, &on_disk, |id| id != "gone");
        assert_eq!(bots(&incoming[1]), ["a1", "new"], "the daemon's new bot stays");
        assert_eq!(bots(&incoming[0]), ["b1"], "the window moved it out: it is out");
        assert!(incoming.iter().all(|x| x.id != "g3"), "a group the window removed stays removed");
        assert!(!incoming.iter().any(|x| x.items.contains(&"agent:gone".to_string())), "a removed bot is dropped");
    }

    #[test]
    fn an_old_groups_file_reads_and_takes_moves() {
        let mut groups: Vec<SidebarGroup> =
            serde_json::from_str(r#"[{"id":"g1","name":"개인"},{"id":"g2","name":"일","items":["agent:a"],"lead":"a"}]"#)
                .unwrap();
        assert!(move_member(&mut groups, "a", Some("g1")).unwrap());
        assert_eq!(bots(&groups[0]), ["a"]);
        assert_eq!(groups[1].lead, None);
    }

    /// Three ways: what the window changed stands, what someone else changed
    /// since the window's base and the window left alone is kept.
    #[test]
    fn a_window_write_keeps_what_others_changed_since_its_base() {
        let loose = |items: &[&str]| g(UNGROUPED_ID, items, None);
        let base = vec![g("g1", &["a1", "a2", "x"], Some("a1")), g("g2", &["b1", "d1"], None), g("g4", &["e1"], None), loose(&["c1"])];
        // The daemon: a2 joined g2, n made in g1, x not made after all, c1
        // taken into a new group g3, e1 left g4, d1 joined g4.
        let on_disk = vec![
            g("g1", &["a1", "n"], Some("a1")),
            g("g2", &["b1", "a2"], None),
            g("g4", &["d1"], None),
            g("g3", &["c1"], Some("c1")),
            loose(&["e1"]),
        ];
        // The window: renamed g1, moved b1 into g1, took a1 out (lead with
        // it), removed g4 (its bots loose), all from its base.
        let mut renamed = g("g1", &["a2", "x", "b1"], None);
        renamed.name = "작업".into();
        let mut incoming = vec![renamed, g("g2", &["d1"], None), loose(&["c1", "a1", "e1"])];
        merge_window_layout(&mut incoming, &base, &on_disk);
        let at = |bot: &str| place_of(&incoming, bot);
        assert_eq!(incoming[0].name, "작업", "the window's own change");
        assert_eq!(at("b1"), Place::In("g1".into()), "the window's move");
        assert_eq!(at("a1"), Place::Loose, "the window's move wins over none");
        assert_eq!(at("a2"), Place::In("g2".into()), "the daemon's join");
        assert_eq!(at("n"), Place::In("g1".into()), "the daemon's new bot");
        assert_eq!(at("x"), Place::Nowhere, "taken out by the daemon");
        assert_eq!(at("c1"), Place::In("g3".into()), "a group made elsewhere, with its bot");
        assert_eq!(incoming.iter().find(|x| x.id == "g3").and_then(|x| x.lead.clone()), Some("c1".into()));
        assert!(incoming.iter().all(|x| x.id != "g4"), "the window removed it");
        assert_eq!(at("d1"), Place::In("g2".into()), "its group is gone here: where the window has it");
        assert_eq!(at("e1"), Place::Loose);
        let held: usize = incoming.iter().map(|x| x.items.len()).sum();
        assert_eq!(held, 7, "every bot once, x in none: {incoming:?}");
        // Nothing changed elsewhere: the window's layout as it is.
        let mut same = base.clone();
        same[0].name = "x".into();
        let want = same.clone();
        merge_window_layout(&mut same, &base, &base);
        assert_eq!(same, want);
    }

    #[test]
    fn a_new_bot_the_window_only_shows_loose_stays_in_the_group_it_was_put_in() {
        let loose = |items: &[&str]| g(UNGROUPED_ID, items, None);
        // A phone made `n` in g1; the window had not heard of it, and shows
        // it loose in the layout it writes.
        let base = vec![g("g1", &["a1"], None), loose(&["c1"])];
        let on_disk = vec![g("g1", &["a1", "n"], None), loose(&["c1"])];
        let mut incoming = vec![g("g1", &["a1"], None), loose(&["c1", "n"])];
        merge_window_layout(&mut incoming, &base, &on_disk);
        assert_eq!(place_of(&incoming, "n"), Place::In("g1".into()));
        // A bot the window already had loose, moved by someone, is the window's to keep.
        let base = vec![g("g1", &["a1"], None), loose(&["c1", "n"])];
        let mut incoming = vec![g("g1", &["a1"], None), loose(&["c1", "n"])];
        merge_window_layout(&mut incoming, &base, &on_disk);
        assert_eq!(place_of(&incoming, "n"), Place::In("g1".into()), "unchanged by the window: the file's place");
    }

    #[test]
    fn a_lead_handed_on_elsewhere_is_not_undone_by_a_window_write() {
        let base = vec![g("g1", &["l", "m"], Some("l")), g("g2", &["p", "q"], Some("p"))];
        // `crew group lead` handed g1 to m and g2 to q since the window read the file.
        let on_disk = vec![g("g1", &["l", "m"], Some("m")), g("g2", &["p", "q"], Some("q"))];
        // The window left g1's lead as it was and chose none for g2 itself.
        let mut incoming = vec![g("g1", &["l", "m"], Some("l")), g("g2", &["p", "q"], None)];
        merge_window_layout(&mut incoming, &base, &on_disk);
        assert_eq!(incoming[0].lead.as_deref(), Some("m"), "the daemon's hand-over stands");
        assert_eq!(bots(&incoming[0]), ["m", "l"], "and its lead sits first");
        assert_eq!(incoming[1].lead, None, "the window's own change wins");
        assert_eq!(bots(&incoming[1]), ["p", "q"], "with no lead the order stays");
    }

    /// A lead made in its group elsewhere (the group settings' new lead)
    /// comes in with its row, first; a window that moved rows itself keeps
    /// its order where the lead did not change.
    #[test]
    fn a_new_lead_made_elsewhere_comes_in_first() {
        let base = vec![g("g1", &["l", "m"], Some("l")), g("g2", &["p", "q"], Some("p"))];
        let on_disk = vec![g("g1", &["n", "l", "m"], Some("n")), g("g2", &["p", "q"], Some("p"))];
        let mut incoming = vec![g("g1", &["l", "m"], Some("l")), g("g2", &["q", "p"], Some("p"))];
        merge_window_layout(&mut incoming, &base, &on_disk);
        assert_eq!(incoming[0].lead.as_deref(), Some("n"));
        assert_eq!(bots(&incoming[0]), ["n", "l", "m"]);
        assert_eq!(bots(&incoming[1]), ["q", "p"], "the window's own order stands");

        let mut one = g("g", &["a", "b", "c"], None);
        lead_first(&mut one, "c");
        assert_eq!(bots(&one), ["c", "a", "b"]);
        lead_first(&mut one, "zz");
        assert_eq!(bots(&one), ["c", "a", "b"], "a bot not in it changes nothing");
    }

    #[test]
    fn put_at_puts_a_bot_back() {
        let mut groups = vec![g("g1", &["a"], None)];
        put_at(&mut groups, "a", &Place::Loose);
        assert_eq!(place_of(&groups, "a"), Place::Loose);
        put_at(&mut groups, "a", &Place::In("g1".into()));
        assert_eq!(place_of(&groups, "a"), Place::In("g1".into()));
        put_at(&mut groups, "a", &Place::In("gone".into()));
        assert_eq!(place_of(&groups, "a"), Place::Nowhere);
    }

    #[test]
    fn update_writes_what_it_changed() {
        crate::paths::testing::with_home("groups-update", || {
            save(&[g("g1", &["a"], None), g("g2", &[], None)]).unwrap();
            update(|gs| move_member(gs, "a", Some("g2"))).unwrap();
            assert_eq!(bots(&load().unwrap()[1]), ["a"]);
            assert!(update(|gs| move_member(gs, "a", Some("g9"))).is_err());
            assert_eq!(bots(&load().unwrap()[1]), ["a"], "a failed change writes nothing");
        });
    }

    #[test]
    fn add_group_drops_the_lead_of_a_bot_it_takes() {
        let mut groups = vec![SidebarGroup {
            id: "g1".into(),
            name: "app".into(),
            collapsed: true,
            items: vec!["agent:a1".into(), "agent:a2".into()],
            path: None,
            lead: Some("a1".into()),
            worktree: WorktreeChoice::On,
        }];
        add_group(&mut groups, "새", &["a1".into()], 1).unwrap();
        assert_eq!(groups[0].lead, None);
    }
}
