//! Archived groups: a group put away with its bots, kept so it can come back.
//!
//! Archiving takes the group off the sidebar and its bots off the daemon (no
//! process, no roster, no routine ticking, no tell) and keeps everything the
//! bots were: their configs, with each routine's own on or off, are in
//! `archived-groups.json`, and their chats, memory, pins, avatars, session
//! ids and worktrees stay where they are. Restoring puts the configs back.
//!
//! One bot put away on its own is an entry of the same file, marked `solo`,
//! so whatever keeps an archived group's bots (their ids, secrets masking,
//! permissions) keeps it too.
//!
//! Not `$CREW_HOME/archive`, which holds the chats a user cleared.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::config::AgentConfig;
use crate::groups::SidebarGroup;
use crate::paths;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchivedGroup {
    /// The group as it was: its id, name, bots in order, folder, lead.
    pub group: SidebarGroup,
    /// The bots, as `agents.json` held them. Their routines keep whether each
    /// one was on.
    pub bots: Vec<AgentConfig>,
    /// Unix milliseconds.
    pub archived_at: i64,
    /// Where the sidebar had it, among its groups and loose bots, so a restore
    /// can put it back there. The window reads it; the daemon does not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<usize>,
    /// Set for a bot put away on its own. `group` then only holds it, under an
    /// id no real group has, and `slot` is its place in the group it was in,
    /// or among the sidebar's groups and loose bots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solo: Option<Solo>,
}

/// Where a bot put away on its own came from.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Solo {
    /// The group it was in. None: it sat outside the groups.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// That group's name then, for the list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_name: Option<String>,
    /// It led that group.
    #[serde(default)]
    pub led: bool,
    /// Set when Crew cleared a sub bot into this file, instead of the user
    /// archiving it. Absent: the user archived it, and it has no deadline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub: Option<SubMark>,
}

/// A sub bot Crew cleared away. The user can bring it back until `purge_at`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubPark {
    pub made_by: String,
    /// The maker's name then, for the list after the maker is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker_name: Option<String>,
    #[serde(default)]
    pub made_at: u64,
    #[serde(default)]
    pub idle_min: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// Unix milliseconds. After this the entry and the bot's files go.
    pub purge_at: i64,
    /// Why it was cleared: `idle`, `maker gone`, `removed by lead`, and so on.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    /// Fields a later Crew wrote, kept as they are.
    #[serde(flatten)]
    pub rest: BTreeMap<String, serde_json::Value>,
}

/// The mark on a solo entry. A shape this Crew cannot read is kept as it was
/// and never purged: a missing `made_by` or `purge_at` is not a deadline.
#[derive(Debug, Clone)]
pub enum SubMark {
    Park(SubPark),
    Raw(serde_json::Value),
}

impl SubMark {
    /// The mark, when it says who made the bot and when it goes.
    pub fn park(&self) -> Option<&SubPark> {
        match self {
            SubMark::Park(park) => Some(park),
            SubMark::Raw(_) => None,
        }
    }
}

impl Serialize for SubMark {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            SubMark::Park(park) => park.serialize(serializer),
            SubMark::Raw(value) => value.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for SubMark {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(match readable_park(&value) {
            Some(park) => SubMark::Park(park),
            None => SubMark::Raw(value),
        })
    }
}

/// `made_by` as text and `purge_at` as a whole number, or it is not a deadline.
fn readable_park(value: &serde_json::Value) -> Option<SubPark> {
    let obj = value.as_object()?;
    let made_by = obj.get("made_by")?.as_str()?;
    if made_by.is_empty() || !obj.get("purge_at")?.is_i64() {
        return None;
    }
    serde_json::from_value(value.clone()).ok()
}

impl ArchivedGroup {
    /// The entry of one bot. An older Crew reads it as a group named after
    /// the bot, and restoring that brings the bot back.
    pub fn of_bot(bot: AgentConfig, solo: Solo, slot: Option<usize>, archived_at: i64) -> Self {
        let group = SidebarGroup {
            id: format!("bot:{}", bot.id),
            name: bot.display_name().to_string(),
            collapsed: false,
            items: vec![format!("agent:{}", bot.id)],
            path: None,
            lead: None,
            worktree: Default::default(),
        };
        Self { group, bots: vec![bot], archived_at, slot, solo: Some(solo) }
    }

    /// The entry of bot `id` put away on its own.
    pub fn is_bot(&self, id: &str) -> bool {
        self.solo.is_some() && self.bots.iter().any(|b| b.id == id)
    }

    /// A sub bot Crew cleared away, when the mark can be read.
    pub fn cleared(&self) -> Option<&SubPark> {
        self.solo.as_ref().and_then(|solo| solo.sub.as_ref()).and_then(|mark| mark.park())
    }
}

fn store_path() -> PathBuf {
    paths::home_dir().join("archived-groups.json")
}

/// Held by whoever reads the file to write it back: two changes at once would
/// drop one's entry.
pub fn changing() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// `load`, or None when the file is there and cannot be read: a sweep that
/// takes what is not in it for gone must not run on that.
pub fn try_load() -> Option<Vec<ArchivedGroup>> {
    match fs::read_to_string(store_path()) {
        Ok(raw) => serde_json::from_str(&raw).ok(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Some(Vec::new()),
        Err(_) => None,
    }
}

pub fn load() -> Vec<ArchivedGroup> {
    fs::read_to_string(store_path())
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

/// Every bot the file keeps, in a group or alone. None when it cannot be
/// read: then nobody can say which bots are gone.
pub fn parked_ids() -> Option<std::collections::HashSet<String>> {
    Some(try_load()?.into_iter().flat_map(|g| g.bots.into_iter().map(|b| b.id)).collect())
}

/// Cleared sub bots whose mark can be read. None when the file cannot be read:
/// then none of them is purged and none of their lines is dropped.
pub fn cleared_sub_ids() -> Option<std::collections::HashSet<String>> {
    Some(
        try_load()?
            .into_iter()
            .filter(|g| g.cleared().is_some())
            .flat_map(|g| g.bots.into_iter().map(|b| b.id))
            .collect(),
    )
}

/// Bots whose worktrees stay. A cleared sub bot with a readable mark does not:
/// its worktree follows the usual reclaim. A user archive, a group, and a mark
/// that cannot be read stay. None when the file cannot be read.
pub fn worktrees_kept() -> Option<std::collections::HashSet<String>> {
    let list = try_load()?;
    let mut keep = std::collections::HashSet::new();
    for group in list {
        if group.cleared().is_some() {
            continue;
        }
        for bot in group.bots {
            keep.insert(bot.id);
        }
    }
    Some(keep)
}

pub fn save(list: &[ArchivedGroup]) -> anyhow::Result<()> {
    let path = store_path();
    let _hold = crate::sys::lock::hold_beside(&path);
    if list.is_empty() {
        return match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        };
    }
    paths::ensure_home()?;
    paths::write_atomic(&path, &serde_json::to_vec_pretty(list)?)?;
    Ok(())
}

/// The entry, out of the file, that holds this bot.
pub fn holding(bot: &str) -> Option<ArchivedGroup> {
    load().into_iter().find(|g| g.bots.iter().any(|b| b.id == bot))
}

/// What a bot that is in an archived group is told to the sender.
pub fn archived_note(locale: &str, bot: &str, held: &ArchivedGroup) -> String {
    if held.solo.is_some() {
        return if locale == "en" {
            format!("{bot} is archived. The user can bring it back from Archived groups and bots in the sidebar.")
        } else {
            let bot = crate::ko_particle::topic(bot);
            format!("{bot} 보관한 봇이에요. 사용자가 사이드바의 '보관한 그룹·봇'에서 꺼내면 다시 쓸 수 있어요.")
        };
    }
    let group = &held.group.name;
    if locale == "en" {
        format!("{bot} is a bot of the archived group \"{group}\". Bring the group back to reach it.")
    } else {
        let bot = crate::ko_particle::topic(bot);
        format!("{bot} 보관한 그룹(\"{group}\")의 봇이에요. 그룹을 꺼내면 다시 쓸 수 있어요.")
    }
}

/// One bot in the list the window shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ArchivedBot {
    pub id: String,
    pub name: String,
    pub avatar: Option<String>,
    pub avatar_shape: Option<crate::config::AvatarShape>,
    pub avatar_color: Option<String>,
}

/// One entry of the list the window shows, newest first: an archived group,
/// or with `solo` one archived bot, whose id and name these are.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ArchivedInfo {
    pub id: String,
    pub name: String,
    /// Unix milliseconds.
    pub archived_at: i64,
    pub slot: Option<usize>,
    pub bots: Vec<ArchivedBot>,
    /// The routines of those bots, on or off.
    pub routines: usize,
    pub solo: bool,
    /// The name of the group a `solo` bot was in.
    pub from: Option<String>,
    /// Crew cleared this sub bot. The user archived everything else.
    #[serde(default, skip_serializing_if = "is_false")]
    pub cleared: bool,
    /// When a cleared sub bot is deleted for good. Unix milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purge_at: Option<i64>,
    /// Who made a cleared sub bot, by name, or by id when the name is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker: Option<String>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

pub fn infos() -> Vec<ArchivedInfo> {
    let mut list: Vec<ArchivedInfo> = load().iter().map(info_of).collect();
    list.sort_by(|a, b| b.archived_at.cmp(&a.archived_at).then_with(|| a.name.cmp(&b.name)));
    list
}

fn info_of(g: &ArchivedGroup) -> ArchivedInfo {
    let solo = g.solo.as_ref().and_then(|s| g.bots.first().map(|b| (s, b)));
    let cleared = g.cleared();
    ArchivedInfo {
        id: solo.map_or_else(|| g.group.id.clone(), |(_, b)| b.id.clone()),
        name: solo.map_or_else(|| g.group.name.clone(), |(_, b)| b.display_name().to_string()),
        solo: g.solo.is_some(),
        from: solo.and_then(|(s, _)| s.from_name.clone()),
        cleared: cleared.is_some(),
        purge_at: cleared.map(|park| park.purge_at),
        maker: cleared.map(|park| {
            park.maker_name.clone().filter(|name| !name.is_empty()).unwrap_or_else(|| park.made_by.clone())
        }),
        archived_at: g.archived_at,
        slot: g.slot,
        bots: g
            .bots
            .iter()
            .map(|b| ArchivedBot {
                id: b.id.clone(),
                name: b.display_name().to_string(),
                avatar: b.avatar.clone(),
                avatar_shape: b.avatar_shape,
                avatar_color: b.avatar_color.clone(),
            })
            .collect(),
        routines: g.bots.iter().map(|b| b.routines.len()).sum(),
    }
}

/// The bot ids a group lists, in its order.
pub fn bot_ids(group: &SidebarGroup) -> Vec<String> {
    group
        .items
        .iter()
        .filter_map(|k| k.strip_prefix("agent:"))
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Routine;
    use crate::groups::WorktreeChoice;
    use crate::paths::testing::with_home;

    fn group(id: &str, bots: &[&str]) -> SidebarGroup {
        SidebarGroup {
            id: id.into(),
            name: format!("{id} name"),
            collapsed: false,
            items: bots.iter().map(|b| format!("agent:{b}")).collect(),
            path: None,
            lead: None,
            worktree: WorktreeChoice::On,
        }
    }

    fn bot(id: &str, routines: usize) -> AgentConfig {
        let mut cfg = AgentConfig::new(id.into(), id.to_uppercase(), vec!["sh".into()], None);
        for i in 0..routines {
            let mut r = Routine::new(format!("r{i}"), "0 9 * * *".into(), "go".into()).unwrap();
            r.enabled = i % 2 == 0;
            cfg.routines.push(r);
        }
        cfg
    }

    #[test]
    fn unknown_shape_keeps_the_archived_group() {
        with_home("garchive-shape", || {
            fs::write(
                store_path(),
                r##"[{
                  "group": {"id":"g1","name":"보관","items":["agent:a"]},
                  "bots": [{
                    "id":"a","name":"에이","cmd":["grok"],
                    "avatar_shape":"not-a-shape","avatar_color":"#abcdef","role":"남음"
                  }],
                  "archived_at": 5
                }]"##,
            )
            .unwrap();
            let list = load();
            assert_eq!(list.len(), 1);
            assert_eq!(list[0].group.name, "보관");
            assert!(list[0].bots[0].avatar_shape.is_none());
            assert_eq!(list[0].bots[0].avatar_color.as_deref(), Some("#abcdef"));
            assert_eq!(list[0].bots[0].role.as_deref(), Some("남음"));
            assert_eq!(try_load().unwrap().len(), 1);
        });
    }

    #[test]
    fn the_store_keeps_groups_with_their_bots_and_routines_as_they_were() {
        with_home("garchive", || {
            assert!(load().is_empty());
            let a = ArchivedGroup {
                group: group("g1", &["a", "b"]),
                bots: vec![bot("a", 2), bot("b", 0)],
                archived_at: 1000,
                slot: Some(3),
                solo: None,
            };
            let b = ArchivedGroup {
                group: group("g2", &["c"]),
                bots: vec![bot("c", 1)],
                archived_at: 2000,
                slot: None,
                solo: None,
            };
            save(&[a.clone(), b.clone()]).unwrap();
            let json = |list: &[ArchivedGroup]| serde_json::to_string(list).unwrap();
            assert_eq!(json(&load()), json(&[a.clone(), b.clone()]));
            // The routines' own on and off came back as they went in.
            assert_eq!(load()[0].bots[0].routines.iter().map(|r| r.enabled).collect::<Vec<_>>(), vec![true, false]);
            assert_eq!(holding("c").unwrap().group.id, "g2");
            assert!(holding("nobody").is_none());
            // Newest first, with the counts the list shows.
            let infos = infos();
            assert_eq!(infos.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), vec!["g2", "g1"]);
            assert_eq!((infos[1].bots.len(), infos[1].routines, infos[1].slot), (2, 2, Some(3)));
            assert_eq!(infos[1].bots[0].name, "A");
            save(&[]).unwrap();
            assert!(load().is_empty());
            assert!(!store_path().exists(), "an empty store leaves no file");
        });
    }

    #[test]
    fn a_group_lists_its_bots_in_order() {
        let mut g = group("g", &["a", "b"]);
        g.items.insert(1, "channel:x".into());
        assert_eq!(bot_ids(&g), vec!["a", "b"]);
    }

    #[test]
    fn the_sender_is_told_why_in_the_language_of_the_app() {
        let held = ArchivedGroup {
            group: group("Destia", &["d-1"]),
            bots: vec![bot("d-1", 0)],
            archived_at: 1,
            slot: None,
            solo: None,
        };
        assert!(archived_note("ko", "d-1", &held).contains("보관한 그룹"));
        assert!(archived_note("en", "d-1", &held).contains("archived group"));
        let alone = ArchivedGroup::of_bot(bot("d-1", 0), Solo::default(), None, 1);
        assert!(archived_note("ko", "d-1", &alone).contains("보관한 봇"));
        assert!(archived_note("en", "d-1", &alone).contains("is archived"));
    }

    #[test]
    fn one_bot_is_listed_as_itself_with_the_group_it_was_in() {
        with_home("garchive-solo", || {
            let solo = Solo { from: Some("g1".into()), from_name: Some("Destia".into()), led: false, sub: None };
            save(&[ArchivedGroup::of_bot(bot("a", 1), solo, Some(2), 7)]).unwrap();
            let listed = &infos()[0];
            assert_eq!((listed.id.as_str(), listed.name.as_str(), listed.solo), ("a", "A", true));
            assert_eq!((listed.from.as_deref(), listed.slot, listed.routines), (Some("Destia"), Some(2), 1));
            assert!(holding("a").unwrap().is_bot("a"));
        });
    }

    #[test]
    fn a_broken_store_reads_as_empty() {
        with_home("garchive-broken", || {
            fs::write(store_path(), "{nope").unwrap();
            assert!(load().is_empty());
            assert!(worktrees_kept().is_none());
            assert!(cleared_sub_ids().is_none());
        });
    }

    #[test]
    fn a_cleared_sub_mark_round_trips_and_a_bad_one_is_not_a_deadline() {
        with_home("garchive-sub", || {
            let park = SubPark {
                made_by: "lead".into(),
                maker_name: Some("설계자".into()),
                made_at: 4,
                idle_min: 30,
                task: Some("docs".into()),
                purge_at: 9,
                reason: "idle".into(),
                rest: BTreeMap::new(),
            };
            let solo = Solo {
                from: Some("g1".into()),
                from_name: Some("Destia".into()),
                led: false,
                sub: Some(SubMark::Park(park)),
            };
            save(&[ArchivedGroup::of_bot(bot("a", 0), solo, None, 1)]).unwrap();
            let back = load();
            let cleared = back[0].cleared().unwrap();
            assert_eq!(cleared.made_by, "lead");
            assert_eq!(cleared.purge_at, 9);
            assert_eq!(cleared.reason, "idle");
            let listed = &infos()[0];
            assert!(listed.cleared);
            assert_eq!(listed.purge_at, Some(9));
            assert_eq!(listed.maker.as_deref(), Some("설계자"));
            assert!(worktrees_kept().unwrap().is_empty(), "a readable cleared sub is reclaimed");
            assert!(cleared_sub_ids().unwrap().contains("a"));

            fs::write(
                store_path(),
                r#"[{"group":{"id":"bot:b","name":"B","items":["agent:b"]},"bots":[{"id":"b","name":"B","cmd":["sh"]}],"archived_at":2,"solo":{"sub":{"made_by":1,"later":true}}}]"#,
            )
            .unwrap();
            let raw = load();
            assert!(raw[0].cleared().is_none(), "a mark without a deadline is not cleared");
            assert!(!infos()[0].cleared);
            assert!(worktrees_kept().unwrap().contains("b"));
            save(&raw).unwrap();
            let kept = fs::read_to_string(store_path()).unwrap();
            assert!(kept.contains("\"later\": true"), "an unreadable mark is written back as it was");
        });
    }
}
