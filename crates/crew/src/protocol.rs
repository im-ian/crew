use serde::{Deserialize, Serialize};

use crate::config::{AvatarShape, Effort, Routine};

/// How the refusal of a `SecretCheck` starts; the secret's name follows. The
/// window reads it and says it in the user's language.
pub const SECRET_IN_TEXT: &str = "secret-in-text:";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    Ping,
    /// A bot asks for a secret by name (docs/design/secrets.md). Answered
    /// like `Ask`: `Ok` once the card is up, then `Answered` with a line that
    /// never holds the value. One already saved answers at once.
    SecretRequest {
        agent: String,
        /// One or more env names, one card row each.
        names: Vec<String>,
        /// What each is, by position: `abouts[i]` goes with `names[i]`.
        #[serde(default)]
        abouts: Vec<String>,
        /// A login id above the value, saved under this name. Only with one
        /// name; with a site the two make an account.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user: Option<String>,
        #[serde(default)]
        domains: Vec<String>,
        /// `bot`, `group`, or `all`: what the card starts on.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<String>,
        /// `--new`: ask for a new login though the site has accounts already.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        new: bool,
    },
    /// The user fills in (or closes) a secret card. The only request that
    /// carries a value in; nothing ever carries one out.
    SecretAnswer {
        agent: String,
        message_id: String,
        /// One per card row, in order.
        #[serde(default)]
        values: Vec<SecretValue>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user_value: Option<SecretValue>,
        /// Kept only: `bot`, `group`, `all`. A one-off is the asking bot's.
        #[serde(default)]
        scope: String,
        /// `memory` (one-off: this turn only) or `saved` (kept until deleted).
        #[serde(default)]
        storage: String,
        /// Kept only: a Keychain copy too.
        #[serde(default)]
        keychain: bool,
        /// Each row's sites, in order.
        #[serde(default)]
        domains: Vec<Vec<String>>,
        #[serde(default)]
        closed: bool,
        /// With `closed`: words the user left with it, for the bot to go by.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        note: String,
    },
    /// Settings: add a secret, or write over one's value. `value: None`
    /// keeps the value and changes the rest.
    SecretPut {
        name: String,
        /// `bot/<id>`, `group/<id>`, `all`.
        scope: String,
        /// Its scope before, when this moves it: the value moves along, so
        /// it need not be typed again.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        old_scope: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        about: Option<String>,
        #[serde(default)]
        keychain: bool,
        #[serde(default)]
        domains: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<SecretValue>,
    },
    /// Settings: add an account, or change one (`old`: its key). `pass:
    /// None` keeps the password.
    AccountPut {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        old: Option<String>,
        domains: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        about: Option<String>,
        /// `bot/<id>`, `group/<id>`, `all`.
        scope: String,
        #[serde(default)]
        keychain: bool,
        /// The bots' names for the id and the password. Settings leaves them
        /// out: a changed account keeps its own, a new one is named after
        /// its site (`GITHUB_COM_ID`, `GITHUB_COM_PW`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user_name: Option<String>,
        user: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pass_name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pass: Option<SecretValue>,
    },
    AccountForget {
        key: String,
    },
    /// Settings: the user takes back "this bot uses this account on this
    /// site".
    AccountPickForget {
        agent: String,
        site: String,
    },
    /// A bot runs one of Crew's helpers with its secrets: `curl` with
    /// `{{NAME}}` in its arguments, or `git` and `fill` with `with` as the
    /// password or token (left out: an account for the site, the user's pick
    /// when there are several). Answered with `SecretRan`, masked.
    SecretRun {
        agent: String,
        tool: String,
        args: Vec<String>,
        /// Where `git` runs: the bot's folder.
        #[serde(default)]
        cwd: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        with: Option<String>,
        /// `git`: the secret holding the login id, when `with` is not part
        /// of an account.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user: Option<String>,
    },
    /// Names, never values. With `agent`: what that bot may use. Without:
    /// every secret, for Settings.
    SecretList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
    },
    /// With `agent`: its own name, narrowest scope first. With `scope`
    /// (`bot/<id>`, `group/<id>`, `all`): exactly that one, from Settings.
    SecretForget {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<String>,
    },
    /// Settings: a Keychain copy, or none. An account does it as one.
    SecretUpdate {
        name: String,
        scope: String,
        keychain: bool,
    },
    /// How much the pictures of question cards take; with `purge`, first
    /// remove those of cards no longer waiting (only the ones older than
    /// `older_than_days`, when given).
    /// Where a file `agent` named by the relative path `rel` may be, when it
    /// is not under `base` (the folder it was read from): see `locate`.
    LocateFile {
        agent: String,
        rel: String,
        #[serde(default)]
        base: Option<String>,
    },
    /// What Crew keeps under `uploads`, after clearing when `purge`: one card
    /// or all, and files chats still show only when `used`.
    Storage {
        #[serde(default)]
        purge: bool,
        #[serde(default)]
        card: Option<String>,
        #[serde(default)]
        used: bool,
        #[serde(default)]
        older_than_days: Option<u32>,
    },
    /// How long chats are kept (Settings › Storage).
    ChatRetention,
    /// How much keeping chats for `keep` would remove now.
    ChatRetentionPreview {
        keep: String,
    },
    /// Keep chats for `keep`: `1`, `7`, `14`, `30`, `90`, `365` or
    /// `forever`. A shorter time than now needs the `cutoff` its preview gave:
    /// what is older than that goes right after.
    SetChatRetention {
        keep: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cutoff: Option<u64>,
    },
    List,
    Subscribe,
    /// Keep a line the user typed for a sleeping bot, and send it once the
    /// bot's CLI is out of its limit. It joins the chat then, not before.
    HoldSend {
        agent: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skills: Vec<SkillUse>,
    },
    /// Notes for a bot to read: answered with a secret's value masked.
    Notes {
        notes: crate::memory::Notes,
    },
    /// Whether `text` may be written to a file: refused, with
    /// [`SECRET_IN_TEXT`] and the name, when it holds a live secret's value.
    /// A long paste goes to the bot as a file, past the check a message gets.
    SecretCheck {
        text: String,
    },
    /// Keep notes. Every save of them comes through the daemon, which alone
    /// holds the secrets' values and refuses a text with one in it.
    SaveNotes {
        notes: crate::memory::Notes,
        text: String,
        how: crate::memory::Save,
    },
    /// The user writes a lesson line (`id: None`) or rewrites one. Refused
    /// with [`SECRET_IN_TEXT`] and the secret's name, as `SecretCheck` is.
    LessonPut {
        agent: String,
        id: Option<String>,
        text: String,
        keep: bool,
    },
    /// Leave, change or (`up: None`) take back the user's mark on a reply. A
    /// reason holding a secret's value is refused as a `LessonPut` is.
    FeedbackRate {
        agent: String,
        id: String,
        up: Option<bool>,
        reason: String,
        quote: String,
    },
    /// Take a held line back. It is dropped; the window still has the text.
    CancelHeld {
        agent: String,
        id: String,
    },
    Send {
        agent: String,
        text: String,
        /// Stop the turn under way and start this one now, instead of queuing.
        #[serde(default)]
        steer: bool,
        /// The setting cut in, not the shortcut: the user's lines still
        /// waiting go with this one, ahead of it, instead of being passed.
        #[serde(default, skip_serializing_if = "is_false")]
        keep_order: bool,
        /// The row id the window already drew this line under. The daemon's
        /// row keeps it, so the bubble stays put when that row comes in.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// The skills picked into `text` from the `/` menu.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skills: Vec<SkillUse>,
    },
    Tell {
        from: String,
        #[serde(default)]
        to: String,
        text: String,
        /// `crew tell --now`: cut into the teammate's turn, as a user's steer
        /// does, instead of waiting for it to end.
        #[serde(default, skip_serializing_if = "is_false")]
        now: bool,
        /// `crew tell --fyi`: a note for the teammate's next prompt. It starts
        /// no turn, and nothing answers it.
        #[serde(default, skip_serializing_if = "is_false")]
        fyi: bool,
        /// `crew tell --summary`: one line for what the teammate is doing now.
        /// Empty, and Crew keeps the tell's first sentence instead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
    },
    Input {
        agent: String,
        data: String,
    },
    Resize {
        agent: String,
        cols: u16,
        rows: u16,
    },
    Snapshot {
        agent: String,
    },
    Messages {
        agent: String,
    },
    /// Picture quotes in this chat, including rows the window has not loaded.
    /// The window matches the path. A waiting line, a cancelled one, and
    /// another bot's row are not among them.
    PictureQuotes {
        agent: String,
    },
    /// Which messages of this chat the user forwarded, and where to.
    Forwards {
        agent: String,
    },
    /// Every live chat's bookmarked messages, newest message first.
    Bookmarks,
    /// Bookmark message `id` of `agent`'s chat, or take the bookmark off. Only
    /// the user does this.
    SetBookmark {
        agent: String,
        id: String,
        on: bool,
        /// The part of the message; left out for its words.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        part: Option<BookmarkPart>,
    },
    /// The end of a chat, not all of it: rows from `start` (or the last
    /// `tail`), widened to hold `need` and the rows after `since_ts`.
    /// A card still waiting above that start is named beside the rows.
    /// `end` stops short of the rows the window already holds, for a page
    /// of older ones.
    MessagesPage {
        agent: String,
        #[serde(default)]
        start: Option<usize>,
        #[serde(default)]
        end: Option<usize>,
        tail: usize,
        #[serde(default)]
        need: Option<String>,
        #[serde(default)]
        since_ts: Option<u64>,
        /// The `rev` of the page the asker holds. Rows that have not changed
        /// since come back as `unchanged`, with no rows.
        #[serde(default)]
        rev: Option<String>,
    },
    /// A page of a bot's 보관함, the links and files its chat brought up, read
    /// from the daemon's index. `team` adds what the bots of the group it
    /// leads brought up. `tab` is `links`, `files` or `images`; `after` is the
    /// `next` of the page before.
    ArchiveItems {
        agent: String,
        #[serde(default)]
        team: bool,
        tab: String,
        #[serde(default)]
        query: String,
        #[serde(default)]
        after: Option<crate::archive_index::Cursor>,
        limit: usize,
    },
    AddAgent {
        id: String,
        name: String,
        cmd: Vec<String>,
        cwd: Option<String>,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<Effort>,
        /// Unknown command: each message is appended as its last argument.
        #[serde(default)]
        headless: bool,
        /// No first turn asking what to take on: a bot made from a template
        /// already has its role, and its first turn waits for its group.
        #[serde(default)]
        quiet: bool,
        /// Set as the bot is made, so it never shows without them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        avatar_shape: Option<AvatarShape>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        avatar_color: Option<String>,
        /// The group it goes in: a group id, or `mine` for the calling
        /// bot's own. A bot that names none makes it in its own group.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<String>,
        /// A sub bot: the user makes it for the lead of `group`. A bot's
        /// bot is always one, said or not.
        #[serde(default, skip_serializing_if = "is_false")]
        sub: bool,
        /// The one line of work a sub bot is made for.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task: Option<String>,
    },
    RemoveAgent {
        id: String,
    },
    /// Put a group away with its bots, bring it back, or delete it for good:
    /// `action` is `archive`, `restore` or `delete`, `id` the group's. A
    /// group whose bots are working is archived only with `stop`. `slot` is
    /// where the sidebar had it, kept for the restore.
    GroupArchive {
        action: String,
        id: String,
        #[serde(default)]
        stop: bool,
        #[serde(default)]
        slot: Option<usize>,
    },
    /// Put one bot away, bring it back or delete it for good. Answered with
    /// `GroupArchive`. `action`, `stop` and `slot` are as `GroupArchive`'s,
    /// `id` the bot's. The window's only: a bot's request is refused.
    BotArchive {
        action: String,
        id: String,
        #[serde(default)]
        stop: bool,
        #[serde(default)]
        slot: Option<usize>,
    },
    /// `crew agent done`: a bot whose one piece of work is merged asks what
    /// becomes of it. The daemon fills in `bot` from the caller.
    AgentDone {
        #[serde(default)]
        bot: String,
    },
    /// `crew group add`: a new group holding `bots`, each taken out of the
    /// group it was in. Answered with `Group`.
    GroupAdd {
        name: String,
        #[serde(default)]
        bots: Vec<String>,
        /// The group's working folder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folder: Option<String>,
        /// A bot that is already there leads it; it is taken in as `bots` are.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lead: Option<String>,
        /// A new bot made with the group, in it, as its lead. The group and
        /// the bot are made together or not at all.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        new_lead: Option<NewBot>,
        /// Whether its bots work in folders of their own (git worktrees):
        /// on when left out, as a group made any other way.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worktree: Option<bool>,
        /// The group's notes, written before a new lead is made, so its
        /// first turn reads them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        memory: Option<String>,
    },
    /// `crew group lead`: `lead` leads `group` (an id, a name, or `mine` for
    /// a bot's own), `None` leaves it without one, or `new_lead` is made in
    /// it to lead it. The sub bots the old lead made become the new lead's.
    /// Answered with `Group`.
    GroupSetLead {
        group: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lead: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        new_lead: Option<NewBot>,
    },
    /// `crew team propose`: a group's lead offers team members, and Crew asks
    /// the user on a card which of them to make. Only the ones the user picks
    /// are made, as bots of the lead's group that stay (not sub bots).
    /// Answered with `Pending`, then `Team`.
    TeamPropose {
        members: Vec<TeamMember>,
        /// The lead's group, written by the daemon; what a request says here
        /// is not read.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<String>,
    },
    /// `crew agent add --sub --member`: a group's lead offers several sub
    /// bots, and Crew asks the user on one card which of them to make. Only
    /// the ones the user picks are made. Answered with `Pending`, then `Subs`.
    SubPropose {
        members: Vec<SubOffer>,
        /// The lead's group, written by the daemon; what a request says here
        /// is not read.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<String>,
    },
    /// `crew group join|leave`: `bot` goes into `group` (an id, or `mine`
    /// for the calling bot's own), out of any other; `None` takes it out of
    /// its group. Answered with `Group` for a join and `Ok` for a leave.
    GroupMember {
        bot: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<String>,
    },
    /// How the sub bots `bot` makes are cleared away, and whether it leads.
    /// Answered with `SubCleanup`.
    GetSubCleanup {
        bot: String,
    },
    /// The user sets how the sub bots `bot` makes are cleared away; what is
    /// left out stays. It gives no right. The window's (and the phone's)
    /// alone.
    SetSubCleanup {
        bot: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        archive_on_remove: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        idle_min: Option<u32>,
    },
    /// The user keeps sub bot `bot` as a bot of its own: it is no longer
    /// anyone's sub bot, and Crew no longer clears it away. The window's
    /// (and the phone's) alone. Answered with `SubCleanup`.
    KeepSub {
        bot: String,
    },
    /// Mobile access: `status`, `on`, `off`, `pair` (a new code), or
    /// `revoke` with the device id in `arg`.
    Mobile {
        action: String,
        #[serde(default)]
        arg: Option<String>,
    },
    CloneAgent {
        id: String,
        #[serde(default)]
        name: Option<String>,
        /// What comes along besides the settings. Missing is what a clone
        /// always took.
        #[serde(default)]
        parts: CloneParts,
    },
    SetAgent {
        id: String,
        /// Move it to another CLI Crew knows. Never a command of its own.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cli: Option<String>,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<Effort>,
        #[serde(default)]
        unset_model: bool,
        #[serde(default)]
        unset_effort: bool,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        role: Option<String>,
        #[serde(default)]
        unset_title: bool,
        #[serde(default)]
        unset_description: bool,
        #[serde(default)]
        unset_role: bool,
        #[serde(default)]
        avatar: Option<String>,
        #[serde(default)]
        unset_avatar: bool,
        #[serde(default)]
        shape: Option<AvatarShape>,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        unset_cwd: bool,
    },
    /// Move a bot to another CLI. `custom` needs `cmd`: the message is appended
    /// as that command's last argument.
    SetCli {
        id: String,
        cli: String,
        #[serde(default)]
        cmd: Vec<String>,
    },
    Reset {
        agent: String,
        #[serde(default)]
        drop_routines: bool,
    },
    AddRoutine {
        agent: String,
        name: String,
        schedule: String,
        prompt: String,
        /// Skip a run while this routine's last run is still going.
        #[serde(default)]
        skip_if_running: bool,
    },
    RemoveRoutine {
        agent: String,
        key: String,
    },
    SetRoutineEnabled {
        agent: String,
        key: String,
        enabled: bool,
        /// Flipped by hand in the routine sheet: say so in the bot's chat.
        #[serde(default)]
        notify: bool,
    },
    RunRoutine {
        agent: String,
        key: String,
    },
    EditRoutine {
        agent: String,
        key: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        schedule: Option<String>,
        #[serde(default)]
        prompt: Option<String>,
        #[serde(default)]
        skip_if_running: Option<bool>,
    },
    RoutineRuns {
        agent: String,
        key: String,
    },
    /// How each AI on the default list stands, for Settings: only the daemon
    /// knows which limits and refused keys it has run into.
    FallbackStandings,
    /// End the in-flight turn. Does not undo already-sealed assistant text.
    Interrupt {
        agent: String,
    },
    /// Take back a message still waiting for the bot: it never goes out.
    CancelQueued {
        agent: String,
        message_id: String,
    },
    /// Rewrite a message still waiting for the bot, keeping its place in line.
    EditQueued {
        agent: String,
        message_id: String,
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skills: Vec<SkillUse>,
    },
    /// Send one waiting message without another line in front of it. A turn
    /// already running is left alone; this one is next.
    SendQueued {
        agent: String,
        message_id: String,
    },
    /// Allow-once, allow from now on, or deny a pending judgment card.
    Approve {
        agent: String,
        allow: bool,
        /// Remember this bot: later judgment questions continue without a card.
        #[serde(default)]
        always: bool,
    },
    /// `agent`'s CLI goes and starts again on the same session once its turn
    /// ends, so it connects its tools (MCP) anew, then hears it may go on.
    Reconnect {
        agent: String,
    },
    /// Show the user a text or code file beside `agent`'s chat. `path` is
    /// absolute, with `:<line>` when it opens at a line.
    ShowFile {
        agent: String,
        path: String,
    },
    /// Show a picker or form in chat and wait for the user's answer.
    Ask {
        agent: String,
        question: String,
        options: Vec<String>,
        #[serde(default)]
        inputs: Vec<String>,
        /// How each of `inputs` is typed (see [`AskQuestion::input_specs`]).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        input_specs: Vec<InputSpec>,
        #[serde(default)]
        hint: Option<String>,
        /// Let the user pick more than one option.
        #[serde(default)]
        multi: bool,
        /// More questions on the same card, answered with one submit.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        more: Vec<AskQuestion>,
        /// Pictures on the first question and its options.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<AskImage>,
        /// Options of the first question typed with `--recommended`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        recommended: Vec<usize>,
        /// The card's title (`--title`): what is being decided, over all its
        /// questions.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// A line or two under the title (`--about`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        about: Option<String>,
        /// The first question may be left unanswered (`--optional`).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        optional: bool,
        /// The rows its options are compared by (`--field`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        option_fields: Vec<AskOptionField>,
    },
    /// A bot takes back its own question card that has no answer yet, saying
    /// why (`crew ask close`). `id` names the card; without it the bot's one
    /// open card is closed (`last` closes the newest of several).
    AskClose {
        agent: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default)]
        last: bool,
        reason: String,
    },
    /// Put a pending card off until `until` (ms since the epoch), or bring
    /// it back now with `None`. `when` is how the user saw that time; the
    /// bot is told it in those words.
    SnoozeChoice {
        agent: String,
        message_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<u64>,
        #[serde(default)]
        when: String,
    },
    /// Hand a pending card of `agent`'s chat to the bot `to`, with the
    /// user's `note`: that bot answers it with `crew answer`, straight to
    /// `agent`. An empty `to` takes it back.
    HandOffChoice {
        agent: String,
        message_id: String,
        #[serde(default)]
        to: String,
        #[serde(default)]
        note: String,
    },
    /// A bot answers a card it was handed (`crew answer`): `picks` are
    /// option letters or labels, `N=X` for question N; `values` are
    /// `label=text`; `decline` sends it back to the user with why.
    AnswerAs {
        from: String,
        card_id: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        picks: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        values: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        decline: Option<String>,
        /// Put the question on a card in the answerer's chat for the user
        /// (`--ask-user`), whose answer goes to the bot that asked.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        ask_user: bool,
    },
    /// Run the login of `agent`'s CLI in a pty. One already running stays.
    LoginStart {
        agent: String,
    },
    /// Keys typed into that login.
    LoginInput {
        agent: String,
        data: String,
    },
    /// Stop that login.
    LoginCancel {
        agent: String,
    },
    /// What that login shows now (`Event::LoginScreen`).
    LoginScreen {
        agent: String,
    },
    /// Send an answer still held now, without waiting out the hold.
    SendHeldNow {
        agent: String,
        message_id: String,
    },
    /// Take back an answer still held, before it reaches the bot. The card
    /// opens again.
    UndoAnswer {
        agent: String,
        message_id: String,
    },
    /// Pick, fill, or dismiss a pending choice card.
    AnswerChoice {
        agent: String,
        message_id: String,
        /// Option ids chosen for each question, in order. Ignored when `closed`.
        #[serde(default)]
        answers: Vec<Vec<String>>,
        /// Text typed into each question's fields, in order. Ignored when `closed`.
        #[serde(default)]
        values: Vec<Vec<String>>,
        /// Text typed into each question's "other" row, in order. Ignored when `closed`.
        #[serde(default)]
        others: Vec<String>,
        #[serde(default)]
        closed: bool,
        /// With `closed`: sent by older windows for a message past the card.
        /// The card stays open.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        set_aside: bool,
        /// With `closed`: words the user left with it, for the bot to go by.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        note: String,
        /// Photos the user attached to each question's answer: paths `save_upload`
        /// gave, or files dropped from Finder. Ignored when `closed`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<Vec<String>>,
        /// The names the user's files had, beside `attachments`: an upload
        /// keeps only a safe form of it in its path.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachment_names: Vec<Vec<String>>,
        /// Model and effort the user picked on a spawn card, one row per bot.
        /// Empty on an older window, and ignored when a bot answers.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        spawn: Vec<SpawnPick>,
    },
    Search {
        query: String,
    },
    /// Is a crew-router there? See `docs/router.md`.
    RemoteProbe {
        url: String,
    },
    /// Sign `bot` up as this PC's representative on the router at `url`.
    RemoteJoin {
        url: String,
        alias: String,
        name: String,
        #[serde(default)]
        invite: Option<String>,
        bot: String,
    },
    RemoteList,
    /// `None` leaves a list as it is. Trusted and blocked are account ids.
    RemoteSet {
        alias: String,
        #[serde(default)]
        trusted: Option<Vec<String>>,
        #[serde(default)]
        blocked: Option<Vec<String>>,
    },
    /// Leave the router: the name is free from now.
    RemoteLeave {
        alias: String,
    },
    /// The router's team notes. Without `alias`, the router `bot` represents,
    /// or the only one.
    TeamMemory {
        #[serde(default)]
        alias: Option<String>,
        #[serde(default)]
        bot: Option<String>,
    },
    TeamMemoryAppend {
        #[serde(default)]
        alias: Option<String>,
        #[serde(default)]
        bot: Option<String>,
        text: String,
    },
    /// Replace the notes, only if they are still at `version`.
    TeamMemorySet {
        #[serde(default)]
        alias: Option<String>,
        #[serde(default)]
        bot: Option<String>,
        text: String,
        #[serde(default)]
        version: Option<u64>,
    },
    /// Look through saved files for the values registered now. Changes nothing.
    /// The window only: a bot cannot start it, and the phone is refused later
    /// because its peer is the daemon itself.
    SweepFind,
    /// Replace the picked secrets in Crew's own files. `ticket` is the one
    /// `SweepFound` carried. `ids` are `scope/name`, not the bare name.
    SweepMask {
        ticket: u64,
        ids: Vec<String>,
    },
    /// Stop before the next file. Closing the settings sheet is not this:
    /// that drops the socket, which stops a search and leaves a mask running.
    SweepCancel,
    /// Show the file `SweepHit.file` names in Finder. `path` on the hit is
    /// masked; this number is the real file, known only here.
    SweepOpen {
        ticket: u64,
        file: u64,
    },
    /// `crew skill` (`daemon/manage/skill.rs`). `agent` is the bot that asks,
    /// None for the user at a terminal.
    Skill {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        op: SkillOp,
    },
    Shutdown,
}

/// What `crew skill` does. `name` is a skill's, with or without its slash.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum SkillOp {
    List,
    Show {
        name: String,
    },
    /// `bots` and `groups` both empty: every bot.
    Add {
        name: String,
        #[serde(default)]
        about: String,
        body: String,
        #[serde(default)]
        bots: Vec<String>,
        #[serde(default)]
        groups: Vec<String>,
    },
    /// What is not given stays. `bots` or `groups` given: the skill is for
    /// those only.
    Edit {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rename: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        about: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
        #[serde(default)]
        bots: Vec<String>,
        #[serde(default)]
        groups: Vec<String>,
        #[serde(default)]
        every_bot: bool,
    },
    Remove {
        name: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Pong,
    Secrets {
        secrets: Vec<crate::secrets::SecretInfo>,
        accounts: Vec<crate::secrets::AccountInfo>,
        /// For Settings: which account a bot was told to keep using where.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        picks: Vec<crate::account_pick::AccountPick>,
    },
    Secret {
        secret: crate::secrets::SecretInfo,
    },
    Account {
        account: crate::secrets::AccountInfo,
    },
    SecretRan {
        code: i32,
        stdout: String,
        stderr: String,
    },
    Storage {
        report: StorageReport,
    },
    /// `keep` is None when the setting cannot be read, and nothing is removed.
    ChatRetention {
        keep: Option<String>,
    },
    ChatRetentionPreview {
        rows: u64,
        chats: u64,
        /// The rows counted are those older than this (ms).
        cutoff: u64,
    },
    Located {
        located: crate::locate::Located,
    },
    Notes {
        text: String,
    },
    Ok,
    /// What `Request::Reconnect` set in motion.
    Reconnecting {
        /// Started again already: the bot had no turn running.
        now: bool,
        /// The CLI starts anew every turn, so there was no process to stop.
        fresh_each_turn: bool,
    },
    Cloned {
        id: String,
    },
    /// What `Request::Mobile` answered.
    Mobile {
        info: serde_json::Value,
    },
    /// What `Request::GroupArchive` or `BotArchive` did.
    GroupArchive {
        info: serde_json::Value,
    },
    /// The group `Request::GroupAdd` made, or `GroupSetLead` changed.
    Group {
        group: crate::groups::SidebarGroup,
    },
    /// What came of a `TeamPropose` card: the members made, the ones that
    /// could not be, and the same words the lead gets as a message.
    Team {
        #[serde(default)]
        made: Vec<TeamMade>,
        #[serde(default)]
        failed: Vec<TeamFailed>,
        #[serde(default)]
        note: String,
    },
    /// What came of a `SubPropose` card. The same shape as `Team`: ids stay
    /// in this event, which is the bot's command result.
    Subs {
        #[serde(default)]
        made: Vec<TeamMade>,
        #[serde(default)]
        failed: Vec<TeamFailed>,
        #[serde(default)]
        note: String,
    },
    /// How a bot's sub bots are cleared away (`GetSubCleanup`,
    /// `SetSubCleanup`, `KeepSub`).
    SubCleanup {
        bot: String,
        /// It leads its group, so it may make sub bots.
        #[serde(default)]
        lead: bool,
        /// Another bot made it.
        #[serde(default)]
        sub: bool,
        archive_on_remove: bool,
        idle_min: u32,
    },
    /// A bot's request waits on the user: Crew asked on card `id` in its
    /// chat. Not the answer: the result comes after it on the same
    /// connection, or to the bot as a message once the command is gone.
    Pending {
        id: String,
        note: String,
    },
    Error {
        message: String,
    },
    /// The skills `crew skill list` and `show` answer with.
    Skills {
        skills: Vec<crate::skills::Skill>,
    },
    /// A skill was saved or removed, under the name it has or had.
    SkillDone {
        name: String,
    },
    Agents {
        agents: Vec<AgentInfo>,
    },
    Frame {
        agent: String,
        cols: u16,
        rows: u16,
        text: String,
        status: AgentStatus,
        seq: u64,
    },
    Snapshot {
        agent: String,
        cols: u16,
        rows: u16,
        text: String,
        status: AgentStatus,
    },
    Messages {
        agent: String,
        messages: Vec<ChatMessage>,
    },
    /// What `Request::PictureQuotes` asked for: each picture the user quoted
    /// with a region note, oldest first. `note` is the lines through `marked:`.
    PictureQuotes {
        agent: String,
        quotes: Vec<PictureQuote>,
    },
    /// What `Request::Forwards` asked for, oldest first.
    Forwards {
        agent: String,
        items: Vec<Forwarded>,
    },
    /// What `Request::Bookmarks` asked for.
    Bookmarks {
        items: Vec<BookmarkItem>,
    },
    /// A login's screen as text, and how it stands: running, done, failed,
    /// cancelled, or none before one ran. Never stored. `step` is where a
    /// running one is (`login::Screen`), empty from an older daemon.
    LoginScreen {
        cli: String,
        text: String,
        state: String,
        #[serde(default)]
        step: String,
    },
    /// `messages` are the chat's rows from index `start` of `total`. `rev`
    /// names the rows as they are now; `unchanged` says they are the ones
    /// the asker's `rev` named, and then no rows come. `waiting` names cards
    /// above `start` that still wait on the user.
    MessagesPage {
        agent: String,
        messages: Vec<ChatMessage>,
        start: usize,
        total: usize,
        #[serde(default)]
        rev: String,
        #[serde(default)]
        unchanged: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        waiting: Vec<ChatMessage>,
        /// When chat retention last removed rows from this chat; 0 never. A
        /// window holding rows from before takes them again: they moved.
        #[serde(default, skip_serializing_if = "is_zero")]
        cut: u64,
    },
    /// What `Request::ArchiveItems` asked for.
    ArchiveItems {
        page: crate::archive_index::Page,
    },
    Message {
        agent: String,
        message: ChatMessage,
    },
    Reset {
        agent: String,
        archive: String,
        drop_routines: bool,
    },
    /// A bot's question card was closed by that bot (`crew ask close`).
    AskClosed {
        id: String,
        question: String,
    },
    Told {
        from: String,
        to: String,
        /// The tell cut into the teammate's turn (`crew tell --now`).
        #[serde(default, skip_serializing_if = "is_false")]
        now: bool,
        /// A note for the next prompt (`crew tell --fyi`), not a turn.
        #[serde(default, skip_serializing_if = "is_false")]
        fyi: bool,
        /// Said to the sender: how long the tell waits, and why.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    RoutineRuns {
        agent: String,
        key: String,
        runs: Vec<crate::routine_log::RoutineRun>,
    },
    FallbackStandings {
        list: Vec<crate::fallback::Standing>,
    },
    Search {
        hits: Vec<crate::search::SearchHit>,
    },
    Answered {
        text: String,
    },
    RemoteServer {
        server: crate::remote::RemoteServer,
    },
    Remotes {
        remotes: Vec<crate::remote::RemoteInfo>,
    },
    TeamMemory {
        alias: String,
        text: String,
        version: u64,
    },
    /// Someone changed the team notes first. Nothing was written.
    TeamMemoryConflict,
    /// The notes no longer read what a `SaveNotes` was made from. Nothing was
    /// written.
    NotesChanged,
    /// How far a sweep has walked. `folder` is a top-level name, never a line
    /// from a file. Sent only on the socket that asked, ahead of the result.
    SweepProgress {
        /// `find` or `mask`.
        phase: String,
        files_seen: u64,
        files_done: u64,
        /// Files we tried to read or rewrite and could not. A binary or a
        /// link is not in this number.
        skipped: u64,
        folder: String,
        /// Files this walk will open. Absent until they have been counted,
        /// and the screen then shows no total.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        files_total: Option<u64>,
    },
    /// Where a registered value still is. Name, path and count: never the
    /// value. A long walk sends several of these.
    SweepHits {
        hits: Vec<SweepHit>,
    },
    /// One AI's saved chats. `unchecked` means the folder is not known, so
    /// nothing was opened. Per-file counts are `SweepHit`s with kind `ai`.
    SweepAi {
        cli: String,
        /// `files` or `unchecked`.
        status: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        root: String,
        scanned: u64,
        hits: u64,
        /// Files we tried to read and could not.
        skipped: u64,
        /// Files left closed on purpose, such as a binary or a link.
        #[serde(default)]
        left_out: u64,
    },
    /// The search is done. `ticket` goes back on `SweepMask` with the ids
    /// the user picked.
    SweepFound {
        ticket: u64,
        /// Files we tried to read or rewrite and could not. `unread` names
        /// the ones with a reason, up to a first run, so this is larger only
        /// when that list is cut or a failure has no reason to name.
        skipped: u64,
        /// Files left closed on purpose, such as a binary or a link.
        #[serde(default)]
        left_out: u64,
        unknown: Vec<SweepUnknown>,
        unscanned: Vec<SweepUnscanned>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        ai_unchecked: Vec<String>,
        /// Files that could not be opened. `why` is `busy`, `denied`, or
        /// `gone`. At most a first run of them.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        unread: Vec<SweepUnread>,
    },
    /// The mask is done, or it stopped before the next file.
    SweepDone {
        masked_files: u64,
        /// Places rewritten. Not the file count in `masked_files`.
        #[serde(default)]
        masked: u64,
        report_only: u64,
        /// Files we tried to read or rewrite and could not. A chat named in
        /// `missed` is not counted again here.
        skipped: u64,
        /// Files left closed on purpose, such as a binary or a link.
        #[serde(default)]
        left_out: u64,
        cancelled: bool,
        /// Chats a mask did not finish: a reply was still being written, the
        /// file could not be read or written, or a cancel meant they never
        /// started. Empty when every loaded chat was masked.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        missed: Vec<SweepMissed>,
    },
    Shutdown,
}

/// One place a registered value was found. `kind` is `mask` (Crew will
/// rewrite it), `report` (left as it is), `server` (the team notes, whose
/// original is on the server), or `ai` (not Crew's file).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SweepHit {
    pub id: String,
    pub name: String,
    /// Masked. A value in a folder name is masked here too. Open it with
    /// `SweepOpen` and `file`, not with this string.
    pub path: String,
    pub count: u64,
    pub kind: String,
    /// Which file this hit is, for `SweepOpen`. The same file shares one
    /// number across secrets.
    #[serde(default)]
    pub file: u64,
    /// The bot this file belongs to, when the path says so and that bot is
    /// registered. Empty when it is not known. Never a guess.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bot: String,
}

/// A file the search could not open. `path` is masked. `why` is `busy`,
/// `denied`, or `gone`, and nothing else: an error string can carry a path.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SweepUnread {
    pub path: String,
    pub why: String,
    /// Which file this is, for `SweepOpen`.
    #[serde(default)]
    pub file: u64,
    /// Set on the same rule as `SweepHit.bot`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bot: String,
}

/// One chat `SweepDone` names in `missed`: a reply was still being written,
/// the file could not be read or written, or a cancel meant it never started.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SweepMissed {
    /// The chat's id, masked when it holds a value.
    pub chat: String,
    /// Masked path. Open it with `file`.
    pub path: String,
    pub file: u64,
}

/// A top-level name in the Crew home that no rule names. Counted, not rewritten.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SweepUnknown {
    pub name: String,
    pub files: u64,
}

/// A folder the sweep does not open. Always named, so the screen can say so.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SweepUnscanned {
    pub name: String,
    pub present: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentInfo {
    pub id: String,
    pub name: String,
    pub status: AgentStatus,
    pub cmd: Vec<String>,
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Effort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_shape: Option<AvatarShape>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// The secret's name when this bot's own CLI runs on an API key and not its
    /// login. Never the key itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(default)]
    pub routines: Vec<Routine>,
    /// The ids of the messages whose words the user bookmarked in this chat.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bookmarks: Vec<String>,
    /// Pictures and cards bookmarked in this chat.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bookmarked_parts: Vec<BookmarkRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    /// One line for the work a teammate just handed this bot. About 40
    /// characters. Gone once that result is in and nothing else is running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub last_ts: u64,
    /// What the bot's last reply said the user could send next: the composer's
    /// suggestion. Gone when the next reply has none, or the setting is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggest: Option<String>,
    /// The message id of the reply that said it. The same words on a later
    /// reply are another suggestion, offered again after this one is put away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggest_id: Option<String>,
    /// Unknown command that chats, instead of a long-lived terminal.
    #[serde(default, skip_serializing_if = "is_false")]
    pub headless: bool,
    /// The last turn ended in an error and had nothing to say. It stays until
    /// the next turn starts, so a window opened later still knows.
    #[serde(default, skip_serializing_if = "is_false")]
    pub failed: bool,
    /// A question card is open and waiting for the user.
    #[serde(default, skip_serializing_if = "is_false")]
    pub asking: bool,
    /// While `asking`: what that card is called (`transcript::card_label`),
    /// so the titlebar notice can name it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask_title: Option<String>,
    /// Its turn, the running one or the last, answers a bot waiting on it.
    /// That bot finishes in its own chat, so this one's end is no news for
    /// the user. It stays until the next turn starts, like `failed`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub for_bot: bool,
    /// Lead-only notifications are on and another bot leads its group, so its
    /// finish, failed or not, says nothing. A question or a look it needs
    /// still does (`notify::finish_quiet`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub finish_quiet: bool,
    /// Its finish waits for a teammate it gave work to with `crew tell`, or
    /// for that answer to start its turn: it is not done yet.
    #[serde(default, skip_serializing_if = "is_false")]
    pub awaiting: bool,
    /// While `awaiting`: the running or last turn answers a line the user
    /// sent meanwhile, so that turn's end is news for them.
    #[serde(default, skip_serializing_if = "is_false")]
    pub answered: bool,
    /// The router alias of a bot on another PC. Its id is `<alias>/<account>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    /// That bot's PC is connected to the router, and so is this one.
    #[serde(default, skip_serializing_if = "is_false")]
    pub remote_online: bool,
    /// The bot answered and its CLI is up only for this background work, such
    /// as a CI watch. A message waits for it instead of stopping it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub watch: Vec<Watch>,
    /// The subagents of this bot's CLI: the ones running and the ones that
    /// ended since the bot last started on its own, so the header can list
    /// them while any is still running.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subagents: Vec<SubAgent>,
    /// The folder the bot's CLI runs in: its own worktree when worktrees are
    /// on, so not `cwd` then. A path the bot writes is read from here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_dir: Option<String>,
    /// Bots this one ran `crew tell` to and still waits on for the answer,
    /// in the order it handed the work out. A teammate's bot on another PC
    /// counts too. Empty for a bot waiting on nobody.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting_on: Vec<String>,
    /// Of `waiting_on`, the bots whose turn for this one failed with nothing
    /// said. No answer is coming; this bot was told so and not woken. They
    /// stay until this bot's next turn, or until it asks them again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting_failed: Vec<String>,
    /// Its CLI is out of its plan, it has no turn, and no other AI on the
    /// default list is free to take one: it rests until the limit is over.
    /// A bot with a turn running, waiting on the user, or exited is never
    /// asleep, and one another AI covers is `covered`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asleep: Option<Asleep>,
    /// Its CLI is out of its plan, and its next turn runs on another AI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub covered: Option<Covered>,
    /// Its CLI needs a login (`crate::login`): the CLI's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
    /// Lines the user asked to hand over once its CLI's limit is over. They
    /// are not in the chat yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<HeldSend>,
    /// Its CLI is folding the earlier conversation into a summary right now.
    /// The chat shows a passing "compacting" balloon while it lasts; nothing
    /// is kept in the transcript.
    #[serde(default, skip_serializing_if = "is_false")]
    pub compacting: bool,
    /// Another bot made it, for one job (`perms.json`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub: Option<crate::perms::Sub>,
    /// A sub bot at rest: when Crew clears it away (ms since the epoch), as
    /// things stand. None while it works, or for any other bot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clears_at: Option<u64>,
    /// Lines waiting for it to take them: tells and messages not started yet.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub waiting: u32,
    /// While it works: whole minutes since its turn began. None at rest, or
    /// when Crew does not know when it began (a terminal bot).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_min: Option<u64>,
}

fn is_zero_u32(n: &u32) -> bool {
    *n == 0
}

/// A bot resting because its CLI used up its plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asleep {
    /// The CLI's program name: `grok`, `claude`, `codex`.
    pub cli: String,
    /// The secret's name when the bot's own CLI runs on an API key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Unix seconds the plan resets, when it said. Without it the CLI is tried
    /// again every ten minutes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
}

/// A bot whose own CLI is out of its plan, and whose next turn runs on `to`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Covered {
    pub from: String,
    /// The secret's name when `from` is the bot's own API key and not its login.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_key: Option<String>,
    pub to: String,
    /// The secret's name when `to` runs on an API key and not its login.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
}

/// A line the user typed for a bot that was asleep, kept to send when it wakes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldSend {
    /// The row id the line takes in the chat once it is sent.
    pub id: String,
    pub text: String,
    /// When it was held, in ms since the epoch.
    pub at: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<SkillUse>,
}

/// One task a bot left running after it answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Watch {
    /// The task's own description, such as "Watch PR 1352 CI until it finishes".
    pub what: String,
    /// When it started, in ms since the epoch.
    pub since: u64,
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
    System,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::System => "system",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageKind {
    Sent,
    Received,
    Routine,
    Handoff,
    /// A teammate's reply while its background work still runs: a progress
    /// report, not the result. Drawn like a handoff, labelled as in progress.
    Progress,
    Tool,
    /// Crew's line where the CLI folded the earlier conversation.
    Compact,
    /// A file the bot showed with `crew show`. The text is its absolute path,
    /// with `:<line>` when it opens at a line. The window draws it beside the chat.
    File,
    /// Crew's line that the bot's CLI needs a login, with the button that runs it.
    Login,
    /// That line once the login worked: folded, with no button.
    LoginDone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalState {
    Pending,
    Allowed,
    Denied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ChoiceState {
    #[default]
    Pending,
    Answered,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChoiceOption {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// A picture beside the option (`crew ask -o … --image …`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<ChoiceImage>,
    /// The asker recommends it (`--recommended`, or `(추천)` at the label's end).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recommended: bool,
    /// Stands alone on a multi pick: "select all" leaves it out, picking it
    /// clears the rest, and picking another clears it. A team or sub-bot card
    /// marks the option that makes no one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exclusive: bool,
    /// What the option comes to, row by row (`--field "기준=값"`), so the
    /// options can be compared side by side.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<OptionField>,
    /// A sub bot this option offers. Absent on an ordinary option and on
    /// "make no one". The window draws the spawn card from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spawn: Option<SpawnSpec>,
}

/// One sub bot a spawn card offers, and what became of it once answered.
/// The face is chosen here, before the bot has an id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpawnSpec {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub task: String,
    /// CLI key: `claude`, `grok`, …
    pub cli: String,
    /// The model the card offered, after the default AI's fill. Empty is the CLI's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Effort>,
    pub shape: String,
    pub color: String,
    /// The one model and effort of this CLI that start on a key registered in
    /// settings. Absent: every pick starts on the login.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<SpawnKey>,
    /// A bot with this name is already here.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub taken: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<SpawnEnd>,
}

/// The model and effort a new bot starts on a registered key with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpawnKey {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Effort>,
}

/// What holds for every bot on a spawn card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpawnFacts {
    /// Display name of the group they join. Empty: none.
    #[serde(default)]
    pub group: String,
    /// Where they work, shortened. Empty: a new folder of their own.
    #[serde(default)]
    pub folder: String,
    pub idle_min: u32,
    pub keep_chat: bool,
    /// Rows the user approves besides the job: description, role, face.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<String>,
}

/// What making that one bot came to. `why` is for the user and names no id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SpawnEnd {
    Made { id: String },
    Failed { why: String },
    Skipped,
}

/// The model and effort the user picked for one offered bot.
/// A missing row means the offer. The CLI stays the offer's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpawnPick {
    pub id: String,
    /// Empty or missing: the CLI's default model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Empty or missing: no effort. A word the AI does not take is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

/// One row of an option's comparison: a key such as 비용, and its value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OptionField {
    pub key: String,
    pub value: String,
}

/// A picture on a question card. The daemon keeps its own copy under the
/// Crew home's `uploads/asks`, so the card still shows it when the bot's file
/// moves, and a phone reaches it through `/api/file`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChoiceImage {
    /// The copy to show. Empty when there is none (see `error`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    /// The http(s) address it came from, so a failed download still links.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Pixel size, when the format says it, so the card keeps its place and
    /// knows a tall picture before it loads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h: Option<u32>,
    /// Why there is no copy, for a picture from the web that could not be
    /// fetched: shown as a link instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// A file a user attached that is not a picture: shown as a chip with
    /// its name and size.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub file: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

/// One card of Settings › Storage.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageCard {
    pub id: String,
    pub bytes: u64,
    pub files: u64,
    /// What may be cleared now and no chat shows.
    pub unused_files: u64,
    pub unused_bytes: u64,
    /// What may be cleared now although a chat shows it.
    pub used_files: u64,
    pub used_bytes: u64,
    /// Kept for being under a day old.
    pub recent_files: u64,
    /// Kept because the user locked them.
    pub kept_files: u64,
    /// Kept by a question or a send still waiting.
    pub locked_files: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageReport {
    pub cards: Vec<StorageCard>,
    /// What a clean-up just removed.
    pub removed_files: u64,
    pub removed_bytes: u64,
    /// Chats and records that could not be read. A clean-up removes nothing
    /// while there are any: a file only they name would look unused.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unread_records: u64,
}

/// A picture as `crew ask` was given it: a path or an http(s) URL, on the
/// question (`option` is `None`) or on the option at that index.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskImage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option: Option<usize>,
    pub src: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChoiceField {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secret: bool,
    /// What the field takes. Its keys sit beside `id` and `label`, and a
    /// plain text field adds none, so an older card reads the same.
    #[serde(flatten)]
    pub spec: InputSpec,
}

/// What an answer field takes: `crew ask -i "라벨" --type <kind>`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", from = "String")]
pub enum FieldKind {
    #[default]
    Text,
    Date,
    Time,
    Datetime,
    Daterange,
    Number,
    Slider,
    Long,
    Url,
    Email,
    Order,
    File,
    Folder,
    Bot,
}

/// A kind this build does not know reads as text.
impl From<String> for FieldKind {
    fn from(raw: String) -> Self {
        FieldKind::parse(&raw).unwrap_or_default()
    }
}

impl FieldKind {
    pub const ALL: [FieldKind; 14] = [
        FieldKind::Text,
        FieldKind::Date,
        FieldKind::Time,
        FieldKind::Datetime,
        FieldKind::Daterange,
        FieldKind::Number,
        FieldKind::Slider,
        FieldKind::Long,
        FieldKind::Url,
        FieldKind::Email,
        FieldKind::Order,
        FieldKind::File,
        FieldKind::Folder,
        FieldKind::Bot,
    ];

    pub fn name(self) -> &'static str {
        match self {
            FieldKind::Text => "text",
            FieldKind::Date => "date",
            FieldKind::Time => "time",
            FieldKind::Datetime => "datetime",
            FieldKind::Daterange => "daterange",
            FieldKind::Number => "number",
            FieldKind::Slider => "slider",
            FieldKind::Long => "long",
            FieldKind::Url => "url",
            FieldKind::Email => "email",
            FieldKind::Order => "order",
            FieldKind::File => "file",
            FieldKind::Folder => "folder",
            FieldKind::Bot => "bot",
        }
    }

    pub fn parse(raw: &str) -> Option<FieldKind> {
        let raw = raw.trim().to_ascii_lowercase();
        FieldKind::ALL.into_iter().find(|k| k.name() == raw)
    }

    pub fn is_text(&self) -> bool {
        *self == FieldKind::Text
    }
}

/// How one `--input` is typed, as `crew ask` took it. Every key is left out
/// when unset, so a plain text input has nothing here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InputSpec {
    #[serde(default, skip_serializing_if = "FieldKind::is_text")]
    pub kind: FieldKind,
    /// Lowest value: a number, `YYYY-MM-DD`, or `YYYY-MM-DDTHH:MM`, as typed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<String>,
    /// Number and slider step; minutes for time and datetime.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// Where the field starts, in the kind's own format.
    #[serde(default, rename = "default", skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
    /// Slider end labels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right: Option<String>,
    /// Slider marks at each step.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ticks: bool,
    /// File types a file field takes, e.g. `.pdf,image/*`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accept: Option<String>,
    /// More than one file or bot.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub many: bool,
    /// A bot field also lists groups.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub groups: bool,
    /// The things an order field puts in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<String>,
    /// The user may leave it empty (`--optional` after the `--input`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
    /// The user has to fill it (`--required` after the `--input`). Without
    /// either mark, an input beside options may stay empty, and an input on
    /// a question with no options has to be filled.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
}

impl InputSpec {
    pub fn is_plain(&self) -> bool {
        *self == InputSpec::default()
    }
}

/// One question of a `crew ask` card, as the CLI took it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AskQuestion {
    pub question: String,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub inputs: Vec<String>,
    /// How each of `inputs` is typed, by the same index. Left out when every
    /// input is plain text, so an older daemon reads the same request; a
    /// missing entry is text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input_specs: Vec<InputSpec>,
    #[serde(default)]
    pub hint: Option<String>,
    #[serde(default)]
    pub multi: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<AskImage>,
    /// Indexes of the options typed with `--recommended` after them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recommended: Vec<usize>,
    /// Indexes of options that stand alone (`exclusive` on the card).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclusive: Vec<usize>,
    /// The user may leave the question unanswered (`--optional`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
    /// The `--field` rows typed after its options.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub option_fields: Vec<AskOptionField>,
    /// Asked only when earlier answers fit (`--if`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub when: Vec<Condition>,
}

/// One `--if "N=라벨[,라벨…]"`: question `q`, counted from 0 and before the
/// one it is on, has one of `any` picked. Every condition on a question has
/// to hold for it to be asked.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Condition {
    pub q: usize,
    /// Option labels.
    pub any: Vec<String>,
}

/// A `--field "key=value"` as `crew ask` took it, on the option at `option`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskOptionField {
    pub option: usize,
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChoiceQuestion {
    pub question: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default)]
    pub options: Vec<ChoiceOption>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<ChoiceField>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub multi: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selected: Vec<String>,
    /// The user's own answer, typed instead of (or, on a multi pick, beside) the options.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub other: String,
    /// Pictures for the question itself, shown under its hint.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ChoiceImage>,
    /// Photos the user attached to their answer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answer_images: Vec<ChoiceImage>,
    /// The user may leave it unanswered (`crew ask --optional`). Without it
    /// the question is to be answered.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
    /// Asked only when earlier answers fit (`crew ask --if`); otherwise it
    /// is off the user's path, and neither shown nor answered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub when: Vec<Condition>,
    /// Model and effort the user picked, by option id. Empty: the offer.
    /// Written only when the user answers, never when a bot does.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spawn_picks: Vec<SpawnPick>,
    /// Set on a spawn card only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spawn_facts: Option<SpawnFacts>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChoiceCard {
    pub id: String,
    pub questions: Vec<ChoiceQuestion>,
    #[serde(default)]
    pub state: ChoiceState,
    /// Set when the bot that asked took the card back (`crew ask close`). A
    /// card the user closed has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_by_bot: Option<BotClosed>,
    /// What the card decides (`crew ask --title`), above its questions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The background under the title (`crew ask --about`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// Where the user's answer is on its way to the bot. None on a card
    /// answered before this was kept, or closed: that one went at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<AnswerDelivery>,
    /// While the answer is held: when it goes, in ms since the epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_until: Option<u64>,
    /// While the answer is held: how long the whole wait is, in ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_ms: Option<u64>,
    /// The answer's row in the chat, once it went as a message. While that
    /// row still waits in the bot's line, the answer can be changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_row: Option<String>,
    /// The user put the card off until then, in ms since the epoch. Until
    /// then it is not counted as waiting: no island, no ⌘G.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snoozed_until: Option<u64>,
    /// The card came back from being put off, so it says so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resurfaced: bool,
    /// The bot the user handed the card to. Until it answers or sends it
    /// back, the card is not waiting on the user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handed_to: Option<String>,
    /// What the user told that bot with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handed_note: Option<String>,
    /// The bot that answered the card for the user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_by: Option<String>,
    /// The bot it was handed to sent it back, and why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declined: Option<HandDeclined>,
    /// A card Crew asks of the user itself (which account, which sign-in
    /// tools): no bot is handed it or answers it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub crew_only: bool,
    /// The user closed it, which cancels what it asked. Not set when the bot
    /// took it back, its turn was stopped, or a message was sent past it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub closed_by_user: bool,
    /// The chat line that carries the user's close of this card to the bot:
    /// the words they left, or the answer line of a close without any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_row: Option<String>,
    /// Crew asking which account a bot uses on a site: the window draws the
    /// accounts as a list of their own, and the answer is still the
    /// questions' (the account, then whether to keep it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<AccountAsk>,
    /// Crew sent this question to the bot the asker works for, not to the
    /// user, because it asked while doing that bot's work. The asker's chat
    /// shows a line, not the card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routed: Option<Routed>,
    /// A card in the chat of the bot the asker works for: the user's copy of
    /// that asker's question. Their answer goes to the asker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub for_bot: Option<ForBot>,
}

/// Where Crew sent a question that a bot asked in the middle of its work for another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Routed {
    /// The bot it went to (the group's lead, or a sub bot's maker).
    pub to: String,
    /// The user's copy of the card in that bot's chat, once it passed the
    /// question on to the user (`crew answer --ask-user`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy: Option<String>,
}

/// The bot that asked, and its own card, for the user's copy of a question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForBot {
    pub bot: String,
    pub card: String,
}

/// What an account card shows. Ids and notes only: never a password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AccountAsk {
    /// The site the bot's command talks to: `github.com`.
    pub site: String,
    /// What asks: `git`, `fill` (a sign-in), or `request` (a login asked for).
    pub tool: String,
    /// The command as the bot ran it, values only by name: `git push origin main`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// In the order of the first question's options.
    pub accounts: Vec<AccountChoice>,
    /// The first question ends with "a new account".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub offer_new: bool,
    /// When the command waiting on the card stops waiting, in ms since the
    /// epoch. An answer after that still reaches the bot, as a message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
}

/// One account on an account card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AccountChoice {
    /// The login id, which may be shown.
    pub user: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// The bots' name for its password, shown small.
    pub pass_name: String,
    /// When a bot last used it, in ms since the epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_at: Option<u64>,
}

/// A handed card sent back by the bot it went to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandDeclined {
    pub by: String,
    pub reason: String,
}

/// A sent answer: held a few seconds so the user can undo it, then handed to
/// the bot's waiting `crew ask` (read), or put in its line as a message
/// (queued) when the ask had already gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnswerDelivery {
    Held,
    Queued,
    Read,
}

/// Why a bot closed its own question card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotClosed {
    pub reason: String,
}

/// A skill the user picked from the `/` menu. The line keeps its `/name`; the
/// bot hears the skill's text in that place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillUse {
    pub name: String,
    /// Where its `/name` starts in the line, in characters.
    pub at: usize,
    /// The text as it was when the line was sent. The daemon reads it from the
    /// skill: what a window sends here is not used.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
}

/// One sent forward of a message: the original row, the chat it went to, the
/// row that carried it there and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Forwarded {
    pub id: String,
    pub to: String,
    pub row: String,
    pub ts: u64,
}

/// A picture the user quoted with regions, as stored. `note` runs through
/// `marked:` and nothing after it. The window decides which open picture it
/// belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PictureQuote {
    /// The chat row this quote was sent in. A number is not unique across rows.
    pub id: String,
    pub path: String,
    pub ts: u64,
    pub note: String,
}

/// A part of a message that is bookmarked on its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BookmarkPart {
    /// One picture, by its path or address as the message writes it.
    Image { path: String },
    /// The question, secret or permission card the row holds.
    Card,
}

/// A bookmarked part, on the bot list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookmarkRef {
    pub id: String,
    pub part: BookmarkPart,
}

/// One line of the bookmark list. Its words are read from the chat each time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookmarkItem {
    /// The chat it is in.
    pub agent: String,
    pub id: String,
    /// The user wrote it; else the bot did.
    pub mine: bool,
    /// When the message was sent, and when it was bookmarked.
    pub ts: u64,
    pub at: u64,
    /// What of the message is bookmarked; left out for its words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<BookmarkPart>,
    /// `question`, `secret` or `approval`, when the part is a card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<String>,
    /// The start of its words, or a card's title; empty when there are only
    /// attachments, for a picture, and for a secret card.
    pub preview: String,
    /// `image` or `file`, when it holds an attachment. A picture is named
    /// before a file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment: Option<String>,
    /// That attachment's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Where a picture is, to show it small.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: String,
    pub role: Role,
    pub from: String,
    pub text: String,
    pub ts: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub queued: bool,
    /// On a row from a turn another bot asked for: that bot's id. The reply is
    /// copied into its chat, so here the row belongs to the exchange with it.
    /// It is shown beside this chat's thread, not in it, and is not unread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<MessageKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<ApprovalState>,
    /// The three below are boxed: few rows carry one, and inline they made
    /// every row of a loaded chat about 1 KB. serde reads and writes a box
    /// as what it holds, so a row's line is the same on disk and on the wire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<Box<ChoiceCard>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<Box<SecretCard>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_event: Option<Box<SecretEvent>>,
    /// Sent receipt of a user's @mention. The sentence was typed in this chat
    /// and forwarded to another bot, so a side chat must not speak it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mention: bool,
    /// A question card's answer, sent on as the user's line. The card shows
    /// the answer, so the thread does not show this line too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub answer: bool,
    /// On the row that hands a subagent its work: which one, what it was asked
    /// for, how it went and how long it took. The thread draws its line of
    /// subagents from these rows, so the record stays after the work ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub: Option<Box<SubAgent>>,
    /// The skills picked into this line, where each stands in `text`. A boxed
    /// slice, as few rows carry any.
    #[serde(default, skip_serializing_if = "no_skills")]
    pub skills: Box<[SkillUse]>,
}

fn no_skills(skills: &[SkillUse]) -> bool {
    skills.is_empty()
}

impl ChatMessage {
    /// What the bot heard of this line: `text` with each picked skill's words
    /// in its place.
    pub fn heard(&self) -> std::borrow::Cow<'_, str> {
        crate::skills::heard(&self.text, &self.skills)
    }
}

/// How a subagent the bot started stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubState {
    #[default]
    Running,
    Done,
    Failed,
    /// Stopped before it finished, or lost when its CLI went away.
    Stopped,
}

impl SubState {
    pub fn ended(self) -> bool {
        self != SubState::Running
    }
}

/// One subagent a bot's CLI started on its own: Claude's `Agent` tool, grok's
/// `spawn_subagent`, agy's `invoke_subagent`. It is no roster bot and has no chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubAgent {
    /// The call that started it.
    pub id: String,
    /// Its type, such as `Explore` or `general-purpose`.
    pub kind: String,
    /// What it was asked to do, in the call's own short description. Empty when
    /// the call gave none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub what: String,
    pub state: SubState,
    /// When it started, in ms since the epoch.
    pub since: u64,
    /// When it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
    /// What it handed back, when it handed back words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStatus {
    Working,
    Idle,
    Blocked,
    Exited,
}

impl AgentStatus {
    pub fn label(self, lang: &str) -> &'static str {
        let en = lang == "en";
        match self {
            AgentStatus::Working => {
                if en {
                    "working"
                } else {
                    "작업 중"
                }
            }
            AgentStatus::Idle => {
                if en {
                    "idle"
                } else {
                    "대기"
                }
            }
            AgentStatus::Blocked => {
                if en {
                    "blocked"
                } else {
                    "차단됨"
                }
            }
            AgentStatus::Exited => {
                if en {
                    "exited"
                } else {
                    "종료됨"
                }
            }
        }
    }
}

/// A secret typed into a card. Its `Debug` never shows it, and it is wiped
/// from memory when dropped.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretValue(pub zeroize::Zeroizing<String>);

impl std::fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(crate::secrets::MASK)
    }
}

impl SecretValue {
    pub fn new(value: impl Into<String>) -> Self {
        SecretValue(zeroize::Zeroizing::new(value.into()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SecretCardState {
    #[default]
    Pending,
    Saved,
    Closed,
}

/// One row of a secret card: an env name and what it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecretField {
    /// `GITHUB_PW`: shown first, and cannot be changed on the card.
    pub name: String,
    /// `GitHub 비밀번호`: shown after the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    #[serde(default)]
    pub domains: Vec<String>,
}

/// A secret card in a chat: what was asked, and once saved, how it was
/// kept. Never a value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecretCard {
    pub id: String,
    pub fields: Vec<SecretField>,
    /// The name of a login-id field above the one value, when the bot asked
    /// for one. Bots' name only: a login card is shown by its site.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// A login: an id and a password for a site. Shown as "<site> 로그인"
    /// with an id and a password field, never the names.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub login: bool,
    /// `bot`, `group`, or `all`: what the card starts on, then what was picked.
    pub scope: String,
    /// The bot's group, when it is in one: `group` needs it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// `memory` (one-off, the default) or `saved`.
    #[serde(default)]
    pub storage: String,
    #[serde(default)]
    pub keychain: bool,
    #[serde(default)]
    pub state: SecretCardState,
    /// Once saved: the names whose values are shorter than output masking
    /// looks for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub short: Vec<String>,
    /// As `ChoiceCard::close_row`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_row: Option<String>,
}

/// A line in a chat about a secret: `saved`, `deleted`, `updated`, `used`,
/// `login_ok`, `login_failed`, `login_pending`. Never a value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecretEvent {
    pub kind: String,
    /// Env values' names. Empty for a login, which is shown by its site.
    #[serde(default)]
    pub names: Vec<String>,
    /// A login's site.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site: Option<String>,
    /// A login's id, which may be shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// `bot/<id>`, `group/<id>`, `all`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default)]
    pub keychain: bool,
    pub at: u64,
    /// For a use: where (`git github.com`, `curl api.github.com`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// For a use: how many values were masked in what came back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub masked: Option<u32>,
    /// `login_failed` / `login_pending`: why, as a code the window words:
    /// `wrong_credentials`, `needs_2fa`, `captcha`, `timeout`, `site_error`,
    /// `unknown`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The site's own words for it, masked, when it said any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_text: Option<String>,
    /// `used`: every use folded into this one line in the turn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uses: Vec<SecretUseLine>,
}

/// One use folded into a `used` (or login) line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecretUseLine {
    pub at: u64,
    /// `fill`, `git`, `curl`.
    pub how: String,
    /// Where, in a few words: `git push github.com`, `curl GET https://…`,
    /// or the login page.
    pub target: String,
    /// What ran, as the bot wrote it: values stand as `{{NAME}}`. The value
    /// is put in only when it runs, so this never held one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// `ok`, `failed`, or `running`.
    pub state: String,
    /// `HTTP 401`, the page it reached, or why it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Values masked in what came back.
    #[serde(default)]
    pub masked: u32,
}

impl Request {
    pub fn to_line(&self) -> anyhow::Result<String> {
        Ok(serde_json::to_string(self)?)
    }
}

impl Event {
    pub fn to_line(&self) -> anyhow::Result<String> {
        Ok(serde_json::to_string(self)?)
    }

    pub fn from_line(line: &str) -> anyhow::Result<Self> {
        Ok(serde_json::from_str(line)?)
    }
}

/// Marked 1:1 envelope injected into the recipient PTY.
pub fn envelope(from: &str, text: &str) -> String {
    let from = from.trim();
    let from = if from.is_empty() { "user" } else { from };
    format!("[crew from:{from}]\n{text}")
}

/// Marked routine envelope injected into the agent's PTY.
pub fn routine_envelope(name: &str, prompt: &str) -> String {
    format!("[crew routine:{name}]\n{prompt}")
}

/// Live roster / system note injected into a running PTY (does not kill the session).
pub fn system_envelope(text: &str) -> String {
    format!("[crew system]\n{text}")
}

/// Teammate reply for the caller. A turn of its own when the caller asked with
/// `crew tell`, otherwise it rides the caller's next prompt.
pub fn handoff_envelope(from: &str, text: &str) -> String {
    let from = from.trim();
    let from = if from.is_empty() { "user" } else { from };
    format!("[crew handoff from:{from}]\n{text}")
}

/// A teammate's reply that is not its result: the turn ended with background
/// work still running, and the result comes later as a handoff.
pub fn progress_envelope(from: &str, text: &str) -> String {
    let from = from.trim();
    let from = if from.is_empty() { "user" } else { from };
    format!("[crew progress from:{from}]\n{text}")
}

/// A bot the user makes with a group, or for it, to lead it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewBot {
    /// Empty: Crew makes one from `name`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub name: String,
    pub cmd: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Effort>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub headless: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_shape: Option<AvatarShape>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_color: Option<String>,
    /// No first turn asking what to take on.
    #[serde(default, skip_serializing_if = "is_false")]
    pub quiet: bool,
}

/// One sub bot a lead offers (`crew agent add --sub --member`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubOffer {
    pub name: String,
    /// The one line of work it is made for.
    #[serde(default)]
    pub task: String,
    /// The AI it runs on, by name: `claude`, `codex`, …
    pub cli: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Effort>,
}

/// One team member a lead offers (`crew team propose`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMember {
    pub name: String,
    /// What it does, in one line.
    #[serde(default)]
    pub role: String,
    /// The AI it runs on, by name: `claude`, `codex`, …
    pub cli: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Effort>,
}

/// A team member made.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMade {
    pub id: String,
    pub name: String,
}

/// A team member the user picked that could not be made, and why.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamFailed {
    pub name: String,
    pub why: String,
}

/// What a clone takes from its original besides the settings (command, model,
/// role, title, face and the rest). A field left out is what a clone took
/// before there was a choice: all of it but the chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloneParts {
    #[serde(default = "yes")]
    pub avatar: bool,
    #[serde(default = "yes")]
    pub routines: bool,
    #[serde(default = "yes")]
    pub memory: bool,
    /// The 👍 and 👎 marks and the lines drawn from them, as they stand.
    #[serde(default = "yes")]
    pub feedback: bool,
    /// The conversation so far. The clone's chat shows it, and its first CLI
    /// session reads it once, on a session of its own.
    #[serde(default)]
    pub chat: bool,
}

fn yes() -> bool {
    true
}

impl Default for CloneParts {
    fn default() -> Self {
        Self {
            avatar: true,
            routines: true,
            memory: true,
            feedback: true,
            chat: false,
        }
    }
}

/// A note a teammate passed on with `crew tell --fyi`. Read it; it wants no answer.
pub fn fyi_envelope(from: &str, text: &str) -> String {
    format!("[crew fyi from:{}]\n{text}", from.trim())
}

/// A full report fits. The 800 it was cut a teammate's report off after its
/// progress lines and table, before what it was blocked on.
pub const HANDOFF_CLIP: usize = 4000;

/// A reply opens with progress lines and ends with what is left, so a long one
/// keeps its start and, mostly, its end.
pub fn clip_middle(s: &str, n: usize) -> String {
    let total = s.chars().count();
    if total <= n {
        return s.to_string();
    }
    let head = n * 2 / 5;
    let tail = n - head;
    let start: String = s.chars().take(head).collect();
    let end: String = s.chars().skip(total - tail).collect();
    format!("{start}\n…\n{end}")
}

/// Stick `extra` after the first `[crew …]` marker line so origin parsing
/// still sees the envelope first. Bare prompts get `extra` prepended.
pub fn attach_after_marker(prompt: &str, extra: &str) -> String {
    if extra.is_empty() {
        return prompt.to_string();
    }
    // A prompt that is itself a handoff has no sender line to keep on top.
    if prompt.starts_with("[crew ")
        && !prompt.starts_with("[crew handoff")
        && !prompt.starts_with("[crew progress")
    {
        if let Some((first, rest)) = prompt.split_once('\n') {
            return format!("{first}\n{extra}{rest}");
        }
        return format!("{prompt}\n{extra}");
    }
    format!("{extra}{prompt}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_account_view_rides_on_its_card_and_a_plain_card_has_none() {
        let mut card: ChoiceCard =
            serde_json::from_value(serde_json::json!({"id": "c", "questions": [], "state": "pending"})).unwrap();
        let plain = serde_json::to_value(&card).unwrap();
        assert!(plain.get("account").is_none());
        card.account = Some(AccountAsk {
            site: "github.com".into(),
            tool: "git".into(),
            command: Some("git push origin main".into()),
            accounts: vec![AccountChoice {
                user: "ada-lee".into(),
                about: Some("personal".into()),
                pass_name: "GITHUB_PW".into(),
                used_at: Some(5),
            }],
            offer_new: false,
            until: Some(9),
        });
        let v = serde_json::to_value(&card).unwrap();
        assert_eq!(v["account"]["site"], "github.com");
        assert_eq!(v["account"]["accounts"][0]["used_at"], 5);
        assert_eq!(v["account"]["until"], 9);
        assert!(v["account"].get("offer_new").is_none());
        let back: ChoiceCard = serde_json::from_value(v).unwrap();
        assert_eq!(back.account, card.account);
    }


    #[test]
    fn a_card_from_before_pictures_still_reads_and_one_with_them_round_trips() {
        let old = r#"{"id":"c1","questions":[{"question":"Q","options":[{"id":"A","label":"a"},{"id":"B","label":"b"}]}],"state":"answered"}"#;
        let card: ChoiceCard = serde_json::from_str(old).unwrap();
        assert!(card.questions[0].images.is_empty());
        assert!(card.questions[0].options[0].image.is_none());
        // Nothing new is written for a card without pictures.
        assert!(!serde_json::to_string(&card).unwrap().contains("image"));

        let mut card = card;
        card.questions[0].images.push(ChoiceImage { path: "/h/uploads/asks/1/1.png".into(), w: Some(640), h: Some(480), ..ChoiceImage::default() });
        card.questions[0].options[1].image = Some(ChoiceImage { url: Some("https://x.example/a.png".into()), error: Some("HTTP 404".into()), ..ChoiceImage::default() });
        let back: ChoiceCard = serde_json::from_str(&serde_json::to_string(&card).unwrap()).unwrap();
        assert_eq!(back, card);

        let req: Request = serde_json::from_str(r#"{"type":"ask","agent":"a","question":"Q","options":["A","B"]}"#).unwrap();
        assert!(matches!(req, Request::Ask { images, .. } if images.is_empty()));
    }

    #[test]
    fn a_field_from_before_kinds_reads_as_text_and_a_typed_one_round_trips() {
        let old = r#"{"id":"c1","questions":[{"question":"Q","options":[],"fields":[{"id":"i1","label":"아이디","value":"me"},{"id":"i2","label":"비밀번호","secret":true}]}],"state":"pending"}"#;
        let card: ChoiceCard = serde_json::from_str(old).unwrap();
        assert!(card.questions[0].fields.iter().all(|f| f.spec.is_plain()));
        // Nothing new is written for a card from before kinds.
        let back: serde_json::Value = serde_json::to_value(&card).unwrap();
        assert_eq!(back, serde_json::from_str::<serde_json::Value>(old).unwrap());

        let field = ChoiceField {
            id: "i1".into(),
            label: "인원".into(),
            value: String::new(),
            secret: false,
            spec: InputSpec {
                kind: FieldKind::Number,
                min: Some("1".into()),
                max: Some("10".into()),
                step: Some(1.0),
                unit: Some("명".into()),
                ..InputSpec::default()
            },
        };
        assert_eq!(
            serde_json::to_string(&field).unwrap(),
            r#"{"id":"i1","label":"인원","kind":"number","min":"1","max":"10","step":1.0,"unit":"명"}"#
        );
        let typed = r#"{"id":"i1","label":"인원","kind":"number","min":"1","max":"10","step":1,"unit":"명"}"#;
        assert_eq!(serde_json::from_str::<ChoiceField>(typed).unwrap(), field);

        let every = ChoiceField {
            spec: InputSpec {
                kind: FieldKind::Slider,
                default_value: Some("3".into()),
                left: Some("적게".into()),
                right: Some("많이".into()),
                ticks: true,
                accept: Some(".pdf".into()),
                many: true,
                groups: true,
                items: vec!["A".into(), "B".into()],
                ..field.spec.clone()
            },
            ..field.clone()
        };
        let line = serde_json::to_string(&every).unwrap();
        for key in [r#""default":"3""#, r#""left":"적게""#, r#""right":"많이""#, r#""ticks":true"#,
            r#""accept":".pdf""#, r#""many":true"#, r#""groups":true"#, r#""items":["A","B"]"#] {
            assert!(line.contains(key), "{key} in {line}");
        }
        assert_eq!(serde_json::from_str::<ChoiceField>(&line).unwrap(), every);

        for kind in FieldKind::ALL {
            let json = serde_json::to_string(&kind).unwrap();
            assert_eq!(json, format!("\"{}\"", kind.name()));
            assert_eq!(serde_json::from_str::<FieldKind>(&json).unwrap(), kind);
        }
        // A kind from a newer Crew reads as text.
        let later = r#"{"id":"i1","label":"색","kind":"color"}"#;
        assert_eq!(serde_json::from_str::<ChoiceField>(later).unwrap().spec.kind, FieldKind::Text);
    }

    #[test]
    fn an_ask_carries_its_input_kinds_beside_the_inputs() {
        let req = Request::Ask {
            agent: "alpha".into(),
            question: "언제?".into(),
            options: Vec::new(),
            inputs: vec!["이름".into(), "날짜".into()],
            input_specs: vec![InputSpec::default(), InputSpec { kind: FieldKind::Date, ..InputSpec::default() }],
            hint: None,
            multi: false,
            more: Vec::new(),
            images: Vec::new(),
            recommended: Vec::new(),
            title: None,
            about: None,
            optional: false,
            option_fields: Vec::new(),
        };
        let line = req.to_line().unwrap();
        assert!(line.contains(r#""input_specs":[{},{"kind":"date"}]"#), "{line}");
        match serde_json::from_str::<Request>(&line).unwrap() {
            Request::Ask { inputs, input_specs, .. } => {
                assert_eq!(inputs, vec!["이름", "날짜"]);
                assert_eq!(input_specs[1].kind, FieldKind::Date);
            }
            other => panic!("unexpected {other:?}"),
        }
        // An older CLI sends no specs: every input is text.
        let old = r#"{"type":"ask","agent":"alpha","question":"Q","options":[],"inputs":["이름"]}"#;
        match serde_json::from_str::<Request>(old).unwrap() {
            Request::Ask { input_specs, .. } => assert!(input_specs.is_empty()),
            other => panic!("unexpected {other:?}"),
        }
        let more = AskQuestion { question: "Q".into(), inputs: vec!["x".into()], ..AskQuestion::default() };
        assert!(!serde_json::to_string(&more).unwrap().contains("input_specs"));
    }

    use super::*;

    /// A loaded chat holds every row, and few rows carry a card. The cards
    /// sit behind a pointer, so a row without one pays 8 bytes for each, not
    /// the card's size: 152 bytes a row here, where inline they made 1016.
    #[test]
    fn a_chat_message_stays_small() {
        use std::mem::size_of;
        eprintln!(
            "ChatMessage {} B; ChoiceCard {} B, SecretCard {} B, SecretEvent {} B",
            size_of::<ChatMessage>(),
            size_of::<ChoiceCard>(),
            size_of::<SecretCard>(),
            size_of::<SecretEvent>(),
        );
        assert!(size_of::<ChatMessage>() <= 160, "{} B", size_of::<ChatMessage>());
    }

    /// Rows of every kind that carries a card, a secret or an approval, and
    /// plain ones, each beside its line as it was written before the cards
    /// were boxed. A row's line on disk and on the wire stays the same.
    #[test]
    fn a_boxed_card_row_is_the_same_line_on_disk_and_on_the_wire() {
        let full_card: ChoiceCard = serde_json::from_value(serde_json::json!({
            "id": "c1",
            "questions": [{
                "question": "어느 쪽?",
                "header": "방향",
                "hint": "하나만",
                "options": [
                    {"id": "A", "label": "왼쪽", "description": "짧은 길", "recommended": true,
                     "image": {"path": "/h/uploads/asks/1/a.png", "w": 640, "h": 480},
                     "fields": [{"key": "비용", "value": "낮음"}]},
                    {"id": "B", "label": "오른쪽",
                     "image": {"url": "https://x.example/b.png", "error": "HTTP 404"}}
                ],
                "fields": [
                    {"id": "i1", "label": "인원", "value": "3", "kind": "number", "min": "1", "max": "10", "step": 1.0, "unit": "명"},
                    {"id": "i2", "label": "비밀번호", "secret": true}
                ],
                "multi": true,
                "selected": ["A"],
                "other": "둘 다",
                "images": [{"path": "/h/uploads/asks/1/q.png"}],
                "answer_images": [{"path": "/h/uploads/asks/1/r.pdf", "file": true, "name": "r.pdf", "size": 1234}],
                "optional": true,
                "when": [{"q": 0, "any": ["A"]}]
            }],
            "state": "answered",
            "closed_by_bot": {"reason": "다른 길로"},
            "title": "길 고르기",
            "about": "배경",
            "delivery": "held",
            "held_until": 1700000005000u64,
            "hold_ms": 5000,
            "answer_row": "r9",
            "snoozed_until": 1700000600000u64,
            "resurfaced": true,
            "handed_to": "bot-b",
            "handed_note": "네가 골라 줘",
            "answered_by": "bot-b",
            "declined": {"by": "bot-c", "reason": "모름"},
            "crew_only": true,
            "closed_by_user": true,
            "close_row": "r10",
            "account": {
                "site": "github.com", "tool": "git", "command": "git push origin main",
                "accounts": [{"user": "ada", "about": "personal", "pass_name": "GITHUB_PW", "used_at": 5}],
                "offer_new": true, "until": 9
            }
        }))
        .unwrap();
        let bare_card: ChoiceCard = serde_json::from_value(serde_json::json!({"id": "c0", "questions": []})).unwrap();
        let full_secret: SecretCard = serde_json::from_value(serde_json::json!({
            "id": "s1",
            "fields": [{"name": "GITHUB_PW", "about": "GitHub 비밀번호", "domains": ["github.com"]}],
            "user": "GITHUB_USER",
            "login": true,
            "scope": "group",
            "group": "g1",
            "storage": "saved",
            "keychain": true,
            "state": "saved",
            "short": ["PIN"],
            "close_row": "r11"
        }))
        .unwrap();
        let bare_secret: SecretCard =
            serde_json::from_value(serde_json::json!({"id": "s0", "fields": [], "scope": "bot"})).unwrap();
        let full_event: SecretEvent = serde_json::from_value(serde_json::json!({
            "kind": "used",
            "names": ["GITHUB_PW"],
            "site": "github.com",
            "user": "ada",
            "scope": "bot/b1",
            "keychain": true,
            "at": 1700000000123u64,
            "detail": "git github.com",
            "masked": 2,
            "reason": "needs_2fa",
            "reason_text": "코드가 필요해요",
            "uses": [{"at": 1700000000100u64, "how": "git", "target": "git push github.com",
                      "command": "git push https://{{GITHUB_PW}}@github.com", "state": "ok", "note": "HTTP 200", "masked": 1}]
        }))
        .unwrap();
        let bare_event: SecretEvent =
            serde_json::from_value(serde_json::json!({"kind": "deleted", "at": 1700000000000u64})).unwrap();

        let row = |id: &str, role: Role, text: &str| ChatMessage {
            id: id.into(),
            role,
            from: if role == Role::User { "user".into() } else { "bot-a".into() },
            text: text.into(),
            ts: 1_700_000_000_000,
            queued: false,
            peer: None,
            kind: None,
            approval: None,
            choice: None,
            secret: None,
            secret_event: None,
            mention: false,
            answer: false,
            sub: None,
            skills: Default::default(),
        };
        let rows = vec![
            row("r1", Role::User, "안녕"),
            ChatMessage { peer: Some("bot-b".into()), kind: Some(MessageKind::Tool), ..row("r2", Role::Assistant, "{\"command\":\"ls\"}") },
            ChatMessage { queued: true, mention: true, answer: true, kind: Some(MessageKind::Sent), ..row("r3", Role::User, "@b 봐 줘") },
            ChatMessage { approval: Some(ApprovalState::Pending), ..row("r4", Role::System, "rm -rf build?") },
            ChatMessage { approval: Some(ApprovalState::Allowed), ..row("r5", Role::System, "git push?") },
            ChatMessage { approval: Some(ApprovalState::Denied), ..row("r6", Role::System, "curl?") },
            ChatMessage { choice: Some(Box::new(full_card)), ..row("r7", Role::Assistant, "") },
            ChatMessage { choice: Some(Box::new(bare_card.clone())), ..row("r8", Role::Assistant, "어느 쪽?") },
            ChatMessage { secret: Some(Box::new(full_secret)), ..row("r9", Role::System, "") },
            ChatMessage { secret: Some(Box::new(bare_secret.clone())), ..row("r10", Role::System, "") },
            ChatMessage { secret_event: Some(Box::new(full_event)), ..row("r11", Role::System, "") },
            ChatMessage { secret_event: Some(Box::new(bare_event.clone())), ..row("r12", Role::System, "") },
            ChatMessage {
                approval: Some(ApprovalState::Pending),
                choice: Some(Box::new(bare_card)),
                secret: Some(Box::new(bare_secret)),
                secret_event: Some(Box::new(bare_event)),
                ..row("r13", Role::System, "모두")
            },
        ];
        let golden = [
            r#"{"id":"r1","role":"user","from":"user","text":"안녕","ts":1700000000000}"#,
            r#"{"id":"r2","role":"assistant","from":"bot-a","text":"{\"command\":\"ls\"}","ts":1700000000000,"peer":"bot-b","kind":"tool"}"#,
            r#"{"id":"r3","role":"user","from":"user","text":"@b 봐 줘","ts":1700000000000,"queued":true,"kind":"sent","mention":true,"answer":true}"#,
            r#"{"id":"r4","role":"system","from":"bot-a","text":"rm -rf build?","ts":1700000000000,"approval":"pending"}"#,
            r#"{"id":"r5","role":"system","from":"bot-a","text":"git push?","ts":1700000000000,"approval":"allowed"}"#,
            r#"{"id":"r6","role":"system","from":"bot-a","text":"curl?","ts":1700000000000,"approval":"denied"}"#,
            r#"{"id":"r7","role":"assistant","from":"bot-a","text":"","ts":1700000000000,"choice":{"id":"c1","questions":[{"question":"어느 쪽?","header":"방향","hint":"하나만","options":[{"id":"A","label":"왼쪽","description":"짧은 길","image":{"path":"/h/uploads/asks/1/a.png","w":640,"h":480},"recommended":true,"fields":[{"key":"비용","value":"낮음"}]},{"id":"B","label":"오른쪽","image":{"url":"https://x.example/b.png","error":"HTTP 404"}}],"fields":[{"id":"i1","label":"인원","value":"3","kind":"number","min":"1","max":"10","step":1.0,"unit":"명"},{"id":"i2","label":"비밀번호","secret":true}],"multi":true,"selected":["A"],"other":"둘 다","images":[{"path":"/h/uploads/asks/1/q.png"}],"answer_images":[{"path":"/h/uploads/asks/1/r.pdf","file":true,"name":"r.pdf","size":1234}],"optional":true,"when":[{"q":0,"any":["A"]}]}],"state":"answered","closed_by_bot":{"reason":"다른 길로"},"title":"길 고르기","about":"배경","delivery":"held","held_until":1700000005000,"hold_ms":5000,"answer_row":"r9","snoozed_until":1700000600000,"resurfaced":true,"handed_to":"bot-b","handed_note":"네가 골라 줘","answered_by":"bot-b","declined":{"by":"bot-c","reason":"모름"},"crew_only":true,"closed_by_user":true,"close_row":"r10","account":{"site":"github.com","tool":"git","command":"git push origin main","accounts":[{"user":"ada","about":"personal","pass_name":"GITHUB_PW","used_at":5}],"offer_new":true,"until":9}}}"#,
            r#"{"id":"r8","role":"assistant","from":"bot-a","text":"어느 쪽?","ts":1700000000000,"choice":{"id":"c0","questions":[],"state":"pending"}}"#,
            r#"{"id":"r9","role":"system","from":"bot-a","text":"","ts":1700000000000,"secret":{"id":"s1","fields":[{"name":"GITHUB_PW","about":"GitHub 비밀번호","domains":["github.com"]}],"user":"GITHUB_USER","login":true,"scope":"group","group":"g1","storage":"saved","keychain":true,"state":"saved","short":["PIN"],"close_row":"r11"}}"#,
            r#"{"id":"r10","role":"system","from":"bot-a","text":"","ts":1700000000000,"secret":{"id":"s0","fields":[],"scope":"bot","storage":"","keychain":false,"state":"pending"}}"#,
            r#"{"id":"r11","role":"system","from":"bot-a","text":"","ts":1700000000000,"secret_event":{"kind":"used","names":["GITHUB_PW"],"site":"github.com","user":"ada","scope":"bot/b1","keychain":true,"at":1700000000123,"detail":"git github.com","masked":2,"reason":"needs_2fa","reason_text":"코드가 필요해요","uses":[{"at":1700000000100,"how":"git","target":"git push github.com","command":"git push https://{{GITHUB_PW}}@github.com","state":"ok","note":"HTTP 200","masked":1}]}}"#,
            r#"{"id":"r12","role":"system","from":"bot-a","text":"","ts":1700000000000,"secret_event":{"kind":"deleted","names":[],"keychain":false,"at":1700000000000}}"#,
            r#"{"id":"r13","role":"system","from":"bot-a","text":"모두","ts":1700000000000,"approval":"pending","choice":{"id":"c0","questions":[],"state":"pending"},"secret":{"id":"s0","fields":[],"scope":"bot","storage":"","keychain":false,"state":"pending"},"secret_event":{"kind":"deleted","names":[],"keychain":false,"at":1700000000000}}"#,
        ];
        assert_eq!(rows.len(), golden.len());
        for (row, line) in rows.iter().zip(golden) {
            // A line of its file: as written, and as read back and written again.
            assert_eq!(serde_json::to_string(row).unwrap(), line);
            let back: ChatMessage = serde_json::from_str(line).unwrap();
            assert_eq!(serde_json::to_string(&back).unwrap(), line);
            // A save that masks secrets goes through a JSON value.
            assert_eq!(serde_json::to_value(row).unwrap(), serde_json::from_str::<serde_json::Value>(line).unwrap());
        }
        // On the wire: a page of them, and one alone.
        let page = Event::MessagesPage {
            agent: "a".into(),
            messages: rows.clone(),
            start: 0,
            total: rows.len(),
            rev: "v".into(),
            unchanged: false,
            waiting: vec![],
            cut: 0,
        };
        assert_eq!(
            serde_json::to_string(&page).unwrap(),
            format!(
                r#"{{"type":"messages_page","agent":"a","messages":[{}],"start":0,"total":13,"rev":"v","unchanged":false}}"#,
                golden.join(",")
            )
        );
        let one = Event::Message { agent: "a".into(), message: rows[6].clone() };
        assert_eq!(
            serde_json::to_string(&one).unwrap(),
            format!(r#"{{"type":"message","agent":"a","message":{}}}"#, golden[6])
        );
    }

    #[test]
    fn status_labels_follow_the_language() {
        assert_eq!(AgentStatus::Working.label("en"), "working");
        assert_eq!(AgentStatus::Idle.label("en"), "idle");
        assert_eq!(AgentStatus::Blocked.label("en"), "blocked");
        assert_eq!(AgentStatus::Exited.label("en"), "exited");
        assert_eq!(AgentStatus::Working.label("ko"), "작업 중");
        assert_eq!(AgentStatus::Exited.label("ko"), "종료됨");
        // Anything that is not English stays Korean, the daemon's default.
        assert_eq!(AgentStatus::Idle.label(""), "대기");
    }

    #[test]
    fn a_long_reply_keeps_its_start_and_end() {
        assert_eq!(clip_middle("짧은 답", 10), "짧은 답");
        let report = format!("{}{}{}", "가".repeat(10), "나".repeat(30), "다".repeat(10));
        let kept = format!(
            "{}\n…\n{}{}",
            "가".repeat(8),
            "나".repeat(2),
            "다".repeat(10)
        );
        assert_eq!(clip_middle(&report, 20), kept);
    }

    #[test]
    fn tell_envelope_format() {
        assert_eq!(envelope("alpha", "hello"), "[crew from:alpha]\nhello");
        assert_eq!(envelope("  ", "x"), "[crew from:user]\nx");
        assert_eq!(
            handoff_envelope("beta", "ok"),
            "[crew handoff from:beta]\nok"
        );
        assert_eq!(
            progress_envelope("beta", "working"),
            "[crew progress from:beta]\nworking"
        );
        // A prompt that is itself a progress report has no sender line to keep on top.
        assert_eq!(
            attach_after_marker("[crew progress from:alpha]\n보", "[crew handoff from:beta]\nok\n"),
            "[crew handoff from:beta]\nok\n[crew progress from:alpha]\n보"
        );
        assert_eq!(
            attach_after_marker("[crew from:user]\nhello", "[crew handoff from:beta]\nok\n"),
            "[crew from:user]\n[crew handoff from:beta]\nok\nhello"
        );
        assert_eq!(
            attach_after_marker("hello", "[crew handoff from:beta]\nok\n"),
            "[crew handoff from:beta]\nok\nhello"
        );
        assert_eq!(
            attach_after_marker(
                "[crew handoff from:alpha]\n보",
                "[crew handoff from:beta]\nok\n"
            ),
            "[crew handoff from:beta]\nok\n[crew handoff from:alpha]\n보"
        );
    }

    #[test]
    fn tell_request_roundtrip() {
        let req = Request::Tell {
            from: "alpha".into(),
            to: "beta".into(),
            text: "hi".into(),
            now: false,
            fyi: false,
            summary: None,
        };
        let line = req.to_line().unwrap();
        assert!(line.contains("\"type\":\"tell\""));
        let back: Request = serde_json::from_str(&line).unwrap();
        match back {
            Request::Tell { from, to, text, .. } => {
                assert_eq!(
                    (from, to, text),
                    ("alpha".into(), "beta".into(), "hi".into())
                );
            }
            other => panic!("unexpected {other:?}"),
        }
        let old = r#"{"type":"tell","from":"alpha","to":"beta","text":"hi"}"#;
        let back: Request = serde_json::from_str(old).unwrap();
        match back {
            Request::Tell { to, .. } => assert_eq!(to, "beta"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn system_envelope_format() {
        assert_eq!(
            system_envelope("Teammates: alpha — Alpha"),
            "[crew system]\nTeammates: alpha — Alpha"
        );
    }

    #[test]
    fn routine_envelope_format() {
        assert_eq!(
            routine_envelope("ping", "hello"),
            "[crew routine:ping]\nhello"
        );
    }

    #[test]
    fn ask_request_roundtrip() {
        let req = Request::Ask {
            agent: "alpha".into(),
            question: "어느 쪽을 고를래?".into(),
            options: vec!["A".into(), "B".into(), "C".into()],
            inputs: Vec::new(),
            input_specs: Vec::new(),
            hint: None,
            multi: false,
            more: Vec::new(),
            images: Vec::new(),
            recommended: Vec::new(),
            title: None,
            about: None,
            optional: false,
            option_fields: Vec::new(),
        };
        let line = req.to_line().unwrap();
        assert!(line.contains("\"type\":\"ask\""));
        assert!(!line.contains("more"), "one question sends what an older daemon reads");
        let back: Request = serde_json::from_str(&line).unwrap();
        match back {
            Request::Ask {
                agent,
                question,
                options,
                inputs,
                hint,
                multi,
                more,
                ..
            } => {
                assert!(!multi);
                assert!(more.is_empty());
                assert_eq!(agent, "alpha");
                assert_eq!(question, "어느 쪽을 고를래?");
                assert_eq!(options, vec!["A", "B", "C"]);
                assert!(inputs.is_empty());
                assert!(hint.is_none());
            }
            other => panic!("unexpected {other:?}"),
        }
        let old = r#"{"type":"ask","agent":"alpha","question":"Q","options":["A","B"]}"#;
        let back: Request = serde_json::from_str(old).unwrap();
        match back {
            Request::Ask {
                inputs, hint, more, ..
            } => {
                assert!(inputs.is_empty());
                assert!(hint.is_none());
                assert!(more.is_empty());
            }
            other => panic!("unexpected {other:?}"),
        }
        let req = Request::Ask {
            agent: "alpha".into(),
            question: "로그인".into(),
            options: Vec::new(),
            inputs: vec!["아이디".into(), "비밀번호".into()],
            input_specs: Vec::new(),
            hint: Some("이 계정으로 로그인해주세요.".into()),
            multi: false,
            more: vec![AskQuestion {
                question: "어느 서버?".into(),
                options: vec!["dev".into(), "prod".into()],
                multi: true,
                ..AskQuestion::default()
            }],
            images: Vec::new(),
            recommended: Vec::new(),
            title: None,
            about: None,
            optional: false,
            option_fields: Vec::new(),
        };
        let line = req.to_line().unwrap();
        let back: Request = serde_json::from_str(&line).unwrap();
        match back {
            Request::Ask {
                inputs, hint, more, ..
            } => {
                assert_eq!(inputs, vec!["아이디", "비밀번호"]);
                assert_eq!(hint.as_deref(), Some("이 계정으로 로그인해주세요."));
                assert_eq!(more.len(), 1);
                assert_eq!(more[0].question, "어느 서버?");
                assert_eq!(more[0].options, vec!["dev", "prod"]);
                assert!(more[0].multi);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn a_title_and_about_ride_on_the_ask_and_the_card() {
        let req = Request::Ask {
            agent: "a".into(),
            question: "Q".into(),
            options: vec!["A".into(), "B".into()],
            inputs: Vec::new(),
            input_specs: Vec::new(),
            hint: None,
            multi: false,
            more: Vec::new(),
            images: Vec::new(),
            recommended: Vec::new(),
            title: Some("AI 한도 소진 표시 정하기".into()),
            about: Some("지금은 아무 표시가 없어요.".into()),
            optional: false,
            option_fields: Vec::new(),
        };
        let line = req.to_line().unwrap();
        match serde_json::from_str::<Request>(&line).unwrap() {
            Request::Ask { title, about, .. } => {
                assert_eq!(title.as_deref(), Some("AI 한도 소진 표시 정하기"));
                assert_eq!(about.as_deref(), Some("지금은 아무 표시가 없어요."));
            }
            other => panic!("unexpected {other:?}"),
        }
        // An older CLI sends neither, and an untitled ask writes neither.
        match serde_json::from_str::<Request>(r#"{"type":"ask","agent":"a","question":"Q","options":["A","B"]}"#).unwrap() {
            Request::Ask { title, about, .. } => assert_eq!((title, about), (None, None)),
            other => panic!("unexpected {other:?}"),
        }

        let old = r#"{"id":"c1","questions":[{"question":"Q","options":[]}],"state":"pending"}"#;
        let card: ChoiceCard = serde_json::from_str(old).unwrap();
        assert_eq!((card.title.as_deref(), card.about.as_deref()), (None, None));
        let line = serde_json::to_string(&card).unwrap();
        assert!(!line.contains("title") && !line.contains("about"), "{line}");
        let mut card = card;
        card.title = Some("정하기".into());
        card.about = Some("배경".into());
        let back: ChoiceCard = serde_json::from_str(&serde_json::to_string(&card).unwrap()).unwrap();
        assert_eq!(back, card);
    }

    #[test]
    fn what_may_stay_empty_is_marked_and_an_older_ask_is_all_required() {
        let old = r#"{"type":"ask","agent":"a","question":"Q","options":[],"inputs":["메모"],"more":[{"question":"R","options":["A","B"]}]}"#;
        match serde_json::from_str::<Request>(old).unwrap() {
            Request::Ask { optional, more, .. } => assert!(!optional && !more[0].optional),
            other => panic!("unexpected {other:?}"),
        }
        let more = AskQuestion {
            question: "R".into(),
            inputs: vec!["메모".into()],
            input_specs: vec![InputSpec { optional: true, ..InputSpec::default() }],
            optional: true,
            ..AskQuestion::default()
        };
        let line = serde_json::to_string(&more).unwrap();
        assert!(line.contains(r#""input_specs":[{"optional":true}]"#), "{line}");
        assert_eq!(serde_json::from_str::<AskQuestion>(&line).unwrap(), more);
        let field: ChoiceField = serde_json::from_str(r#"{"id":"i1","label":"메모","optional":true}"#).unwrap();
        assert!(field.spec.optional);
        assert!(!serde_json::to_string(&AskQuestion::default()).unwrap().contains("optional"));
    }

    #[test]
    fn option_fields_ride_on_the_ask_and_the_card_and_older_ones_have_none() {
        let old = r#"{"id":"c1","questions":[{"question":"Q","options":[{"id":"A","label":"a"},{"id":"B","label":"b"}]}],"state":"pending"}"#;
        let card: ChoiceCard = serde_json::from_str(old).unwrap();
        assert!(card.questions[0].options[0].fields.is_empty());
        assert!(!serde_json::to_string(&card).unwrap().contains("fields"));
        let mut card = card;
        card.questions[0].options[1].fields.push(OptionField { key: "비용".into(), value: "하루".into() });
        let line = serde_json::to_string(&card).unwrap();
        assert!(line.contains(r#""fields":[{"key":"비용","value":"하루"}]"#), "{line}");
        assert_eq!(serde_json::from_str::<ChoiceCard>(&line).unwrap(), card);

        let more = AskQuestion {
            question: "Q".into(),
            options: vec!["a".into(), "b".into()],
            option_fields: vec![AskOptionField { option: 1, key: "비용".into(), value: "하루".into() }],
            ..AskQuestion::default()
        };
        let line = serde_json::to_string(&more).unwrap();
        assert!(line.contains(r#""option_fields":[{"option":1,"key":"비용","value":"하루"}]"#), "{line}");
        assert_eq!(serde_json::from_str::<AskQuestion>(&line).unwrap(), more);
        match serde_json::from_str::<Request>(r#"{"type":"ask","agent":"a","question":"Q","options":["A","B"]}"#).unwrap() {
            Request::Ask { option_fields, .. } => assert!(option_fields.is_empty()),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn a_follow_up_carries_its_conditions_and_an_older_question_has_none() {
        let old = r#"{"id":"c1","questions":[{"question":"Q","options":[{"id":"A","label":"a"},{"id":"B","label":"b"}]}],"state":"pending"}"#;
        let card: ChoiceCard = serde_json::from_str(old).unwrap();
        assert!(card.questions[0].when.is_empty());
        assert!(!serde_json::to_string(&card).unwrap().contains("when"));
        let mut card = card;
        card.questions.push(ChoiceQuestion {
            question: "R".into(),
            when: vec![Condition { q: 0, any: vec!["a".into(), "b".into()] }],
            ..card.questions[0].clone()
        });
        let line = serde_json::to_string(&card).unwrap();
        assert!(line.contains(r#""when":[{"q":0,"any":["a","b"]}]"#), "{line}");
        assert_eq!(serde_json::from_str::<ChoiceCard>(&line).unwrap(), card);

        let more = AskQuestion {
            question: "R".into(),
            options: vec!["x".into(), "y".into()],
            when: vec![Condition { q: 0, any: vec!["a".into()] }],
            ..AskQuestion::default()
        };
        let line = serde_json::to_string(&more).unwrap();
        assert!(line.contains(r#""when":[{"q":0,"any":["a"]}]"#), "{line}");
        assert_eq!(serde_json::from_str::<AskQuestion>(&line).unwrap(), more);
    }

    #[test]
    fn a_card_the_bot_closed_carries_why_and_an_older_card_reads_as_before() {
        let old = r#"{"id":"c1","questions":[{"question":"Q","options":[],"fields":[]}],"state":"closed"}"#;
        let card: ChoiceCard = serde_json::from_str(old).unwrap();
        assert!(card.closed_by_bot.is_none());
        // A card the user closed gets nothing new written.
        assert!(!serde_json::to_string(&card).unwrap().contains("closed_by_bot"));

        let mut card = card;
        card.closed_by_bot = Some(BotClosed { reason: "구현이 답을 줘서".into() });
        let back: ChoiceCard = serde_json::from_str(&serde_json::to_string(&card).unwrap()).unwrap();
        assert_eq!(back.closed_by_bot.unwrap().reason, "구현이 답을 줘서");

        let req = Request::AskClose { agent: "a".into(), id: None, last: true, reason: "해결".into() };
        let line = req.to_line().unwrap();
        assert!(!line.contains("\"id\""), "{line}");
        match serde_json::from_str::<Request>(&line).unwrap() {
            Request::AskClose { id, last, reason, .. } => {
                assert_eq!((id, last, reason.as_str()), (None, true, "해결"));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn answer_choice_values_roundtrip() {
        let req = Request::AnswerChoice {
            agent: "alpha".into(),
            message_id: "1".into(),
            answers: Vec::new(),
            values: vec![vec!["id".into(), "pw".into()]],
            others: Vec::new(),
            closed: false,
            set_aside: false,
            note: String::new(),
            attachments: Vec::new(),
            attachment_names: Vec::new(),
            spawn: Vec::new(),
        };
        let line = req.to_line().unwrap();
        assert!(line.contains("\"values\""));
        let back: Request = serde_json::from_str(&line).unwrap();
        match back {
            Request::AnswerChoice {
                values, answers, ..
            } => {
                assert!(answers.is_empty());
                assert_eq!(values, vec![vec!["id", "pw"]]);
            }
            other => panic!("unexpected {other:?}"),
        }
        let old = r#"{"type":"answer_choice","agent":"alpha","message_id":"1"}"#;
        let back: Request = serde_json::from_str(old).unwrap();
        match back {
            Request::AnswerChoice { values, closed, spawn, .. } => {
                assert!(values.is_empty());
                assert!(!closed);
                assert!(spawn.is_empty());
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn chat_message_roundtrip() {
        let msg = ChatMessage {
            id: "1".into(),
            role: Role::User,
            from: "user".into(),
            text: "hello".into(),
            ts: 1,
            queued: false,
            peer: None,
            kind: None,
            approval: None,
            choice: None,
            secret: None,
            secret_event: None,
            mention: false,
            answer: false,
            sub: None,
            skills: Default::default(),
        };
        let line = serde_json::to_string(&msg).unwrap();
        assert!(line.contains("\"role\":\"user\""));
        // Left off when unset, so a daemon from before it reads the line as it was.
        assert!(!line.contains("answer"), "{line}");
        let back: ChatMessage = serde_json::from_str(&line).unwrap();
        assert_eq!(back.text, "hello");
        assert_eq!(back.role, Role::User);
    }

    #[test]
    fn messages_request_roundtrip() {
        let req = Request::Messages {
            agent: "alpha".into(),
        };
        let line = req.to_line().unwrap();
        assert!(line.contains("\"type\":\"messages\""));
        let back: Request = serde_json::from_str(&line).unwrap();
        match back {
            Request::Messages { agent } => assert_eq!(agent, "alpha"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn set_agent_avatar_roundtrip() {
        let req = Request::SetAgent {
            id: "grok".into(),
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
            avatar: Some("/tmp/a.png".into()),
            unset_avatar: false,
            shape: Some(crate::config::AvatarShape::Circle),
            color: Some("#ff6a00".into()),
            name: Some("그록봇 테스터".into()),
            cwd: Some("~/proj".into()),
            unset_cwd: false,
        };
        let line = req.to_line().unwrap();
        assert!(line.contains("\"avatar\":\"/tmp/a.png\""));
        assert!(line.contains("\"shape\":\"circle\""));
        assert!(line.contains("\"color\":\"#ff6a00\""));
        assert!(line.contains("\"cwd\":\"~/proj\""));
        let back: Request = serde_json::from_str(&line).unwrap();
        match back {
            Request::SetAgent {
                id,
                avatar,
                unset_avatar,
                shape,
                color,
                name,
                cwd,
                unset_cwd,
                ..
            } => {
                assert_eq!(id, "grok");
                assert_eq!(avatar.as_deref(), Some("/tmp/a.png"));
                assert!(!unset_avatar);
                assert_eq!(shape, Some(crate::config::AvatarShape::Circle));
                assert_eq!(color.as_deref(), Some("#ff6a00"));
                assert_eq!(name.as_deref(), Some("그록봇 테스터"));
                assert_eq!(cwd.as_deref(), Some("~/proj"));
                assert!(!unset_cwd);
            }
            other => panic!("unexpected {other:?}"),
        }
        let old = r#"{"type":"set_agent","id":"grok"}"#;
        let back: Request = serde_json::from_str(old).unwrap();
        match back {
            Request::SetAgent {
                unset_avatar,
                avatar,
                shape,
                color,
                cwd,
                unset_cwd,
                ..
            } => {
                assert!(avatar.is_none());
                assert!(!unset_avatar);
                assert!(shape.is_none());
                assert!(color.is_none());
                assert!(cwd.is_none());
                assert!(!unset_cwd);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn unknown_shape_is_still_rejected_on_set_agent() {
        let bad = r#"{"type":"set_agent","id":"grok","shape":"not-a-shape"}"#;
        assert!(serde_json::from_str::<Request>(bad).is_err());
        let good = r#"{"type":"set_agent","id":"grok","shape":"rounded-square"}"#;
        match serde_json::from_str::<Request>(good).unwrap() {
            Request::SetAgent { shape, .. } => {
                assert_eq!(shape, Some(crate::config::AvatarShape::RoundedSquare));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn clone_agent_request_roundtrip() {
        let req = Request::CloneAgent {
            id: "grok".into(),
            name: Some("Twin".into()),
            parts: CloneParts {
                memory: false,
                chat: true,
                ..CloneParts::default()
            },
        };
        let line = req.to_line().unwrap();
        assert!(line.contains("\"type\":\"clone_agent\""));
        let back: Request = serde_json::from_str(&line).unwrap();
        match back {
            Request::CloneAgent { id, name, parts } => {
                assert_eq!(id, "grok");
                assert_eq!(name.as_deref(), Some("Twin"));
                assert!(!parts.memory && parts.chat && parts.avatar && parts.routines);
            }
            other => panic!("unexpected {other:?}"),
        }
        let back: Request = serde_json::from_str(r#"{"type":"clone_agent","id":"grok"}"#).unwrap();
        match back {
            Request::CloneAgent { id, name, parts } => {
                assert_eq!(id, "grok");
                assert!(name.is_none());
                assert_eq!(
                    parts,
                    CloneParts::default(),
                    "an old caller clones as before"
                );
            }
            other => panic!("unexpected {other:?}"),
        }
        let back: Request = serde_json::from_str(
            r#"{"type":"clone_agent","id":"grok","parts":{"routines":false}}"#,
        )
        .unwrap();
        match back {
            Request::CloneAgent { parts, .. } => {
                assert!(!parts.routines, "{parts:?}");
                assert!(
                    parts.avatar && parts.memory && !parts.chat,
                    "the rest stay as before"
                );
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}
