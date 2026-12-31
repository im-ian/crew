//! Where each message was forwarded to, for the line under the original: by the
//! chat it came from, the original row's id and the row that carried it off.
//! No words are kept. A forward counts only while that row is in its chat,
//! has gone out, and still carries it, so a cancelled, edited, refused or
//! deleted line needs nothing taken back here.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::paths;
use crate::protocol::{ChatMessage, Forwarded, Role};

/// Most forwards kept of one chat. The oldest goes first.
const MAX_PER_CHAT: usize = 500;

static LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Sent {
    id: String,
    to: String,
    row: String,
}

type Kept = BTreeMap<String, Vec<Sent>>;

fn path() -> PathBuf {
    paths::home_dir().join("forwards.json")
}

/// No file is no forwards. One that does not read is left as it is.
fn read() -> Option<Kept> {
    match fs::read(path()) {
        Ok(raw) => serde_json::from_slice(&raw).ok(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Kept::new()),
        Err(_) => None,
    }
}

/// Remembers what `row`, a line of the user's in `chat`, forwards.
pub fn note(chat: &str, row: &ChatMessage) {
    if row.role != Role::User || row.from != "user" || row.peer.is_some() {
        return;
    }
    let forwards = crate::rows::forwards_in(&row.text);
    if forwards.is_empty() {
        return;
    }
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut kept) = read() else {
        return;
    };
    for forward in forwards {
        let list = kept.entry(forward.chat).or_default();
        let sent = Sent { id: forward.id, to: chat.to_string(), row: row.id.clone() };
        if !list.contains(&sent) {
            list.push(sent);
        }
        let over = list.len().saturating_sub(MAX_PER_CHAT);
        list.drain(..over);
    }
    let done = serde_json::to_vec(&kept).map_err(std::io::Error::other).and_then(|raw| {
        fs::create_dir_all(paths::home_dir())?;
        paths::write_atomic(&path(), &raw)
    });
    if let Err(err) = done {
        eprintln!("[crew] write forwards: {err}");
    }
}

/// The messages of `chat` that have been forwarded and sent, oldest first.
pub fn of(chat: &str) -> Vec<Forwarded> {
    let list = {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        read().and_then(|mut kept| kept.remove(chat)).unwrap_or_default()
    };
    let mut wanted: HashMap<&str, HashSet<&str>> = HashMap::new();
    for sent in &list {
        wanted.entry(&sent.to).or_default().insert(&sent.row);
    }
    let rows: HashMap<&str, HashMap<String, ChatMessage>> = wanted
        .into_iter()
        .filter_map(|(to, ids)| Some((to, crate::transcript::rows_by_id(to, &ids)?)))
        .collect();
    let mut out: Vec<Forwarded> = list
        .iter()
        .filter_map(|sent| {
            let row = rows.get(sent.to.as_str())?.get(&sent.row)?;
            let carries = |f: &crate::rows::Forward| f.chat == chat && f.id == sent.id;
            (!row.queued && crate::rows::forwards_in(&row.text).iter().any(carries)).then(|| Forwarded {
                id: sent.id.clone(),
                to: sent.to.clone(),
                row: row.id.clone(),
                ts: row.ts,
            })
        })
        .collect();
    out.sort_by_key(|f| f.ts);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forward_counts_only_while_its_line_has_gone_out() {
        crate::paths::testing::with_home("forwards-sent", || {
            let text = "[crew forward:p1 chat:fw-from from:fw-from at:1]\n처음 글\n[/crew forward]";
            let row = crate::transcript::push_user("fw-to", "user", text);
            crate::transcript::set_queued("fw-to", &row.id, true);
            assert!(of("fw-from").is_empty(), "a waiting line has not gone out");
            crate::transcript::set_queued("fw-to", &row.id, false);
            assert_eq!(of("fw-from").len(), 1);
            crate::transcript::remove_row("fw-to", &row.id);
            assert!(of("fw-from").is_empty(), "a cancelled line says nothing");
        });
    }
}
