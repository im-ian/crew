use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use crate::groups::SidebarGroup;
use crate::paths;
use crate::protocol::SkillUse;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Skill {
    pub name: String,
    pub body: String,
    /// One line on what it is for, shown beside its name in the `/` list.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub about: String,
    /// Where it can be used. None: every bot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<Only>,
    /// The bot that made it with `crew skill add`. None: the user's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

/// The bots a skill is for: those named, and every bot in a named group,
/// whenever it joins. Empty, or naming only what is gone: no bot.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Only {
    #[serde(default)]
    pub bots: Vec<String>,
    #[serde(default)]
    pub groups: Vec<String>,
}

impl Only {
    fn allows(&self, bot: &str, groups: &[SidebarGroup]) -> bool {
        self.bots.iter().any(|b| b == bot)
            || groups.iter().any(|g| self.groups.contains(&g.id) && crate::groups::holds(g, bot))
    }
}

/// What a skill has besides its text, in `name.json` beside `name.md`. A skill
/// with none of it has no such file, so the folder an older Crew wrote reads as
/// it was, and the text stays only the text.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Meta {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    about: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    only: Option<Only>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    by: Option<String>,
}

fn meta_file(dir: &Path, stem: &str) -> PathBuf {
    dir.join(format!("{stem}.json"))
}

fn read_meta(dir: &Path, stem: &str) -> Meta {
    match fs::read_to_string(meta_file(dir, stem)) {
        // Unreadable: kept from every bot rather than opened to all.
        Ok(raw) => serde_json::from_str(&raw).unwrap_or(Meta { only: Some(Only::default()), ..Meta::default() }),
        Err(_) => Meta::default(),
    }
}

fn write_meta(dir: &Path, stem: &str, meta: &Meta) -> anyhow::Result<()> {
    let beside = meta_file(dir, stem);
    if meta.about.is_empty() && meta.only.is_none() && meta.by.is_none() {
        let _ = fs::remove_file(&beside);
    } else {
        fs::write(&beside, serde_json::to_string_pretty(meta)? + "\n")?;
    }
    Ok(())
}

/// Held by every writer (the window, the phone, the daemon), and across a
/// read by one whose write depends on it.
pub struct Hold(#[allow(dead_code)] crate::groups::FileHold, #[allow(dead_code)] MutexGuard<'static, ()>);

pub fn hold() -> Hold {
    static LOCK: Mutex<()> = Mutex::new(());
    let one = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    Hold(crate::groups::hold_path(paths::home_dir().join("skills.lock")), one)
}

pub fn dir() -> PathBuf {
    paths::home_dir().join("skills")
}

pub fn list() -> Vec<Skill> {
    let dir = dir();
    let mut out: Vec<Skill> = stems(&dir)
        .into_iter()
        .map(|name| {
            let body = fs::read_to_string(dir.join(format!("{name}.md"))).unwrap_or_default();
            let meta = read_meta(&dir, &name);
            Skill { name, body, about: meta.about, only: meta.only, by: meta.by }
        })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

/// The skill names in `dir`: the stems of its .md files, as stored.
fn stems(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("md"))
        .filter_map(|p| p.file_stem()?.to_str().map(str::to_string))
        .collect()
}

/// Skill names match without case, like the macOS disk.
fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Whether two paths are one file. The macOS disk also folds Unicode form,
/// so a Korean name typed precomposed lands on a decomposed file of the same
/// name, which a string compare would miss.
fn same_file(a: &Path, b: &Path) -> bool {
    match (crate::sys::fs::file_id(a), crate::sys::fs::file_id(b)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// The skill `query` names in `skills`, with or without its slash: the whole
/// name in any case, not a prefix, so only what was named is changed.
pub fn find<'a>(query: &str, skills: &'a [Skill]) -> Option<&'a Skill> {
    let q = query.trim().trim_start_matches('/').trim();
    if q.is_empty() {
        return None;
    }
    let dir = dir();
    let file = |stem: &str| dir.join(format!("{stem}.md"));
    let clean = sanitize_name(q);
    skills
        .iter()
        .find(|s| same_name(&s.name, q) || (!q.contains(['/', '\\']) && same_file(&file(&s.name), &file(q))))
        .or_else(|| skills.iter().find(|s| same_name(&s.name, &clean)))
}

/// The skills `bot` can use.
pub fn list_for(bot: &str) -> Vec<Skill> {
    let mut all = list();
    if all.iter().any(|s| s.only.is_some()) {
        let groups = crate::groups::load().unwrap_or_default();
        all.retain(|s| s.only.as_ref().is_none_or(|only| only.allows(bot, &groups)));
    }
    all
}

/// What the bot hears of a line: each picked skill's text where its `/name`
/// stands. A secret masked out of the line since can move a `/name`, so one not
/// where it was is the next one after the pick before it.
pub fn heard<'a>(text: &'a str, picks: &[SkillUse]) -> Cow<'a, str> {
    if picks.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut out = String::new();
    let mut end = 0;
    for pick in picks {
        let token = format!("/{}", pick.name);
        let start = text.char_indices().nth(pick.at).map(|(at, _)| at);
        let start = start
            .filter(|&at| at >= end && text[at..].starts_with(&token))
            .or_else(|| text[end..].find(&token).map(|at| end + at));
        let Some(start) = start else {
            continue;
        };
        out.push_str(&text[end..start]);
        out.push_str(&pick.body);
        end = start + token.len();
    }
    out.push_str(&text[end..]);
    Cow::Owned(out)
}

/// The picks of a line the user sends to `bot`, in the order they stand, each
/// with the text it stands for: the one in `kept` (the line as it was, for an
/// edit), or the skill's own, with its `@name`s written as ids. A pick's own
/// `body` only says which of the two it means; it is never what is sent. Refused when
/// `bot` cannot use one, or its text holds a secret's value.
pub fn picked(
    bot: &str,
    text: &str,
    picks: &[SkillUse],
    kept: &[SkillUse],
    roster: &[crate::config::AgentConfig],
) -> Result<Vec<SkillUse>, String> {
    if picks.is_empty() {
        return Ok(Vec::new());
    }
    let ko = paths::locale() == "ko";
    let mut picks: Vec<&SkillUse> = picks.iter().collect();
    picks.sort_by_key(|pick| pick.at);
    let usable = list_for(bot);
    let groups = crate::groups::load().unwrap_or_default();
    let mut out = Vec::with_capacity(picks.len());
    let mut end = 0;
    for pick in picks {
        let name = &pick.name;
        let token = format!("/{name}");
        let start = text.char_indices().nth(pick.at).map(|(at, _)| at);
        let Some(start) = start.filter(|&at| at >= end && text[at..].starts_with(&token)) else {
            return Err(if ko {
                format!("/{name} 스킬이 글의 어디인지 알 수 없어서 보내지 않았어요.")
            } else {
                format!("Could not tell where /{name} stands in the message, so it was not sent.")
            });
        };
        end = start + token.len();
        // A chip that came back with the line still carries the line's text; one
        // picked again carries the skill's, and is read anew.
        let held = kept.iter().find(|kept| {
            kept.name == *name && (pick.body.is_empty() || pick.body == kept.body)
        });
        let body = match held {
            Some(kept) => kept.body.clone(),
            None => {
                let Some(skill) = usable.iter().find(|skill| skill.name == *name) else {
                    return Err(if ko {
                        format!("/{name} 스킬이 없거나 이 봇이 쓸 수 없어서 보내지 않았어요.")
                    } else {
                        format!("There is no skill /{name} this bot can use, so the message was not sent.")
                    });
                };
                let body = crate::config::handles_to_ids(skill.body.trim(), roster, &groups);
                if body.is_empty() {
                    return Err(if ko {
                        format!("/{name} 스킬에 본문이 없어서 보내지 않았어요.")
                    } else {
                        format!("The skill /{name} has no text, so the message was not sent.")
                    });
                }
                if let Some(secret) = crate::secrets::found_in(&body) {
                    return Err(if ko {
                        format!("/{name} 스킬에 시크릿 {secret}의 값이 있어서 보내지 않았어요. 봇은 시크릿을 이름으로 써요.")
                    } else {
                        format!("The skill /{name} holds the value of secret {secret}, so the message was not sent. Bots use secrets by name.")
                    });
                }
                body
            }
        };
        out.push(SkillUse { name: name.clone(), at: pick.at, body });
    }
    Ok(out)
}

/// Match `/name` or a prefix against the stems of the skills `bot` can use.
/// Exact stem wins, then unique prefix, then a heading that equals the query.
pub fn lookup(query: &str, bot: &str) -> Option<Skill> {
    lookup_in(query, &list_for(bot))
}

pub fn lookup_in(query: &str, skills: &[Skill]) -> Option<Skill> {
    let q = query.trim().trim_start_matches('/').trim();
    if q.is_empty() {
        return None;
    }
    let lower = q.to_lowercase();
    if let Some(hit) = skills.iter().find(|s| same_name(&s.name, q)) {
        return Some(hit.clone());
    }
    let prefixed: Vec<_> = skills
        .iter()
        .filter(|s| s.name.to_lowercase().starts_with(&lower))
        .cloned()
        .collect();
    if prefixed.len() == 1 {
        return Some(prefixed.into_iter().next().unwrap());
    }
    skills
        .iter()
        .find(|s| {
            s.body
                .lines()
                .next()
                .map(|l| l.trim().trim_start_matches('#').trim())
                .is_some_and(|h| h.eq_ignore_ascii_case(q))
        })
        .cloned()
}

/// What a save did: wrote the skill, or found another skill under that name
/// and left both alone until the caller says to overwrite.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Saved {
    Saved { skill: Skill },
    Exists { name: String },
}

/// Save `body` as `name`. `previous` is the stem of the skill being edited,
/// so a rename moves its file. Another skill the save would land on is only
/// replaced when `overwrite` names it: the one the user was asked about.
pub fn save(
    name: &str,
    body: &str,
    about: &str,
    only: Option<Only>,
    previous: Option<&str>,
    overwrite: Option<&str>,
) -> anyhow::Result<Saved> {
    save_held(&hold(), name, body, about, only, previous, overwrite, None)
}

/// `save` for a caller that holds the lock. `by` is who makes a new skill;
/// an edited one keeps its own.
#[allow(clippy::too_many_arguments)]
pub fn save_held(
    _held: &Hold,
    name: &str,
    body: &str,
    about: &str,
    only: Option<Only>,
    previous: Option<&str>,
    overwrite: Option<&str>,
    by: Option<String>,
) -> anyhow::Result<Saved> {
    let name = sanitize_name(name);
    if name.is_empty() {
        anyhow::bail!("skill name is empty");
    }
    let dir = dir();
    fs::create_dir_all(&dir)?;
    let file = |stem: &str| dir.join(format!("{stem}.md"));
    let path = file(&name);
    let stems = stems(&dir);
    // As stored, so a file named outside the app still renames; and only an
    // existing stem, so it cannot point outside the folder.
    let previous = previous.filter(|p| stems.iter().any(|s| s == p));
    // Who made it goes with the text being edited.
    let by = previous.map_or(by, |p| read_meta(&dir, p).by);
    let clash = stems.iter().find(|s| {
        Some(s.as_str()) != previous && (same_name(s, &name) || same_file(&file(s), &path))
    });
    if let Some(other) = clash {
        if overwrite != Some(other.as_str()) {
            return Ok(Saved::Exists {
                name: other.clone(),
            });
        }
        // Move it under the new name first. The rename or write below then
        // replaces it in one step, and a failure before that leaves it whole.
        fs::rename(file(other), &path)?;
    }
    if let Some(prev) = previous.filter(|p| *p != name) {
        fs::rename(file(prev), &path)?;
    }
    fs::write(&path, body)?;
    // The old names' details go first: on the macOS disk a case-only rename
    // names one file both ways.
    for old in [previous, clash.map(String::as_str)].into_iter().flatten() {
        let _ = fs::remove_file(meta_file(&dir, old));
    }
    let meta = Meta { about: one_line(about), only, by };
    write_meta(&dir, &name, &meta)?;
    Ok(Saved::Saved {
        skill: Skill {
            name,
            body: body.to_string(),
            about: meta.about,
            only: meta.only,
            by: meta.by,
        },
    })
}

/// Write over the skill stored as `stem`, its name and maker as they are,
/// even a name this would not give a new one.
pub fn rewrite_held(_held: &Hold, stem: &str, body: &str, about: &str, only: Option<Only>) -> anyhow::Result<()> {
    let dir = dir();
    anyhow::ensure!(stems(&dir).iter().any(|s| s == stem), "unknown skill {stem}");
    let by = read_meta(&dir, stem).by;
    fs::write(dir.join(format!("{stem}.md")), body)?;
    write_meta(&dir, stem, &Meta { about: one_line(about), only, by })
}

/// One line: it sits beside the name in a list.
pub fn one_line(about: &str) -> String {
    about.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Bot `bot` is gone: what it made is the user's, so a later bot given the
/// same id does not change it unasked.
pub fn forget_maker(bot: &str) {
    let _held = hold();
    let dir = dir();
    for stem in stems(&dir) {
        let mut meta = read_meta(&dir, &stem);
        if meta.by.as_deref() == Some(bot) {
            meta.by = None;
            if let Err(err) = write_meta(&dir, &stem, &meta) {
                eprintln!("[crew] skill {stem}, maker not cleared: {err:#}");
            }
        }
    }
}

pub fn remove(name: &str) -> anyhow::Result<()> {
    remove_held(&hold(), name)
}

/// `remove` for a caller that holds the lock.
pub fn remove_held(_held: &Hold, name: &str) -> anyhow::Result<()> {
    let name = match stems(&dir()).into_iter().find(|s| s == name) {
        Some(stored) => stored,
        None => sanitize_name(name),
    };
    if name.is_empty() {
        anyhow::bail!("skill name is empty");
    }
    let path = dir().join(format!("{name}.md"));
    if !path.exists() {
        anyhow::bail!("unknown skill {name}");
    }
    fs::remove_file(&path)?;
    let _ = fs::remove_file(meta_file(&dir(), &name));
    Ok(())
}

pub fn sanitize_name(name: &str) -> String {
    let s: String = name
        .trim()
        .trim_start_matches('/')
        .chars()
        .map(|c| {
            // Unicode-aware: a Korean skill name has to survive as its own file
            // stem, or every one of them collapses to the same run of underscores.
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else if c.is_whitespace() {
                '-'
            } else {
                '_'
            }
        })
        .collect();
    s.trim_matches('-').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A masked secret before a pick moves it: the next `/name` is the one.
    #[test]
    fn a_pick_that_moved_is_the_next_one_in_order() {
        let pick = |name: &str, at| SkillUse { name: name.into(), at, body: name.to_uppercase() };
        assert_eq!(heard("*** /a 그리고 /b", &[pick("a", 9), pick("b", 17)]), "*** A 그리고 B");
        assert_eq!(heard("지운 줄", &[pick("a", 0)]), "지운 줄");
    }

    #[test]
    fn names_become_safe_file_stems() {
        assert_eq!(sanitize_name("/주간 보고"), "주간-보고");
        assert_eq!(sanitize_name("  weekly report "), "weekly-report");
        assert_eq!(sanitize_name("a/b"), "a_b");
        assert!(sanitize_name("   ").is_empty());
    }

    fn skill(name: &str, body: &str) -> Skill {
        Skill {
            name: name.into(),
            body: body.into(),
            about: String::new(),
            only: None,
            by: None,
        }
    }

    fn save(name: &str, body: &str) -> anyhow::Result<Skill> {
        match super::save(name, body, "", None, None, None)? {
            Saved::Saved { skill } => Ok(skill),
            Saved::Exists { name } => anyhow::bail!("{name} exists"),
        }
    }

    fn found(query: &str) -> Option<Skill> {
        lookup(query, "bot-a")
    }

    fn names() -> Vec<String> {
        list().into_iter().map(|s| s.name).collect()
    }

    #[test]
    fn save_asks_before_replacing_another_skill() {
        crate::paths::testing::with_home("skills-clash", || {
            save("report", "old").expect("save");
            save("draft", "draft body").expect("save");
            let ask = Saved::Exists {
                name: "report".into(),
            };
            assert_eq!(super::save("Report", "new", "", None, None, None).unwrap(), ask);
            assert_eq!(
                super::save("report", "x", "", None, Some("draft"), None).unwrap(),
                ask,
                "renaming another skill onto it asks too"
            );
            assert_eq!(
                super::save("report", "x", "", None, Some("draft"), Some("other")).unwrap(),
                ask,
                "an answer about another skill is no answer"
            );
            assert_eq!(found("report").unwrap().body, "old", "nothing written");
            assert_eq!(names(), ["draft", "report"]);

            super::save("report", "draft body", "", None, Some("draft"), Some("report")).expect("overwrite");
            assert_eq!(names(), ["report"], "the rename replaced it");
            assert_eq!(found("report").unwrap().body, "draft body");
        });
    }

    #[test]
    fn a_rename_moves_a_file_named_outside_the_app() {
        crate::paths::testing::with_home("skills-raw", || {
            fs::create_dir_all(dir()).unwrap();
            fs::write(dir().join("my skill.md"), "raw").unwrap();
            super::save("tidy", "raw 2", "", None, Some("my skill"), None).expect("rename");
            assert_eq!(names(), ["tidy"]);
        });
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_decomposed_korean_name_still_asks() {
        crate::paths::testing::with_home("skills-nfd", || {
            // 보고, decomposed into jamo the way Finder can store it.
            let nfd = "\u{1107}\u{1169}\u{1100}\u{1169}";
            fs::create_dir_all(dir()).unwrap();
            fs::write(dir().join(format!("{nfd}.md")), "old").unwrap();
            assert_eq!(
                super::save("보고", "new", "", None, None, None).unwrap(),
                Saved::Exists { name: nfd.into() }
            );
            assert_eq!(fs::read_to_string(dir().join("보고.md")).unwrap(), "old");
        });
    }

    #[test]
    fn a_case_only_rename_keeps_the_skill() {
        crate::paths::testing::with_home("skills-case", || {
            save("Foo", "body").expect("save");
            let saved = super::save("foo", "body 2", "", None, Some("Foo"), None).expect("rename");
            assert!(
                matches!(saved, Saved::Saved { .. }),
                "its own name is no clash"
            );
            assert_eq!(names(), ["foo"]);
            assert_eq!(found("foo").unwrap().body, "body 2");
        });
    }

    #[test]
    fn save_list_lookup_remove_roundtrip() {
        crate::paths::testing::with_home("skills", || {
            assert!(list().is_empty());
            let saved = save("주간 보고", "# 주간보고\n이번 주 한 일.").expect("save");
            assert_eq!(saved.name, "주간-보고", "a Korean name keeps its own stem");
            save("weekly", "# Weekly\nrecap").expect("save ascii");
            let names: Vec<_> = list().into_iter().map(|s| s.name).collect();
            assert_eq!(names, vec!["weekly".to_string(), "주간-보고".to_string()]);
            let hit = found("/주간-보고").expect("lookup by slash name");
            assert!(hit.body.contains("이번 주"));
            remove("주간-보고").expect("remove");
            assert!(found("주간-보고").is_none());
            assert_eq!(list().len(), 1);
            assert!(remove("주간-보고").is_err(), "removing twice is an error");
        });
    }

    #[test]
    fn two_korean_names_do_not_share_one_file() {
        crate::paths::testing::with_home("skills-collide", || {
            save("주간보고", "weekly").expect("save");
            save("월간보고", "monthly").expect("save");
            assert_eq!(list().len(), 2);
            assert_eq!(found("주간보고").expect("weekly").body, "weekly");
            assert_eq!(found("월간보고").expect("monthly").body, "monthly");
        });
    }

    fn folder(id: &str, bots: &[&str]) -> SidebarGroup {
        SidebarGroup {
            id: id.into(),
            name: id.into(),
            collapsed: false,
            items: bots.iter().map(|b| format!("agent:{b}")).collect(),
            path: None,
            lead: None,
            worktree: Default::default(),
        }
    }

    fn usable(bot: &str) -> Vec<String> {
        list_for(bot).into_iter().map(|s| s.name).collect()
    }

    fn keep(name: &str, about: &str, only: Option<Only>, previous: Option<&str>) {
        super::save(name, "body", about, only, previous, None).expect("save");
    }

    fn only(bots: &[&str], groups: &[&str]) -> Option<Only> {
        let own = |list: &[&str]| list.iter().map(|s| s.to_string()).collect();
        Some(Only { bots: own(bots), groups: own(groups) })
    }

    #[test]
    fn a_skill_from_before_is_every_bots() {
        crate::paths::testing::with_home("skills-old", || {
            fs::create_dir_all(dir()).unwrap();
            // Front matter is part of the text, as it was.
            fs::write(dir().join("old.md"), "---\nabout: x\n---\nbody").unwrap();
            let all = list();
            assert_eq!((all[0].about.as_str(), &all[0].only), ("", &None));
            assert!(all[0].body.starts_with("---"));
            assert_eq!(usable("anyone"), ["old"]);
        });
    }

    #[test]
    fn a_skill_is_used_only_where_it_was_given() {
        crate::paths::testing::with_home("skills-only", || {
            crate::groups::save(&[folder("g1", &["in-group"]), folder("g2", &["elsewhere"])]).unwrap();
            keep("team", "for the team", only(&["picked"], &["g1"]), None);
            keep("open", "", None, None);
            keep("none", "", only(&[], &[]), None);
            assert_eq!(usable("picked"), ["open", "team"]);
            assert_eq!(usable("in-group"), ["open", "team"]);
            assert_eq!(usable("elsewhere"), ["open"]);
            assert!(lookup("team", "elsewhere").is_none(), "typing the name does not reach it");
            assert!(lookup("te", "elsewhere").is_none(), "nor a prefix of it");
            assert_eq!(lookup("team", "picked").unwrap().about, "for the team");

            // A bot that joins the group later has it, and one that leaves does not.
            crate::groups::save(&[folder("g1", &["newcomer"])]).unwrap();
            assert_eq!(usable("newcomer"), ["open", "team"]);
            assert_eq!(usable("in-group"), ["open"]);

            // The group is gone: what is left is the bot that was named.
            crate::groups::save(&[]).unwrap();
            assert_eq!(usable("newcomer"), ["open"]);
            assert_eq!(usable("picked"), ["open", "team"]);
        });
    }

    #[test]
    fn details_follow_the_skill() {
        crate::paths::testing::with_home("skills-meta", || {
            keep("Foo", "  one\n two  ", only(&["a"], &[]), None);
            assert_eq!(list()[0].about, "one two", "kept to one line");
            keep("foo", "renamed", only(&["a"], &[]), Some("Foo"));
            assert_eq!((list()[0].about.as_str(), usable("b").len()), ("renamed", 0), "a case-only rename");
            keep("bar", "renamed", only(&["a"], &[]), Some("foo"));
            assert!(!meta_file(&dir(), "foo").exists());
            assert_eq!(usable("a"), ["bar"]);
            keep("bar", "", None, Some("bar"));
            assert!(!meta_file(&dir(), "bar").exists(), "nothing to keep, no file");
            keep("bar", "x", only(&[], &[]), Some("bar"));
            remove("bar").unwrap();
            assert!(!meta_file(&dir(), "bar").exists());
            // A broken file closes the skill rather than opening it to all.
            save("shut", "body").unwrap();
            fs::write(meta_file(&dir(), "shut"), "{").unwrap();
            assert!(usable("a").is_empty());
        });
    }

    fn maker(name: &str) -> Option<String> {
        list().into_iter().find(|s| s.name == name).unwrap().by
    }

    fn made_by(name: &str, bot: &str) {
        let held = hold();
        save_held(&held, name, "body", "", None, None, None, Some(bot.into())).expect("save");
    }

    #[test]
    fn who_made_it_goes_with_the_text() {
        crate::paths::testing::with_home("skills-by", || {
            made_by("daily", "a");
            super::save("daily", "the user's edit", "", None, Some("daily"), None).unwrap();
            assert_eq!(maker("daily"), Some("a".into()), "an edit in Settings keeps it");
            super::save("weekly", "renamed", "", None, Some("daily"), None).unwrap();
            assert_eq!(maker("weekly"), Some("a".into()), "and a rename");
            // A new skill written over it is the new writer's.
            super::save("weekly", "another", "", None, None, Some("weekly")).unwrap();
            assert_eq!(maker("weekly"), None);
            assert!(!meta_file(&dir(), "weekly").exists(), "nothing to keep, no file");

            made_by("mine", "a");
            made_by("yours", "b");
            forget_maker("a");
            assert_eq!((maker("mine"), maker("yours")), (None, Some("b".into())));
            remove("yours").unwrap();
            assert!(!meta_file(&dir(), "yours").exists());
        });
    }

    #[test]
    fn a_name_finds_the_whole_skill_only() {
        crate::paths::testing::with_home("skills-find", || {
            fs::create_dir_all(dir()).unwrap();
            fs::write(dir().join("my old.md"), "x").unwrap();
            save("Weekly Report", "x").unwrap();
            let all = list();
            let named = |q: &str| super::find(q, &all).map(|s| s.name.clone());
            for q in ["/weekly-report", "Weekly Report", " WEEKLY-REPORT "] {
                assert_eq!(named(q).as_deref(), Some("Weekly-Report"), "{q}");
            }
            assert_eq!(named("my old").as_deref(), Some("my old"));
            assert_eq!(named("weekly"), None, "not by a prefix");
            assert_eq!(named("/"), None);
            remove("my old").expect("a name from outside can be removed");
            assert_eq!(names(), ["Weekly-Report"]);
        });
    }

    #[test]
    fn lookup_prefers_exact_stem_then_prefix() {
        let skills = [
            skill("weekly-alpha", "# Alpha\nDo the alpha path.\n"),
            skill("weekly-beta", "# Beta\nDo the beta path.\n"),
        ];
        let hit = lookup_in("weekly-alpha", &skills).expect("exact");
        assert_eq!(hit.name, "weekly-alpha");
        assert!(hit.body.contains("alpha path"));
        let prefix = lookup_in("weekly-al", &skills).expect("prefix");
        assert_eq!(prefix.name, "weekly-alpha");
        let slash = lookup_in("/weekly-beta", &skills).expect("slash");
        assert_eq!(slash.name, "weekly-beta");
        assert!(lookup_in("definitely-missing-skill-xyz", &skills).is_none());
        assert!(lookup_in("weekly-", &skills).is_none());
    }
}
