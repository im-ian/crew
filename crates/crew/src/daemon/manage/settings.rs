//! A lead asking to change another bot's settings: every value is checked
//! before there is a card, and the card says each one as it is and as it
//! would be. The same text is read again before anything runs.
//!
//! The cards that make and clone a bot, and a team's roles, draw and refuse
//! words the same way.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use super::*;
use crate::paths::Canonical;

/// The longest title, description or role a card takes: the user has to be
/// able to read all of it.
const MAX_TEXT: usize = 8_000;

pub(super) struct Plan {
    /// The card's background.
    pub about: String,
    /// What the card was asked on: `about`, and the picture the bot has now.
    /// Anything moved since, and nothing is changed.
    pub stamp: String,
    /// The face it has now, to show beside the new one.
    pub face_now: Option<String>,
    /// The new face's bytes.
    pub face_new: Option<Vec<u8>>,
}

fn say(ko: bool, korean: &str, english: &str) -> String {
    if ko { korean.into() } else { english.into() }
}

/// Characters that are not seen on a card but are read by a bot, or turn the
/// line around: controls, Unicode's default ignorable code points and the
/// blank braille cell. The zero width joiner and the two selectors emoji are
/// written with stay.
pub(super) fn hidden(c: char) -> bool {
    (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        || matches!(
            c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{200b}' | '\u{200c}' | '\u{200e}' | '\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{2800}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0d}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff0}'..='\u{fffb}'
                | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{e0000}'..='\u{e0fff}'
        )
}

/// A name has no use for the ones kept for emoji either: at its end they are
/// one more thing that is not seen.
pub(super) fn unseen_in_name(c: char) -> bool {
    hidden(c) || matches!(c, '\u{200d}' | '\u{fe0e}' | '\u{fe0f}')
}

/// `text` with every character that would not be seen written out, for what is
/// stored already: a new value with one is refused.
pub(super) fn visible(text: &str) -> String {
    text.chars().map(|c| if hidden(c) { format!("<U+{:04X}>", c as u32) } else { c.to_string() }).collect()
}

/// Text a bot or the user wrote, drawn as code so it cannot pass for the
/// card's own words. A long one, or one with lines or backticks, is a block
/// whose fence is longer than any run of backticks in it.
pub(super) fn quoted(text: &str) -> String {
    let text = &visible(text);
    if !text.contains(['\n', '\r', '`']) && text.chars().count() <= 60 {
        return format!("`{text}`");
    }
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!("\n{fence}text\n{text}\n{fence}")
}

/// The same for a value that has to stay in its line.
pub(super) fn inline(text: &str) -> String {
    let text = visible(text).replace(['\n', '\r', '\t'], " ");
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest + 1);
    let pad = if text.starts_with('`') || text.ends_with('`') { " " } else { "" };
    format!("{fence}{pad}{text}{pad}{fence}")
}

/// Words a bot is to be given: nothing unseen in them, and short enough to
/// read on a card.
pub(super) fn text_ok(label: &str, text: &str, ko: bool) -> Result<(), String> {
    if text.chars().any(hidden) {
        return Err(say(
            ko,
            "보이지 않는 제어 글자가 들어 있어서 사용자가 카드에서 다 볼 수 없어요. 빼고 다시 하세요.",
            "It has characters that cannot be seen, so the user could not read all of it on a card. Take them out.",
        ));
    }
    if text.chars().count() > MAX_TEXT {
        return Err(say(
            ko,
            &format!("{label}: {MAX_TEXT}자를 넘어요. 줄여서 다시 하세요."),
            &format!("{label}: over {MAX_TEXT} characters. Make it shorter."),
        ));
    }
    Ok(())
}

/// A folder path written with something that would not show on a card.
pub(super) fn path_ok(path: &str, ko: bool) -> Result<(), String> {
    if path.chars().any(|c| c.is_control() || hidden(c)) {
        return Err(say(ko, "폴더 경로에 보이지 않는 제어 글자가 들어 있어요.", "The folder path has characters that cannot be seen."));
    }
    Ok(())
}

/// A face color as it is stored.
pub(super) fn color(text: &str, ko: bool) -> Result<String, String> {
    parse_hex_color(text).map_err(|_| say(ko, "색은 #ff6a00 같은 16진수로 주세요.", "Give the color as a hex value like #ff6a00."))
}

pub(super) fn shape_word(shape: AvatarShape) -> Option<String> {
    serde_json::to_value(shape).ok().and_then(|v| v.as_str().map(str::to_string))
}

/// What a picture file holds, to tell that it is still the one on a card.
pub(super) fn file_mark(path: &str) -> u64 {
    let mut hash = DefaultHasher::new();
    std::fs::read(path).unwrap_or_default().hash(&mut hash);
    hash.finish()
}

/// One field: what it is, and what it would be. `none` is Crew's word for
/// no value, so it is not drawn as code.
fn row(label: &str, from: Option<&str>, to: Option<&str>, none: &str, ko: bool) -> String {
    let from = from.map_or_else(|| none.to_string(), quoted);
    let to = to.map_or_else(|| none.to_string(), quoted);
    if from.contains('\n') || to.contains('\n') {
        let (now, then) = if ko { ("지금", "바꿀 값") } else { ("Now", "New") };
        format!("**{label}**\n\n{now}: {from}\n\n{then}: {to}")
    } else {
        format!("**{label}** {from} → {to}")
    }
}

/// The bytes of the picture `src` names: a data URL, or a file.
fn face_bytes(src: &str, ko: bool) -> Result<(Vec<u8>, &'static str), String> {
    let bad = || say(ko, "얼굴은 8MB 이하의 png, jpg, webp, gif 그림 파일이어야 해요. 경로는 절대 경로로 주세요.", "A face is a png, jpg, webp or gif file of 8MB or less. Give its absolute path.");
    let bytes = if src.starts_with("data:") {
        crate::avatar::decode_input(src).map_err(|_| bad())?
    } else {
        let path = crate::paths::expand_tilde(src);
        // Looked at before it is read: a pipe or a huge file is not opened.
        let meta = std::fs::metadata(&path).map_err(|_| bad())?;
        if !path.is_absolute() || !meta.is_file() || meta.len() > crate::avatar::MAX_BYTES as u64 {
            return Err(bad());
        }
        std::fs::read(&path).map_err(|_| bad())?
    };
    if bytes.len() > crate::avatar::MAX_BYTES {
        return Err(bad());
    }
    let ext = crate::avatar::sniff_ext(&bytes, None).map_err(|_| bad())?;
    Ok((bytes, ext))
}

/// Whether the folder at `real`, asked for as `path`, holds keys or
/// credentials, or is inside one that does: by name, and by being that very
/// folder whatever it is called (`/System/Volumes/Data/...`, a `~/.ssh` that
/// is a link). Crew's own data is one of them when `crew` names it.
pub(super) fn holds_secrets(path: &Path, real: &Path, homes: &[PathBuf], crew: Option<&Path>) -> bool {
    use crate::hidden_media::{is_sensitive, SENSITIVE_ANYWHERE, SENSITIVE_UNDER_HOME};
    use crate::sys::fs::file_id;
    if [path, real].iter().any(|p| is_sensitive(p, homes)) {
        return true;
    }
    let kept: Vec<_> = homes
        .iter()
        .flat_map(|home| SENSITIVE_ANYWHERE.iter().chain(SENSITIVE_UNDER_HOME).map(move |e| home.join(e)))
        .chain(crew.map(Path::to_path_buf))
        .filter_map(|p| file_id(&p))
        .collect();
    real.ancestors().any(|a| file_id(a).is_some_and(|id| kept.contains(&id)))
}

/// A folder a bot may be moved to on a card, and where it really is.
fn folder(cwd: &str, ko: bool) -> Result<(PathBuf, PathBuf), String> {
    let path = crate::paths::expand_tilde(cwd);
    path_ok(cwd, ko)?;
    if !path.is_absolute() {
        return Err(say(ko, "작업 폴더는 절대 경로로 주세요.", "Give the folder as an absolute path."));
    }
    let real = path.canon().ok().filter(|p| p.is_dir()).ok_or_else(|| {
        say(ko, "그런 폴더가 없어요. 이미 있는 폴더의 경로를 주세요.", "There is no such folder. Give one that exists.")
    })?;
    // What is stored is trimmed, and the card could not show what is not seen:
    // either way the folder kept would not be the one checked.
    let named = real.to_string_lossy();
    if named.trim() != named || named.chars().any(hidden) {
        return Err(say(
            ko,
            "폴더 이름에 앞뒤 공백이나 보이지 않는 글자가 있어서 작업 폴더로 할 수 없어요.",
            "A folder whose name has spaces at an end, or characters that cannot be seen, cannot be a bot's folder.",
        ));
    }
    no_secrets(&path, &real, Some(&crate::paths::home_dir()), ko)?;
    Ok((path, real))
}

fn no_secrets(path: &Path, real: &Path, crew: Option<&Path>, ko: bool) -> Result<(), String> {
    if holds_secrets(path, real, &crate::hidden_media::user_homes(), crew) {
        return Err(say(
            ko,
            "키나 자격 증명이 있는 폴더(.ssh, .aws, Crew 데이터 폴더 등)는 봇의 작업 폴더로 할 수 없어요.",
            "A folder that holds keys or credentials (.ssh, .aws, Crew's own data) cannot be a bot's folder.",
        ));
    }
    Ok(())
}

/// The same rule for a sub bot's folder, which may not be made yet. `own` is
/// the worktree of the maker who asks: it is in Crew's data, and what the
/// maker has not committed is there for its sub bot, so inside it only the
/// other keys count.
pub(super) fn keys_ok(cwd: &str, own: Option<&Path>, ko: bool) -> Result<(), String> {
    use crate::sys::fs::file_id;
    let path = crate::paths::expand_tilde(cwd);
    let real = perms::real_or_nearest(&path).unwrap_or_else(|| path.clone());
    // By being that very folder, so a link out of it or a name like it is not.
    let inside = own.and_then(file_id).is_some_and(|own| real.ancestors().any(|a| file_id(a) == Some(own)));
    let crew = crate::paths::home_dir();
    no_secrets(&path, &real, (!inside).then_some(crew.as_path()), ko)
}

/// Turns what the request names into what will run: the picture's bytes, so
/// the file can change afterwards without changing what was allowed, and the
/// folder itself, so a link turned afterwards leads nowhere new. A folder the
/// bot is in already is taken out: the card does not show it, so nothing of it
/// may be stored.
pub(super) fn freeze(mut req: Request, ko: bool) -> Result<Request, String> {
    if let Request::SetAgent { id, avatar, unset_avatar, cwd, unset_cwd, .. } = &mut req {
        if let Some(src) = avatar.as_deref().map(str::trim).filter(|s| !s.is_empty() && !*unset_avatar) {
            let (bytes, ext) = face_bytes(src, ko)?;
            *avatar = Some(crate::avatar::data_url(&bytes, ext));
        }
        if let Some(asked) = cwd.clone().filter(|c| !c.is_empty() && !*unset_cwd) {
            let path = crate::paths::expand_tilde(&asked);
            let now = agent_config(id)
                .and_then(|c| c.cwd)
                .filter(|c| !c.is_empty())
                .and_then(|c| crate::paths::expand_tilde(&c).canon().ok());
            let text = |p: &Path| p.to_string_lossy().into_owned();
            *cwd = match path.canon().ok() {
                Some(real) if now.as_ref() == Some(&real) => None,
                // A relative one stays as it is, to be refused.
                Some(real) if path.is_absolute() => Some(text(&real)),
                _ => Some(text(&path)),
            };
        }
    }
    Ok(req)
}

/// Checks the change `req` asks of another bot and words it for the card.
pub(super) fn plan(me: &str, req: &Request, w: &World, ko: bool) -> Result<Plan, String> {
    let Request::SetAgent {
        id,
        cli,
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
        avatar,
        unset_avatar,
        shape,
        color,
        name,
        cwd,
        unset_cwd,
    } = req
    else {
        return Err("not a settings change".into());
    };
    let cfg = agent_config(id).ok_or_else(|| say::unknown_bot(id, ko))?;
    let mut rows = Vec::new();
    let mut notes = Vec::new();

    let current = AgentCli::from_cmd(&cfg.cmd);
    let switch = match cli.as_deref().map(str::trim) {
        None => None,
        Some(asked) => {
            let next = AgentCli::from_key(asked).map_err(|_| {
                say(
                    ko,
                    "모르는 AI예요. claude, codex, grok, antigravity, opencode 중 하나를 주세요.",
                    "Unknown AI. Give one of claude, codex, grok, antigravity, opencode.",
                )
            })?;
            if cfg.headless || current.is_none() {
                return Err(say(
                    ko,
                    "이 봇은 직접 만든 명령으로 돌아가요. AI는 사용자가 Crew 창에서 바꿔요.",
                    "This bot runs a command of its own. The user changes its AI in the Crew window.",
                ));
            }
            (current != Some(next)).then_some(next)
        }
    };
    if switch.is_some() && working(id) {
        return Err(say(
            ko,
            "그 봇이 일하는 중이라 지금은 AI를 바꿀 수 없어요. 일이 끝난 뒤에 다시 하세요.",
            "That bot is working, so its AI cannot change now. Try again once it finishes.",
        ));
    }
    let next = switch.or(current);
    if let Some(cli) = switch {
        rows.push(row("AI", current.map(cli_label), Some(cli_label(cli)), "", ko));
        if cfg.api_key.as_deref().is_some_and(|k| !k.trim().is_empty()) {
            rows.push(say(ko, "**API 키** 등록돼 있음 → 비움", "**API key** set → cleared"));
        }
        notes.push(say(
            ko,
            "AI를 바꾸면 세션은 이어지지 않고 지금까지의 대화 요약으로 넘어가요. 모델과 API 키 설정은 비워져요.",
            "Changing the AI does not keep the session: it goes on from a summary of the chat. The model and API key are cleared.",
        ));
    }

    let asked = if *unset_model {
        Some(None)
    } else {
        model.clone().map(empty_to_none)
    };
    let to = match asked {
        Some(asked) => asked,
        None if switch.is_some() => None,
        None => cfg.model.clone(),
    };
    let mut usage = false;
    if to != cfg.model || (switch.is_some() && to.is_some()) {
        if let Some(model) = to.as_deref() {
            if !next.is_some_and(|cli| known_model(cli, model)) {
                return Err(say(
                    ko,
                    "그 AI에서 Crew가 모르는 모델이에요. 모델 이름을 확인하세요.",
                    "Crew does not know that model for this AI. Check its name.",
                ));
            }
        }
        let none = if ko { "기본 모델" } else { "default model" };
        rows.push(row(if ko { "모델" } else { "Model" }, cfg.model.as_deref(), to.as_deref(), none, ko));
        usage = true;
    }

    let asked = if *unset_effort { Some(None) } else { effort.map(Some) };
    // An effort the new AI does not take is dropped with the move.
    let to = asked.unwrap_or_else(|| cfg.effort.filter(|e| switch.is_none_or(|cli| Effort::of(cli).contains(e))));
    if let Some(effort) = to.filter(|_| to != cfg.effort || switch.is_some()) {
        if !next.is_some_and(|cli| Effort::of(cli).contains(&effort)) {
            return Err(say(
                ko,
                "그 AI가 받지 않는 노력 값이에요.",
                "This AI does not take that effort.",
            ));
        }
    }
    if to != cfg.effort {
        let none = if ko { "기본" } else { "default" };
        rows.push(row(if ko { "노력" } else { "Effort" }, cfg.effort.map(Effort::as_str), to.map(Effort::as_str), none, ko));
        usage = true;
    }
    if usage {
        notes.push(say(
            ko,
            "AI·모델·노력을 바꾸면 사용량이 달라질 수 있어요.",
            "Changing the AI, model or effort can change how much of the plan it uses.",
        ));
    }

    let none = if ko { "없음" } else { "none" };
    if let Some(name) = name.as_deref().map(str::trim).filter(|n| !n.is_empty() && *n != cfg.name) {
        if !member_name_ok(name) {
            return Err(say(
                ko,
                "이름은 40자 안의 글자·숫자·공백과 - _ . · ' 만 쓸 수 있어요.",
                "A name is up to 40 letters, numbers, spaces and - _ . · ' only.",
            ));
        }
        let key = name.to_lowercase();
        if roster_vec().iter().any(|a| &a.id != id && a.display_name().trim().to_lowercase() == key) {
            return Err(say::member_name_taken(name, ko));
        }
        // Its router takes the new name first: an AI change refused after that
        // (the bot started working) would leave half of it done.
        if switch.is_some() && crate::remote::is_rep(id) {
            return Err(say(
                ko,
                "라우터 대표 봇은 이름과 AI를 한 번에 바꿀 수 없어요. 따로 바꾸세요.",
                "A router representative's name and AI cannot change at once. Change them one at a time.",
            ));
        }
        rows.push(row(if ko { "이름" } else { "Name" }, Some(cfg.display_name()), Some(name), none, ko));
    }

    let mut instructions = false;
    for (label, now, asked, unset, guides) in [
        (if ko { "직함" } else { "Title" }, &cfg.title, title, *unset_title, false),
        (if ko { "설명" } else { "Description" }, &cfg.description, description, *unset_description, true),
        (if ko { "역할" } else { "Role" }, &cfg.role, role, *unset_role, true),
    ] {
        let to = match asked {
            _ if unset => None,
            Some(text) => empty_to_none(text.clone()),
            None => continue,
        };
        let from = now.clone().and_then(empty_to_none);
        if to == from {
            continue;
        }
        if let Some(text) = to.as_deref() {
            text_ok(label, text, ko)?;
        }
        rows.push(row(label, from.as_deref(), to.as_deref(), none, ko));
        instructions |= guides;
    }
    if instructions {
        notes.push(say(
            ko,
            "설명과 역할은 그 봇이 따르는 지침이 돼요.",
            "The description and role become instructions that bot follows.",
        ));
    }

    if let Some(shape) = shape.filter(|s| Some(*s) != cfg.avatar_shape) {
        let from = cfg.avatar_shape.and_then(shape_word);
        rows.push(row(if ko { "얼굴 모양" } else { "Face shape" }, from.as_deref(), shape_word(shape).as_deref(), if ko { "기본" } else { "default" }, ko));
    }
    if let Some(asked) = color.as_deref() {
        let color = self::color(asked, ko)?;
        if cfg.avatar_color.as_deref() != Some(&color) {
            let none = if ko { "기본" } else { "default" };
            rows.push(row(if ko { "얼굴 색" } else { "Face color" }, cfg.avatar_color.as_deref(), Some(&color), none, ko));
        }
    }
    let shown = cfg.avatar.clone().filter(|p| Path::new(p).is_file());
    let mut face_now = None;
    let mut face_new = None;
    let mut face_mark = 0;
    if *unset_avatar {
        if cfg.avatar.is_some() {
            face_now = shown;
            rows.push(say(ko, "**얼굴 그림** 지금 그림(아래) → 없음", "**Face picture** the one below → none"));
        }
    } else if let Some(src) = avatar.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let (bytes, _) = face_bytes(src, ko)?;
        face_now = shown;
        rows.push(if face_now.is_some() {
            say(ko, "**얼굴 그림** 아래 첫 번째 그림 → 두 번째 그림", "**Face picture** the first below → the second")
        } else {
            say(ko, "**얼굴 그림** 없음 → 아래 그림", "**Face picture** none → the one below")
        });
        face_new = Some(bytes);
    }
    if let Some(path) = face_now.as_deref() {
        face_mark = file_mark(path);
    }

    let asked = if *unset_cwd || cwd.as_deref() == Some("") {
        Some(None)
    } else {
        cwd.as_deref().map(Some)
    };
    if let Some(asked) = asked {
        let from = cfg.cwd.as_deref().filter(|c| !c.is_empty()).map(crate::paths::expand_tilde);
        // The folder it is in already is no change, whatever folder it is.
        let same = match (&from, asked) {
            (Some(from), Some(to)) => {
                from.canon().ok().is_some_and(|from| crate::paths::expand_tilde(to).canon().ok() == Some(from))
            }
            (from, to) => from.is_none() && to.is_none(),
        };
        if !same {
            let to = asked.map(|c| folder(c, ko)).transpose()?;
            let text = |p: &Path| p.to_string_lossy().into_owned();
            let base = crate::config::demo_root();
            let none = if ko {
                format!("기본 폴더 (`{}`)", base.display())
            } else {
                format!("the default folder (`{}`)", base.display())
            };
            let shown = to.as_ref().map(|(p, _)| text(p));
            let mut line = row(if ko { "작업 폴더" } else { "Folder" }, from.as_deref().map(text).as_deref(), shown.as_deref(), &none, ko);
            // A link says one place and leads to another.
            if let Some((_, real)) = to.as_ref().filter(|(path, real)| path != real) {
                line.push_str(&format!("\n\n{} {}", if ko { "실제 위치:" } else { "Really:" }, quoted(&text(real))));
            }
            rows.push(line);
            notes.push(say(ko, "그 봇은 앞으로 새 작업 폴더에서 일해요.", "That bot works in the new folder from now on."));
            if crate::worktree::enabled_for(id) {
                notes.push(say(
                    ko,
                    "워크트리를 쓰는 봇이라, 새 폴더가 git 저장소면 거기에 새 워크트리를 만들어 일해요. 지금 워크트리는 지워지지 않아요.",
                    "It works in worktrees: if the new folder is a git repository, it gets a new worktree there. The one it has now is kept.",
                ));
            }
            // claude and grok keep a session under the folder it began in.
            if switch.is_none() && matches!(current, Some(AgentCli::Claude | AgentCli::Grok)) {
                notes.push(say(
                    ko,
                    "AI 세션은 폴더에 묶여 있어서 지금까지의 대화 요약으로 새로 시작해요.",
                    "Its AI session belongs to the folder, so a new one starts from a summary of the chat.",
                ));
            }
        }
    }

    if rows.is_empty() {
        return Err(say(ko, "이미 그 값이에요. 바꿀 것이 없어요.", "It is set that way already. There is nothing to change."));
    }
    if switch.is_none() {
        notes.push(say(
            ko,
            "하던 일은 끊지 않고 다음 턴부터 적용돼요.",
            "What it is doing is not cut short. This applies from its next turn.",
        ));
    }

    let group = |bot: &str| match w.group_of(bot).and_then(|g| w.groups.iter().find(|x| x.id == g)) {
        Some(g) if ko => format!("그룹 `{}`", one_line(&visible(&g.name))),
        Some(g) => format!("group `{}`", one_line(&visible(&g.name))),
        None => say(ko, "그룹 없음", "no group"),
    };
    let (asks, target) = if ko { ("요청", "대상") } else { ("Asks", "Bot") };
    let head = format!(
        "**{asks}** `{}` · {}\n**{target}** `{}` (`{id}`) · {}",
        one_line(&visible(&bot_name(me))),
        group(me),
        one_line(&visible(cfg.display_name())),
        group(id),
    );
    let about = format!("{head}\n\n{}\n\n{}", rows.join("\n\n"), notes.join("\n"));
    let stamp = format!("{about}\n{face_mark}");
    Ok(Plan { about, stamp, face_now, face_new })
}
