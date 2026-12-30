use clap::{ArgMatches, Args, CommandFactory, FromArgMatches, Parser, Subcommand};

mod account_pick;
mod ask_images;
mod avatar;
mod bookmarks;
#[cfg_attr(windows, path = "caller_windows.rs")]
mod caller;
mod choice;
mod cli_copies;
mod client;
mod codex_rollout;
mod config;
mod cron;
mod daemon;
mod desktop;
mod doctor;
mod escape_layer;
mod fallback;
mod held;
mod hidden_media;
mod file_locks;
mod files;
mod group_archive;
mod groups;
mod headless;
mod interrupt;
mod ko_particle;
mod mobile_password;
mod quarantine;
mod log;
mod login;
#[cfg(target_os = "macos")]
mod macos_escape;
mod scroll_phase;
mod memory;
mod link_state;
mod locate;
mod models;
mod nerd_font;
mod nl_routine;
mod notify;
mod owed_work;
mod paths;
mod perms;
mod pins;
mod retention;
mod archive_drops;
mod archive_index;
mod feedback;
mod protocol;
mod read_marks;
mod pty_agent;
mod remote;
mod routine_log;
mod rows;
mod search;
mod secret_login;
mod secret_tools;
mod secrets;
mod sweep;
mod site_icon;
mod skills;
mod storage;
mod suggest;
mod sys;
mod targeting;
mod templates;
mod web;
mod webpush;
mod webview_data;
mod web_dispatch;
mod tool_card;
mod transcript;
mod usage;
mod worktree;
mod worktree_reclaim;
#[cfg(debug_assertions)]
mod ui_dev;

use config::{
    empty_to_none, parse_hex_color, resolve_add_cmd, write_roster, AgentCli, AgentConfig,
    AvatarShape, Config, Effort, Routine,
};
use protocol::{AskImage, AskQuestion, Event, NewBot, Request, SubOffer, TeamMember};

#[derive(Parser)]
#[command(name = "crew", about = "Local multi-agent crew (desktop)", version)]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the background PTY / message-bus server
    Daemon,
    /// Stop the background daemon without touching agent config
    Stop,
    /// Open the desktop window
    App,
    /// Inject a line of text into an agent's PTY
    Send {
        agent: String,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        message: Vec<String>,
    },
    /// Send a marked 1:1 envelope to an agent
    Tell {
        /// Recipient agent id
        to: String,
        /// Sender id. Defaults to $CREW_AGENT_ID, else `user`
        #[arg(long)]
        from: Option<String>,
        /// Cut into their turn now instead of waiting for it to end. For an
        /// urgent word: stop, cancel, hold
        #[arg(long, conflicts_with = "fyi")]
        now: bool,
        /// A note they read with their next message. It starts no turn, and
        /// no answer comes back. For a rule or news that needs no reply
        #[arg(long)]
        fyi: bool,
        /// One line, about 40 characters, for what they are doing now. Put it
        /// before the message. Without it, Crew keeps the tell's first sentence
        #[arg(long)]
        summary: Option<String>,
        /// Message. Read from stdin when left out, so a heredoc works too
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        message: Vec<String>,
    },
    /// Show the user a text or code file beside this chat. `path:line` opens
    /// it at that line
    Show {
        /// File path, relative to the current folder or absolute; `:line` opens at a line
        path: String,
        /// Agent id. Defaults to $CREW_AGENT_ID.
        #[arg(long)]
        agent: Option<String>,
    },
    /// Say what this CLI can reach on the network. Run it when an MCP server on
    /// a private address (10.x, 172.16-31.x, 192.168.x) is refused and
    /// `crew reconnect` did not help, and tell the user what it says.
    Doctor,
    /// Start your own CLI again on the same session once this turn ends, so
    /// its tools (MCP) connect anew. Run it once when an MCP tool you should
    /// have is missing, then end your turn. What the CLI runs in the
    /// background (subagents, watches) stops with it.
    Reconnect {
        /// Agent id. Defaults to $CREW_AGENT_ID.
        #[arg(long)]
        agent: Option<String>,
    },
    /// Ask the human user to pick or type in this chat; print their answer.
    /// Repeat --question for more questions on one card: each --option,
    /// --input, --hint and --multi belongs to the --question before it.
    /// --image (a path or an http(s) URL) belongs to the --option right
    /// before it, or else to the --question; --recommended marks the --option
    /// right before it. --type and the options after it set the --input right
    /// before them. --field "key=value" adds a row to the --option right
    /// before it. --optional right after an --input lets it stay empty,
    /// anywhere else the --question. An --input beside --options may stay
    /// empty already; --required right after it makes it to be filled. --if "N=label[,label]" asks the
    /// --question only after question N got one of those picks. --title and
    /// --about are the card's own. When another bot's answer or a chat has
    /// settled the question, take the card back with
    /// `crew ask close [ID] --reason "..."`
    #[command(after_help = ASK_KINDS_HELP)]
    Ask {
        #[arg(short, long)]
        question: Vec<String>,
        #[arg(short, long = "option")]
        options: Vec<String>,
        #[arg(short = 'i', long = "input")]
        inputs: Vec<String>,
        /// What the --input right before it takes (kinds below)
        #[arg(long = "type", value_name = "KIND")]
        kinds: Vec<String>,
        /// Lowest value: a number, or a date (YYYY-MM-DD, or YYYY-MM-DDTHH:MM for datetime)
        #[arg(long, allow_negative_numbers = true)]
        min: Vec<String>,
        /// Highest value, like --min
        #[arg(long, allow_negative_numbers = true)]
        max: Vec<String>,
        /// Number and slider step; minutes for time and datetime
        #[arg(long, allow_negative_numbers = true)]
        step: Vec<String>,
        /// Unit shown after a number or slider value, e.g. 명
        #[arg(long)]
        unit: Vec<String>,
        /// Where the input starts, in its kind's format
        #[arg(long = "default", allow_negative_numbers = true)]
        defaults: Vec<String>,
        /// Slider label at the low end
        #[arg(long)]
        left: Vec<String>,
        /// Slider label at the high end
        #[arg(long)]
        right: Vec<String>,
        /// File types a file input takes, e.g. ".pdf,image/*"
        #[arg(long)]
        accept: Vec<String>,
        /// One thing to put in order (repeat for each)
        #[arg(long = "item")]
        items: Vec<String>,
        /// Show a mark at each slider step
        #[arg(
            long,
            num_args = 0,
            default_missing_value = "true",
            action = clap::ArgAction::Append
        )]
        ticks: Vec<bool>,
        /// Let a file or bot input take more than one
        #[arg(
            long,
            num_args = 0,
            default_missing_value = "true",
            action = clap::ArgAction::Append
        )]
        many: Vec<bool>,
        /// Let a bot input pick groups too
        #[arg(
            long,
            num_args = 0,
            default_missing_value = "true",
            action = clap::ArgAction::Append
        )]
        groups: Vec<bool>,
        #[arg(long)]
        hint: Vec<String>,
        /// A picture: a path or an http(s) URL
        #[arg(long = "image")]
        images: Vec<String>,
        /// Mark the --option right before it as the one you recommend
        #[arg(
            long,
            num_args = 0,
            default_missing_value = "true",
            action = clap::ArgAction::Append
        )]
        recommended: Vec<bool>,
        /// Let the user pick more than one option
        #[arg(
            long,
            num_args = 0,
            default_missing_value = "true",
            action = clap::ArgAction::Append
        )]
        multi: Vec<bool>,
        /// Let the user leave the --input right before it empty; anywhere
        /// else, the whole --question
        #[arg(
            long,
            num_args = 0,
            default_missing_value = "true",
            action = clap::ArgAction::Append
        )]
        optional: Vec<bool>,
        /// The --input right before it has to be filled, even beside options
        #[arg(
            long,
            num_args = 0,
            default_missing_value = "true",
            action = clap::ArgAction::Append
        )]
        required: Vec<bool>,
        /// A row comparing the --option right before it: "key=value"
        #[arg(long = "field", value_name = "KEY=VALUE")]
        option_fields: Vec<String>,
        /// Ask this --question only when an earlier one got one of these picks:
        /// "N=label[,label…]", N counting questions from 1
        #[arg(long = "if", value_name = "N=LABELS")]
        when: Vec<String>,
        /// The card's title, over all its questions: what is being decided
        #[arg(long)]
        title: Option<String>,
        /// A line or two of background under the title
        #[arg(long)]
        about: Option<String>,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        rest: Vec<String>,
    },
    /// Answer a question card the user handed you from another bot: pick
    /// with --pick (a letter or a label), fill an input with --value, or send
    /// it back with --decline. Your answer goes straight to the bot that asked
    #[command(after_help = ANSWER_HELP)]
    Answer {
        /// The card's id, from the `[crew handoff question … · card <id>]` line
        card: String,
        /// An option's letter (A, B…) or label, one per question in order.
        /// `2=A` names question 2; `A,C` picks several on a multi question
        #[arg(long = "pick", value_name = "OPTION")]
        picks: Vec<String>,
        /// Fill an input: "label=text"
        #[arg(long = "value", value_name = "LABEL=TEXT")]
        values: Vec<String>,
        /// You can't answer it: send it back to the user, saying why
        #[arg(long, value_name = "REASON", conflicts_with_all = ["picks", "values"])]
        decline: Option<String>,
        /// The user should decide: the question goes on a card in your chat,
        /// and their answer goes straight to the bot that asked. Only for a
        /// question Crew sent you from a bot working for you
        #[arg(long = "ask-user", conflicts_with_all = ["picks", "values", "decline"])]
        ask_user: bool,
        /// Your id. Defaults to $CREW_AGENT_ID
        #[arg(long)]
        from: Option<String>,
    },
    /// Print the current PTY screen for an agent
    Snapshot { agent: String },
    /// Print the chat transcript for an agent
    Messages { agent: String },
    /// Wipe conversation / PTY and spawn a fresh session for the same agent
    Reset {
        agent: String,
        /// Also clear the agent's routines list
        #[arg(long)]
        drop_routines: bool,
    },
    /// Manage agents
    #[command(subcommand)]
    Agent(AgentCmd),
    /// Sidebar groups
    #[command(subcommand)]
    Group(GroupCmd),
    /// Scheduled routines for a bot
    #[command(subcommand)]
    Routine(RoutineCmd),
    /// Persistent per-agent notes (`$CREW_HOME/memory/AGENT.md`)
    #[command(subcommand)]
    Memory(MemoryCmd),
    /// What the user thought of your replies, kept as short lessons
    #[command(subcommand)]
    Feedback(FeedbackCmd),
    /// Shared notes (`$CREW_HOME/shared.md`). Crew adds the live teammate list when showing them.
    #[command(subcommand)]
    Share(ShareCmd),
    /// Secrets the user types into a card for you to use by name. You never
    /// see a value (`docs/design/secrets.md`)
    #[command(subcommand)]
    Secret(SecretCmd),
    /// Routers this PC is in, and their bots (`docs/router.md`)
    #[command(subcommand)]
    Remote(RemoteCmd),
    /// Notes the whole team on a crew-router shares
    #[command(subcommand)]
    Team(TeamCmd),
    /// Text the user puts in a message by typing `/name`. A bot changes its own
    /// skills at once, and any other only after the user allows it on a card
    #[command(subcommand)]
    Skill(SkillCmd),
}

#[derive(Subcommand)]
enum SkillCmd {
    /// The skills you can use
    List,
    /// Print one skill
    Show { name: String },
    /// Save a new skill. Its text comes from stdin (a quoted heredoc)
    Add {
        #[arg(long)]
        name: String,
        /// One line on what it is for
        #[arg(long)]
        about: Option<String>,
        /// Only this bot can use it (repeatable). Without --bot or --group, every bot
        #[arg(long = "bot")]
        bots: Vec<String>,
        /// Only the bots in this group can use it (repeatable)
        #[arg(long = "group")]
        groups: Vec<String>,
    },
    /// Change what is given and keep the rest
    Edit {
        skill: String,
        /// New text: `--body -` reads it from stdin (a quoted heredoc)
        #[arg(long, value_name = "-", value_parser = ["-"])]
        body: Option<String>,
        /// A new name
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        about: Option<String>,
        /// Keep it to these bots (repeatable)
        #[arg(long = "bot")]
        bots: Vec<String>,
        /// Keep it to these groups (repeatable)
        #[arg(long = "group")]
        groups: Vec<String>,
        /// Open it to every bot
        #[arg(long, conflicts_with_all = ["bots", "groups"])]
        every_bot: bool,
    },
    /// Remove a skill
    Remove { name: String },
}

#[derive(Subcommand)]
enum SecretCmd {
    /// Put up a card for the user to type a secret into, and wait. Prints
    /// that it is ready, never the value. One already saved answers at once
    Request {
        /// The env names, like GITHUB_PW. Several make one card, a row each
        #[arg(required = true)]
        names: Vec<String>,
        /// What one is for the user, shown after its name: "GitHub 비밀번호".
        /// The first --about goes with the first name, and so on
        #[arg(long = "about")]
        abouts: Vec<String>,
        /// Also ask for a login id above the one value, saved under this
        /// name. With a --domain the two make an account
        #[arg(long)]
        user: Option<String>,
        /// A site it may be used on, like github.com. Repeat for more
        #[arg(long = "domain")]
        domains: Vec<String>,
        /// Who may use it: bot (default), group, or all. The user can change it
        #[arg(long)]
        scope: Option<String>,
        /// Ask for a new login even though the site has accounts already.
        /// Without it, with several, the user is asked which one to use
        #[arg(long)]
        new: bool,
        #[arg(long)]
        agent: Option<String>,
    },
    /// The secrets you may use: name, what it is, who may use it, until when
    List {
        #[arg(long)]
        agent: Option<String>,
    },
    /// Run curl with secrets: write {{NAME}} where a value goes, like
    /// -H "Authorization: Bearer {{API_KEY}}". A value goes in -H or -u only,
    /// not in the body or the URL. Crew puts the values in as it runs, only
    /// for the sites they allow, and masks them in what comes back. Options
    /// that could save or resend them (-o, -v, -L, -k, …) are refused
    Curl {
        #[arg(long)]
        agent: Option<String>,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        args: Vec<String>,
    },
    /// Run git clone, fetch, pull, push or ls-remote with a password or
    /// token: crew secret git --with GITHUB_PW push origin main. A login's
    /// id comes with it; for a token alone, --user names the id's secret.
    /// Leave --with out to use an account for the remote's site: with
    /// several, the user picks on a card (waits up to 8 minutes, so give
    /// the command 10)
    Git {
        /// The password or token's name. Name it only when you know which
        /// one the user wants
        #[arg(long)]
        with: Option<String>,
        #[arg(long)]
        user: Option<String>,
        #[arg(long)]
        agent: Option<String>,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        args: Vec<String>,
    },
    /// Sign in to a site in a headless browser with a login Crew keeps:
    /// crew secret fill --with GITHUB_PW --url https://github.com/login.
    /// Crew types the id and password itself and prints where the
    /// signed-in session (Playwright storageState) is. Leave --with out to
    /// use an account for the URL's site: with several, the user picks on a
    /// card (waits up to 8 minutes, so give the command 10)
    Fill {
        /// The password's name; its account's id goes with it. Name it only
        /// when you know which one the user wants
        #[arg(long)]
        with: Option<String>,
        /// The id's secret, when the password is not part of an account
        #[arg(long)]
        user: Option<String>,
        /// The sign-in page
        #[arg(long)]
        url: String,
        /// CSS selectors, when Crew does not find the fields itself
        #[arg(long)]
        user_selector: Option<String>,
        #[arg(long)]
        pass_selector: Option<String>,
        #[arg(long)]
        submit_selector: Option<String>,
        #[arg(long)]
        agent: Option<String>,
    },
    /// Delete one of your secrets
    Forget {
        name: String,
        #[arg(long)]
        agent: Option<String>,
    },
}

#[derive(Subcommand)]
enum RemoteCmd {
    /// Print each router, its connection, and the bots on it
    List,
}

#[derive(Subcommand)]
enum TeamCmd {
    /// A group's lead suggests team members; the user picks on a card which
    /// to make, and only those are made, in the lead's group.
    Propose {
        /// "name|role|cli" with an optional "|model|effort". Repeat for more.
        #[arg(long = "member")]
        members: Vec<String>,
        /// A JSON array of {name, role, cli, model?, effort?}; `-` reads stdin.
        #[arg(long)]
        json: Option<String>,
        /// A template's members, all but its lead (`crew team templates`)
        #[arg(long, conflicts_with_all = ["members", "json"])]
        template: Option<String>,
    },
    /// The templates a lead can offer with `crew team propose --template`:
    /// each one's members (all but its lead), and whether they fit on a card
    Templates {
        #[arg(long)]
        json: bool,
    },
    /// The router's team notes
    Memory {
        /// Router alias. Without it: the router this bot represents, or the only one.
        #[arg(long, global = true)]
        remote: Option<String>,
        #[command(subcommand)]
        cmd: TeamMemoryCmd,
    },
}

#[derive(Subcommand)]
enum TeamMemoryCmd {
    Show,
    /// Replace the team notes. Text from args, or stdin.
    Set {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        text: Vec<String>,
    },
    /// Append a team note. Text from args, or stdin.
    Append {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        text: Vec<String>,
    },
}

#[derive(Subcommand)]
enum AgentCmd {
    /// For a bot made for one piece of work, once that work's PR is merged and
    /// nothing is left: Crew asks the user what becomes of it
    Done,
    List {
        /// One JSON array: id, name, status, model, effort, cwd, cmd, sub, group.
        #[arg(long)]
        json: bool,
    },
    Add {
        /// Agent id. Leave this out with `--name` and Crew mints one.
        #[arg(value_name = "ID")]
        id: Option<String>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        cwd: Option<String>,
        #[arg(long)]
        model: Option<String>,
        /// Reasoning effort, by the name the AI's CLI takes: claude low, medium, high,
        /// xhigh, max; codex low to max (and ultra on some models); grok low, medium,
        /// high, xhigh; agy none, low, medium, high, xhigh, max; opencode low, medium, high.
        #[arg(long, value_enum)]
        effort: Option<Effort>,
        /// Fill default argv for a known CLI. Ignored if --cmd is set.
        #[arg(long, value_enum)]
        cli: Option<AgentCli>,
        /// Command to spawn. Put this last so later flags (e.g. --always-approve) stay in cmd.
        #[arg(long, num_args = 1.., allow_hyphen_values = true)]
        cmd: Vec<String>,
        /// With --cmd, chat through that command. Each message is its last argument.
        /// Without this, a command Crew does not know stays a terminal.
        #[arg(long)]
        headless: bool,
        /// Group id to put it in, from `crew group list`; `mine` is the calling
        /// bot's own. A bot that leaves this out makes it in its own group.
        #[arg(long)]
        group: Option<String>,
        /// A sub bot, made for one job. A bot's bot is always one. The user
        /// makes one for the lead of --group. With --member, several sub bots
        /// go on one card and the user picks which to make.
        #[arg(long)]
        sub: bool,
        /// The one line of work the sub bot is for.
        #[arg(long)]
        task: Option<String>,
        /// Several sub bots on one card: "name|task|cli" with an optional
        /// "|model|effort". Repeat for each. Needs --sub. One is still that card.
        #[arg(
            long = "member",
            requires = "sub",
            conflicts_with_all = ["id", "name", "task", "cli", "cmd", "model", "effort", "cwd", "group", "headless"]
        )]
        members: Vec<String>,
    },
    Remove {
        id: String,
    },
    Clone {
        id: String,
        #[arg(long)]
        name: Option<String>,
    },
    Set {
        /// Agent id. Defaults to $CREW_AGENT_ID.
        #[arg(value_name = "ID")]
        id: Option<String>,
        #[arg(long)]
        name: Option<String>,
        /// Move it to another AI: claude, codex, grok, antigravity or opencode.
        /// From a bot this is for another bot only, and the user allows it on a card.
        #[arg(long)]
        cli: Option<String>,
        #[arg(long)]
        model: Option<String>,
        /// Reasoning effort, by the name the AI's CLI takes: claude low, medium, high,
        /// xhigh, max; codex low to max (and ultra on some models); grok low, medium,
        /// high, xhigh; agy none, low, medium, high, xhigh, max; opencode low, medium, high.
        #[arg(long, value_enum)]
        effort: Option<Effort>,
        #[arg(long)]
        unset_model: bool,
        #[arg(long)]
        unset_effort: bool,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[arg(long)]
        role: Option<String>,
        #[arg(long)]
        unset_title: bool,
        #[arg(long)]
        unset_description: bool,
        #[arg(long)]
        unset_role: bool,
        #[arg(long, conflicts_with = "unset_avatar")]
        avatar: Option<String>,
        #[arg(long)]
        unset_avatar: bool,
        #[arg(long, value_enum)]
        shape: Option<AvatarShape>,
        #[arg(long)]
        color: Option<String>,
        #[arg(long)]
        cwd: Option<String>,
        #[arg(long)]
        unset_cwd: bool,
    },
}

#[derive(Subcommand)]
enum GroupCmd {
    /// List groups. One row is id, name, then bot ids.
    List,
    /// Create a group. Each `--bot` is taken out of any other group.
    Add {
        #[arg(long)]
        name: String,
        /// Bot id to put in the new group. Repeat for more than one.
        #[arg(long = "bot")]
        bots: Vec<String>,
        /// The group's working folder.
        #[arg(long)]
        folder: Option<String>,
        /// A bot that is here leads the group; it is taken in as `--bot` is.
        #[arg(long, conflicts_with = "new_lead")]
        lead: Option<String>,
        /// Make a new bot with the group, in it, to lead it.
        #[arg(long)]
        new_lead: bool,
        #[command(flatten)]
        new: NewLeadArgs,
    },
    /// Who leads a group: a bot of the group, `none`, or a new bot with `--new`.
    Lead {
        /// Group id or name, from `crew group list`; `mine` is the calling bot's own.
        group: String,
        /// Bot id, or `none`.
        #[arg(required_unless_present = "new")]
        bot: Option<String>,
        /// Make a new bot in the group to lead it.
        #[arg(long, conflicts_with = "bot")]
        new: bool,
        #[command(flatten)]
        new_args: NewLeadArgs,
    },
    /// Put a bot in a group, taking it out of the one it was in.
    Join {
        /// Group id, from `crew group list`; `mine` is the calling bot's own.
        group: String,
        /// Bot id.
        bot: String,
    },
    /// Take a bot out of its group.
    Leave {
        /// Bot id.
        bot: String,
    },
    /// Put a group away with its bots. Chats and memory are kept.
    #[command(hide = true)]
    Archive {
        /// Group id, from `crew group list`.
        id: String,
        /// Stop bots that are working instead of refusing.
        #[arg(long)]
        stop: bool,
    },
    /// Bring an archived group back.
    #[command(hide = true)]
    Restore {
        /// Group id, from `crew group list`.
        id: String,
    },
    /// Notes every bot in a group shares. Defaults to the group $CREW_AGENT_ID sits in.
    Memory {
        /// Group id, from `crew group list`.
        #[arg(long, global = true)]
        group: Option<String>,
        #[command(subcommand)]
        cmd: GroupMemoryCmd,
    },
}

#[derive(Subcommand)]
enum GroupMemoryCmd {
    /// Print the group's notes.
    Show,
    /// Replace the group's notes. Text from args, or stdin.
    Set {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        text: Vec<String>,
    },
    /// Append a note to the group.
    Append {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        text: Vec<String>,
    },
}

#[derive(Subcommand)]
enum RoutineCmd {
    /// List routines. Defaults to $CREW_AGENT_ID, or every bot outside a session.
    List {
        agent: Option<String>,
    },
    /// Add a routine. --schedule is 5-field cron or a short Korean/English sentence.
    Add {
        /// Agent id. Defaults to $CREW_AGENT_ID.
        #[arg(value_name = "AGENT")]
        agent: Option<String>,
        #[arg(long)]
        name: String,
        #[arg(long)]
        schedule: String,
        #[arg(long)]
        prompt: String,
        /// Skip a run while this routine's last run is still going, instead of queuing behind it.
        #[arg(long)]
        skip_if_running: bool,
    },
    /// Change a routine's name, schedule, prompt, or skip-if-running. Fields left out stay.
    Edit {
        #[command(flatten)]
        target: RoutineRef,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        schedule: Option<String>,
        #[arg(long)]
        prompt: Option<String>,
        /// Skip a run while the last run is still going (true), or queue behind it (false).
        #[arg(long, value_name = "BOOL")]
        skip_if_running: Option<bool>,
    },
    /// Delete a routine.
    Remove(RoutineRef),
    /// Stop a routine from firing until it is resumed.
    Pause(RoutineRef),
    /// Let a paused routine fire again.
    Resume(RoutineRef),
    /// Fire immediately (test hook). Does not wait for cron.
    Run(RoutineRef),
}

/// A new bot to lead a group (`crew group add --new-lead`, `crew group lead --new`).
#[derive(Args, Debug, Default)]
struct NewLeadArgs {
    /// The new lead's name. Without it, the group's name and "대표" (or "lead").
    #[arg(long = "lead-name")]
    lead_name: Option<String>,
    /// The new lead's AI. Without it, the first AI of the default list.
    #[arg(long, value_enum)]
    cli: Option<AgentCli>,
    #[arg(long)]
    model: Option<String>,
    /// Reasoning effort, by the name the AI's CLI takes.
    #[arg(long, value_enum)]
    effort: Option<Effort>,
}

impl NewLeadArgs {
    fn is_empty(&self) -> bool {
        self.lead_name.is_none() && self.cli.is_none() && self.model.is_none() && self.effort.is_none()
    }

    /// The bot to make, for the group named `group`. `want`: the new lead
    /// was asked for; its flags without it are an error.
    fn into_bot(self, want: bool, group: &str) -> anyhow::Result<Option<NewBot>> {
        if !want {
            if !self.is_empty() {
                anyhow::bail!("--lead-name, --cli, --model and --effort are for a new lead: add --new-lead (crew group add) or --new (crew group lead).");
            }
            return Ok(None);
        }
        let list = fallback::load().unwrap_or_default();
        let cli = match self.cli {
            Some(cli) => cli,
            None => list
                .first()
                .filter(|c| c.cmd.trim().is_empty())
                .and_then(|c| AgentCli::from_key(&c.cli).ok())
                .ok_or_else(|| anyhow::anyhow!("Pick the new lead's AI with --cli grok|claude|codex|agy|gemini|copilot|opencode."))?,
        };
        let (model, effort) = fallback::add_defaults(Some(cli), self.model, self.effort, &list);
        let name = self
            .lead_name
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| if paths::locale() == "ko" { format!("{group} 대표") } else { format!("{group} lead") });
        Ok(Some(NewBot { name, cmd: cli.default_cmd(), model, effort, ..NewBot::default() }))
    }
}

/// `crew agent add --sub --member "이름|할 일|cli[|model[|effort]]"`: one sub bot.
fn parse_sub_member(raw: &str) -> anyhow::Result<SubOffer> {
    let parts: Vec<&str> = raw.split('|').map(str::trim).collect();
    if !(3..=5).contains(&parts.len()) {
        anyhow::bail!("--member is \"name|task|cli\" with an optional \"|model|effort\" after it (got {raw:?}).");
    }
    let model = parts.get(3).filter(|m| !m.is_empty()).map(|m| m.to_string());
    let effort = match parts.get(4).filter(|e| !e.is_empty()) {
        Some(e) => Some(Effort::parse(e).ok_or_else(|| anyhow::anyhow!("--member {raw:?}: unknown effort {e}."))?),
        None => None,
    };
    Ok(SubOffer { name: parts[0].to_string(), task: parts[1].to_string(), cli: parts[2].to_string(), model, effort })
}

/// `crew team propose --member "이름|역할|cli[|model[|effort]]"`: one member.
fn parse_member(raw: &str) -> anyhow::Result<TeamMember> {
    let parts: Vec<&str> = raw.split('|').map(str::trim).collect();
    if !(3..=5).contains(&parts.len()) {
        anyhow::bail!("--member is \"name|role|cli\" with an optional \"|model|effort\" after it (got {raw:?}).");
    }
    let model = parts.get(3).filter(|m| !m.is_empty()).map(|m| m.to_string());
    let effort = match parts.get(4).filter(|e| !e.is_empty()) {
        Some(e) => Some(Effort::parse(e).ok_or_else(|| anyhow::anyhow!("--member {raw:?}: unknown effort {e}."))?),
        None => None,
    };
    Ok(TeamMember { name: parts[0].to_string(), role: parts[1].to_string(), cli: parts[2].to_string(), model, effort })
}

/// `crew team propose`: the members from `--member` and `--json` (a JSON
/// array of `{name, role, cli, model?, effort?}`; `-` reads it from stdin).
fn team_propose_cmd(members: Vec<String>, json: Option<String>, template: Option<String>) -> anyhow::Result<()> {
    let mut list: Vec<TeamMember> = members.iter().map(|m| parse_member(m)).collect::<anyhow::Result<_>>()?;
    if let Some(id) = template {
        list.extend(template_members(&id, paths::locale() == "en")?);
    }
    if let Some(json) = json {
        let raw = if json.trim() == "-" {
            let mut buf = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut buf)?;
            buf
        } else {
            json
        };
        let more: Vec<TeamMember> = serde_json::from_str(&raw)
            .map_err(|e| anyhow::anyhow!("--json is an array of {{name, role, cli, model?, effort?}}: {e}"))?;
        list.extend(more);
    }
    if list.is_empty() {
        anyhow::bail!("Name at least one member with --member \"name|role|cli\" or --json.");
    }
    if !paths::is_socket_live() {
        anyhow::bail!("Crew is not running, so no team members can be suggested now. Wait for Crew to start again, then run this again.");
    }
    match client::rpc(Request::TeamPropose { members: list, group: None })? {
        Event::Error { message } => anyhow::bail!(message),
        ev => client::print_event(ev),
    }
}

/// The members `crew team propose --template` offers: the template's bots
/// but its lead, by its id or its name. One that does not fit on a card is
/// refused here, with what to do instead.
fn template_members(id: &str, english: bool) -> anyhow::Result<Vec<TeamMember>> {
    let key = id.trim();
    let offers = templates::team_offers(english);
    let named: Vec<&templates::TeamOffer> = offers.iter().filter(|o| o.name.trim() == key).collect();
    if !offers.iter().any(|o| o.id == key) && named.len() > 1 {
        anyhow::bail!(if english {
            format!("Several templates are called {key:?}. Use the id `crew team templates` prints.")
        } else {
            format!("{key:?} 템플릿이 여럿이에요. `crew team templates`에 나온 id로 고르세요.")
        });
    }
    let Some(offer) = offers.iter().find(|o| o.id == key).or(named.first().copied()) else {
        anyhow::bail!(if english {
            format!("No template is called {key:?}. `crew team templates` lists them.")
        } else {
            format!("{key:?} 템플릿이 없어요. `crew team templates`로 목록을 보세요.")
        });
    };
    if !offer.fits && (1..=perms::MAX_TEAM_OFFER).contains(&offer.members.len()) {
        anyhow::bail!(if english {
            format!("The template {:?} has a member with no name, no role or an unknown AI, or a name twice. Suggest its members with --member instead.", offer.name)
        } else {
            format!("{:?} 템플릿에 이름·역할·AI가 빠졌거나 이름이 겹치는 팀원이 있어요. --member로 팀원을 적어 제안하세요.", offer.name)
        });
    }
    if !offer.fits {
        anyhow::bail!(if english {
            format!(
                "The template {:?} has {} members, more than one card holds ({}). Suggest up to {} of them with --member instead.",
                offer.name,
                offer.members.len(),
                perms::MAX_TEAM_OFFER,
                perms::MAX_TEAM_OFFER
            )
        } else {
            format!(
                "{:?} 템플릿은 팀원이 {}명이라 카드 한 장({}명까지)에 담을 수 없어요. 그중 {}명까지 --member로 골라 제안하세요.",
                offer.name,
                offer.members.len(),
                perms::MAX_TEAM_OFFER,
                perms::MAX_TEAM_OFFER
            )
        });
    }
    Ok(offer.members.clone())
}

/// `crew team templates`: one block per template, or `--json`.
fn team_templates_cmd(json: bool) -> anyhow::Result<()> {
    let offers = templates::team_offers(paths::locale() == "en");
    if json {
        println!("{}", serde_json::to_string_pretty(&offers)?);
        return Ok(());
    }
    print!("{}", templates_text(&offers));
    Ok(())
}

fn templates_text(offers: &[templates::TeamOffer]) -> String {
    let mut out = String::new();
    for o in offers {
        let fits = if o.fits { "" } else { "\t(not offerable as it is)" };
        out.push_str(&format!("{}\t{}\t{}{fits}\n", o.id, o.name, o.summary));
        for m in &o.members {
            let model = m.model.as_deref().unwrap_or("");
            let effort = m.effort.map(|e| e.as_str()).unwrap_or("");
            out.push_str(&format!("  {}|{}|{}|{model}|{effort}\n", m.name, m.role, m.cli));
        }
    }
    out
}

// `KEY` alone is a routine of $CREW_AGENT_ID, so a bot can name its own
// routine without knowing its id. `AGENT KEY` still works from a terminal.
#[derive(Args)]
struct RoutineRef {
    /// Routine id or name, or the bot id when KEY follows
    #[arg(value_name = "AGENT|KEY")]
    first: String,
    /// Routine id or name
    #[arg(value_name = "KEY")]
    second: Option<String>,
}

impl RoutineRef {
    fn resolve(self, what: &str) -> anyhow::Result<(String, String)> {
        match self.second {
            Some(key) => Ok((self.first, key)),
            None => Ok((require_agent_id(None, what)?, self.first)),
        }
    }
}

#[derive(Subcommand)]
enum ShareCmd {
    /// Print the live teammate list and the shared notes
    Show,
    /// Replace the shared notes. The teammate list stays live. Text from args, or stdin.
    Set {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        text: Vec<String>,
    },
    /// Append a shared note.
    Append {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        text: Vec<String>,
    },
}

#[derive(Subcommand)]
enum FeedbackCmd {
    /// Record one line for a mark Crew asked you about
    #[command(group(clap::ArgGroup::new("line").required(true)))]
    Lesson {
        /// The mark's id, from the note that asked
        mark: String,
        /// Something to keep doing, in up to 80 characters
        #[arg(long, group = "line")]
        keep: Option<String>,
        /// Something to stop doing, in up to 80 characters
        #[arg(long, group = "line")]
        avoid: Option<String>,
        /// The id of a lesson you already have that says it
        #[arg(long, group = "line")]
        same: Option<String>,
    },
}

#[derive(Subcommand)]
enum MemoryCmd {
    /// Print `$CREW_HOME/memory/AGENT.md`
    Show { agent: Option<String> },
    /// Replace memory. Text from args, or stdin if omitted.
    Set {
        #[arg(long, short)]
        agent: Option<String>,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        text: Vec<String>,
    },
    /// Append a note. PTY sessions may omit --agent and use $CREW_AGENT_ID.
    Append {
        #[arg(long, short)]
        agent: Option<String>,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        text: Vec<String>,
    },
}

fn main() {
    if let Err(err) = run() {
        eprintln!("crew: {err:#}");
        std::process::exit(1);
    }
}

fn run() -> anyhow::Result<()> {
    // `crew ask close` is not one of `crew ask`'s own arguments (a question
    // may be any word), so it is read before them.
    let argv: Vec<String> = std::env::args().collect();
    if argv.get(1).map(String::as_str) == Some("ask") && argv.get(2).map(String::as_str) == Some("close") {
        return run_ask_close(&argv[3..]);
    }
    let matches = Cli::command().get_matches();
    let cli = Cli::from_arg_matches(&matches).unwrap_or_else(|err| err.exit());
    match cli.cmd {
        None => desktop::run(),
        Some(Cmd::Daemon) => {
            // First, while this is the only thread.
            if client::forget_space_efficient() {
                eprintln!("[crew] allocator: gives freed memory back (MallocSpaceEfficient)");
            }
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(daemon::run())
        }
        Some(Cmd::Stop) => {
            crate::log::append("stop: crew stop");
            client::stop_daemon()
        }
        Some(Cmd::App) => desktop::run(),
        Some(Cmd::Send { agent, message }) => {
            client::ensure_daemon()?;
            let text = message.join(" ");
            client::print_event(client::rpc(Request::Send {
                skills: Vec::new(),
                agent,
                text,
                steer: false,
                keep_order: false,
                id: None,
            })?)
        }
        Some(Cmd::Tell {
            to,
            from,
            now,
            fyi,
            summary,
            message,
        }) => run_tell(to, from, now, fyi, summary, message),
        Some(Cmd::Show { path, agent }) => run_show(path, agent),
        Some(Cmd::Doctor) => doctor::run(),
        Some(Cmd::Reconnect { agent }) => run_reconnect(agent),
        Some(Cmd::Secret(cmd)) => run_secret(cmd),
        Some(Cmd::Ask { .. }) => {
            let ask = matches.subcommand_matches("ask").expect("ask matches");
            run_ask(ask_card(ask)?)
        }
        Some(Cmd::Answer {
            card,
            picks,
            values,
            decline,
            ask_user,
            from,
        }) => run_answer(card, picks, values, decline, ask_user, from),
        Some(Cmd::Snapshot { agent }) => {
            client::ensure_daemon()?;
            client::print_event(client::rpc(Request::Snapshot { agent })?)
        }
        Some(Cmd::Messages { agent }) => {
            client::ensure_daemon()?;
            client::print_event(client::rpc(Request::Messages { agent })?)
        }
        Some(Cmd::Reset {
            agent,
            drop_routines,
        }) => {
            client::ensure_daemon()?;
            match client::rpc(Request::Reset {
                agent,
                drop_routines,
            })? {
                Event::Error { message } => anyhow::bail!("{message}"),
                ev => client::print_event(ev),
            }
        }
        Some(Cmd::Agent(AgentCmd::List { json })) => {
            if paths::is_socket_live() {
                let ev = client::rpc(Request::List)?;
                match ev {
                    Event::Agents { agents } if json => {
                        let groups = groups::load().unwrap_or_default();
                        println!("{}", client::agents_json(&agents, &groups));
                        Ok(())
                    }
                    ev => client::print_event(ev),
                }
            } else {
                let cfg = Config::load()?;
                let book = crate::perms::load();
                if json {
                    let groups = groups::load().unwrap_or_default();
                    let rows: Vec<serde_json::Value> = cfg
                        .agents
                        .iter()
                        .map(|a| {
                            serde_json::json!({
                                "id": a.id,
                                "name": a.display_name(),
                                "status": "off",
                                "model": a.model,
                                "effort": a.effort.map(|e| e.as_str()),
                                "cwd": Config::default_cwd(a).display().to_string(),
                                "cmd": a.cmd,
                                "sub": crate::perms::sub_of(&book, &a.id),
                                "group": groups::group_of(&groups, &a.id).map(|g| g.id.clone()),
                                "lead": crate::perms::leads(&book, &groups, &a.id),
                            })
                        })
                        .collect();
                    println!("{}", serde_json::Value::Array(rows));
                    return Ok(());
                }
                if cfg.agents.is_empty() {
                    println!("(no agents)");
                }
                let lang = paths::locale();
                for a in cfg.agents {
                    println!(
                        "{}\t{}\toff\t{}\t{}\t{}\t{}",
                        a.id,
                        client::listed_name(
                            a.display_name(),
                            crate::perms::sub_of(&book, &a.id).is_some(),
                            &lang
                        ),
                        a.model.as_deref().unwrap_or("-"),
                        a.effort.map(|e| e.as_str()).unwrap_or("-"),
                        Config::default_cwd(&a).display(),
                        a.cmd.join(" ")
                    );
                }
                Ok(())
            }
        }
        Some(Cmd::Agent(AgentCmd::Add {
            id,
            name,
            cmd,
            cwd,
            model,
            effort,
            cli,
            headless,
            group,
            sub,
            task,
            members,
        })) => {
            if !members.is_empty() {
                let list: Vec<SubOffer> = members.iter().map(|m| parse_sub_member(m)).collect::<anyhow::Result<_>>()?;
                if !paths::is_socket_live() {
                    anyhow::bail!(
                        "A sub bot is made by Crew while it runs, and it is not running. Start it with crew daemon, then run this again."
                    );
                }
                return match client::rpc(Request::SubPropose { members: list, group: None })? {
                    Event::Error { message } => anyhow::bail!(message),
                    ev => client::print_event(ev),
                };
            }
            // A lead's sub bot runs on the lead's own AI unless it names one.
            let cli = sub_cli(cli, &cmd, sub, || {
                let me = session_agent_id()?;
                let cfg = Config::load().ok()?;
                cfg.agents.iter().find(|a| a.id == me).and_then(|a| AgentCli::from_cmd(&a.cmd))
            });
            // A typed command is its own AI; only `--cli` can be the default's.
            let (model, effort) = if cmd.is_empty() {
                fallback::add_defaults(cli, model, effort, &fallback::load().unwrap_or_default())
            } else {
                (model, effort)
            };
            let cmd = resolve_add_cmd(cli, cmd)?;
            let headless = config::headless_cmd(headless, &cmd);
            let name_given = name.and_then(|n| {
                let n = n.trim().to_string();
                if n.is_empty() {
                    None
                } else {
                    Some(n)
                }
            });
            let id = match id {
                Some(id) => {
                    let id = id.trim().to_string();
                    // With no daemon this writes straight into agents.json, so the
                    // daemon's guard never sees it. Refuse here too, before anything
                    // is created on disk for an id that is not going to be accepted.
                    if !config::valid_agent_id(&id) {
                        anyhow::bail!("{}", config::id_rule(&id));
                    }
                    id
                }
                None => {
                    let Some(name) = name_given.as_deref() else {
                        anyhow::bail!("pass an id, or --name so crew can mint one");
                    };
                    let cfg = Config::load()?;
                    config::unique_agent_id(name, cfg.agents.iter().map(|a| a.id.as_str()))
                }
            };
            let name = name_given.unwrap_or_else(|| id.clone());
            let live = paths::is_socket_live();
            let group = group.and_then(|g| empty_to_none(g.trim().to_string()));
            // With none given, the daemon picks it: the group's folder when
            // the bot goes in a group that has one, else the demo folder.
            // With no daemon, the same is worked out here.
            let cwd = cwd.filter(|s| !s.trim().is_empty());
            let cwd = if live {
                cwd
            } else {
                let group_folder = group.as_deref().and_then(|g| {
                    groups::load()
                        .ok()?
                        .into_iter()
                        .find(|x| x.id == g)?
                        .path
                        .filter(|p| !p.trim().is_empty())
                });
                Some(cwd.or(group_folder).unwrap_or_else(|| config::default_add_cwd(&id)))
            };
            if !live {
                bot_needs_crew(session_agent_id().is_some(), "make bots")?;
            }
            if let Some(ref cwd) = cwd {
                paths::create_cwd(&paths::expand_tilde(cwd))?;
            }
            let task = task.and_then(|t| empty_to_none(t.trim().to_string()));
            if live {
                match client::rpc(Request::AddAgent {
                    id: id.clone(),
                    name,
                    cmd,
                    cwd,
                    model,
                    effort,
                    headless,
                    quiet: false,
                    role: None,
                    description: None,
                    avatar_shape: None,
                    avatar_color: None,
                    group,
                    sub,
                    task,
                })? {
                    Event::Error { message } => anyhow::bail!("{message}"),
                    Event::Ok => {
                        println!("ok {id}");
                        Ok(())
                    }
                    ev => client::print_event(ev),
                }
            } else {
                if sub || task.is_some() {
                    anyhow::bail!(
                        "A sub bot is made by Crew while it runs, and it is not running. Start it with crew daemon, then run this again."
                    );
                }
                if group.as_deref() == Some("mine") {
                    anyhow::bail!("--group mine is the calling bot's group, and only a bot can use it. Pass a group id from crew group list.");
                }
                if let Some(g) = &group {
                    if !groups::load()?
                        .iter()
                        .any(|x| x.id == *g && x.id != groups::UNGROUPED_ID)
                    {
                        anyhow::bail!("There is no group {g}. Check the id with crew group list.");
                    }
                }
                let mut cfg = Config::load()?;
                if cfg.agents.iter().any(|a| a.id == id) {
                    anyhow::bail!("agent {id} already exists");
                }
                let mut agent = AgentConfig::new(id.clone(), name, cmd, cwd);
                agent.model = model.filter(|m| !m.is_empty());
                agent.effort = effort;
                agent.headless = headless;
                cfg.agents.push(agent);
                cfg.save()?;
                write_roster(&cfg.agents)?;
                if let Some(g) = &group {
                    groups::update(|gs| groups::move_member(gs, &id, Some(g)))?;
                }
                println!("ok {id}");
                Ok(())
            }
        }
        Some(Cmd::Agent(AgentCmd::Set {
            id,
            name,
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
            cwd,
            unset_cwd,
        })) => {
            if name.is_none()
                && cli.is_none()
                && model.is_none()
                && effort.is_none()
                && title.is_none()
                && description.is_none()
                && role.is_none()
                && avatar.is_none()
                && shape.is_none()
                && color.is_none()
                && cwd.is_none()
                && !unset_model
                && !unset_effort
                && !unset_title
                && !unset_description
                && !unset_role
                && !unset_avatar
                && !unset_cwd
            {
                anyhow::bail!(
                    "nothing to set; pass --name, --cli, --model, --effort, --title, --description, --role, --avatar, --shape, --color, --cwd, or an --unset-* flag"
                );
            }
            let id = require_agent_id(id, "agent set")?;
            if paths::is_socket_live() {
                match client::rpc(Request::SetAgent {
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
                })? {
                    Event::Error { message } => anyhow::bail!("{message}"),
                    ev => client::print_event(ev),
                }
            } else {
                // A bot's own profile is its own to change; another's is the
                // daemon's to check.
                bot_needs_crew(session_agent_id().is_some_and(|me| me != id), "change another bot")?;
                // The old session and the chat's summary are the daemon's.
                if cli.is_some() {
                    anyhow::bail!("Crew has to be running to change a bot's AI");
                }
                let mut cfg = Config::load()?;
                let agent = cfg
                    .agents
                    .iter_mut()
                    .find(|a| a.id == id)
                    .ok_or_else(|| anyhow::anyhow!("unknown agent {id}"))?;
                apply_agent_set(
                    agent,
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
                )?;
                cfg.save()?;
                write_roster(&cfg.agents)?;
                Ok(())
            }
        }
        Some(Cmd::Agent(AgentCmd::Remove { id })) => {
            if paths::is_socket_live() {
                match client::rpc(Request::RemoveAgent { id })? {
                    Event::Error { message } => anyhow::bail!("{message}"),
                    ev => client::print_event(ev),
                }
            } else {
                bot_needs_crew(session_agent_id().is_some(), "remove bots")?;
                let mut cfg = Config::load()?;
                let before = cfg.agents.len();
                cfg.agents.retain(|a| a.id != id);
                if cfg.agents.len() == before {
                    anyhow::bail!("unknown agent {id}");
                }
                crate::avatar::clear(&id);
                crate::memory::remove(&id);
                // The sub bots it made lose their maker, as when Crew removes it.
                crate::perms::forget(&id);
                crate::skills::forget_maker(&id);
                cfg.save()?;
                write_roster(&cfg.agents)?;
                Ok(())
            }
        }
        Some(Cmd::Agent(AgentCmd::Done)) => {
            let Some(bot) = session_agent_id() else {
                anyhow::bail!("only a bot runs this, from its own shell");
            };
            bot_needs_crew(!paths::is_socket_live(), "ask what becomes of them")?;
            match client::rpc(Request::AgentDone { bot })? {
                Event::Answered { text } => {
                    println!("{text}");
                    Ok(())
                }
                Event::Error { message } => anyhow::bail!("{message}"),
                ev => anyhow::bail!("unexpected reply: {ev:?}"),
            }
        }
        Some(Cmd::Agent(AgentCmd::Clone { id, name })) => {
            if paths::is_socket_live() {
                match client::rpc(Request::CloneAgent {
                    id,
                    name,
                    parts: Default::default(),
                })? {
                    Event::Error { message } => anyhow::bail!("{message}"),
                    ev => client::print_event(ev),
                }
            } else {
                bot_needs_crew(session_agent_id().is_some(), "copy bots")?;
                let mut cfg = Config::load()?;
                let src = cfg
                    .agents
                    .iter()
                    .find(|a| a.id == id)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("unknown agent {id}"))?;
                let ids: Vec<String> = cfg.agents.iter().map(|a| a.id.clone()).collect();
                let mut agent = src.duplicate(
                    name.as_deref(),
                    ids.iter().map(|s| s.as_str()),
                    crate::worktree::isolates,
                );
                agent.avatar = crate::avatar::copy_for(src.avatar.as_deref(), &agent.id);
                crate::memory::copy(&id, &agent.id)?;
                crate::feedback::copy(&id, &agent.id, false).map_err(|why| anyhow::anyhow!(why))?;
                let new_id = agent.id.clone();
                cfg.agents.push(agent);
                cfg.save()?;
                write_roster(&cfg.agents)?;
                println!("ok {new_id}");
                Ok(())
            }
        }
        Some(Cmd::Group(GroupCmd::List)) => list_groups_cmd(),
        Some(Cmd::Group(GroupCmd::Add { name, bots, folder, lead, new_lead, new })) => {
            let new_lead = new.into_bot(new_lead, name.trim())?;
            add_group_with(name, bots, folder, lead, new_lead, session_agent_id().is_some())
        }
        Some(Cmd::Group(GroupCmd::Lead { group, bot, new, new_args })) => group_lead_cmd(group, bot, new, new_args),
        Some(Cmd::Group(GroupCmd::Join { group, bot })) => group_member_cmd(bot, Some(group)),
        Some(Cmd::Group(GroupCmd::Leave { bot })) => group_member_cmd(bot, None),
        Some(Cmd::Group(GroupCmd::Archive { id, stop })) => group_archive_cmd("archive", id, stop),
        Some(Cmd::Group(GroupCmd::Restore { id })) => group_archive_cmd("restore", id, false),
        Some(Cmd::Group(GroupCmd::Memory { group, cmd })) => group_memory_cmd(group, cmd),
        Some(Cmd::Routine(sub)) => run_routine(sub),
        Some(Cmd::Memory(sub)) => run_memory(sub),
        Some(Cmd::Feedback(FeedbackCmd::Lesson { mark, keep, avoid, same })) => {
            let agent = require_agent_id(None, "feedback lesson")?;
            let (keep, text) = match (keep, avoid) {
                (Some(text), _) => (Some(true), Some(text)),
                (None, Some(text)) => (Some(false), Some(text)),
                (None, None) => (None, None),
            };
            client::ensure_daemon()?;
            client::print_event(client::rpc(Request::FeedbackLesson { agent, mark, keep, text, same })?)
        }
        Some(Cmd::Share(sub)) => run_share(sub),
        Some(Cmd::Remote(RemoteCmd::List)) => remote_list_cmd(),
        Some(Cmd::Team(TeamCmd::Memory { remote, cmd })) => team_memory_cmd(remote, cmd),
        Some(Cmd::Team(TeamCmd::Propose { members, json, template })) => team_propose_cmd(members, json, template),
        Some(Cmd::Team(TeamCmd::Templates { json })) => team_templates_cmd(json),
        Some(Cmd::Skill(sub)) => run_skill(sub),
    }
}

/// What is piped or typed in with a heredoc; None when there is nothing.
fn piped() -> anyhow::Result<Option<String>> {
    use std::io::{self, IsTerminal, Read};
    if io::stdin().is_terminal() {
        return Ok(None);
    }
    let mut buf = String::new();
    io::stdin().read_to_string(&mut buf)?;
    Ok(Some(buf).filter(|text| !text.trim().is_empty()))
}

/// `crew skill …`, answered by the daemon (`daemon/manage/skill.rs`).
fn run_skill(cmd: SkillCmd) -> anyhow::Result<()> {
    use protocol::SkillOp;
    // As the daemon keeps it, but for the line end a heredoc adds.
    let body = || Ok::<_, anyhow::Error>(piped()?.map(|text| text.trim_end().to_string()));
    let mut asked = None;
    let mut show = false;
    let mut text_kept = false;
    let op = match cmd {
        SkillCmd::List => SkillOp::List,
        SkillCmd::Show { name } => {
            show = true;
            SkillOp::Show { name }
        }
        SkillCmd::Add { name, about, bots, groups } => {
            asked = Some(name.clone());
            let body = body()?.unwrap_or_default();
            SkillOp::Add { name, about: about.unwrap_or_default(), body, bots, groups }
        }
        SkillCmd::Edit { skill, body: from, name, about, bots, groups, every_bot } => {
            asked = name.clone();
            text_kept = from.is_none();
            // Read only when asked: a bot's shell may leave stdin open and never close it.
            let body = match from {
                Some(_) => Some(body()?.unwrap_or_default()),
                None => None,
            };
            SkillOp::Edit { name: skill, rename: name, about, body, bots, groups, every_bot }
        }
        SkillCmd::Remove { name } => SkillOp::Remove { name },
    };
    let removing = matches!(op, SkillOp::Remove { .. });
    connect_for_tell()?;
    let ko = paths::locale() == "ko";
    match client::rpc(Request::Skill { agent: session_agent_id(), op })? {
        Event::Skills { skills } if show => {
            for s in skills {
                print!("/{}", s.name);
                if !s.about.is_empty() {
                    print!(" — {}", s.about);
                }
                println!("\n\n{}", s.body);
            }
        }
        Event::Skills { skills } => {
            if skills.is_empty() {
                println!("{}", if ko { "(스킬이 없어요)" } else { "(no skills)" });
            }
            for s in skills {
                println!("/{}\t{}", s.name, s.about);
            }
        }
        Event::SkillDone { name } if removing => {
            println!("{}", if ko { format!("스킬을 지웠어요: /{name}") } else { format!("Removed the skill /{name}") });
        }
        Event::SkillDone { name } => {
            if asked.is_some_and(|a| a.trim().trim_start_matches('/') != name) {
                println!("{}", if ko { "이름은 규칙에 맞게 바꿔서 저장했어요." } else { "The name was changed to fit the rules." });
            }
            if ko {
                println!("스킬을 저장했어요: /{name}\n부르는 법: 입력창에 /{name}");
            } else {
                println!("Saved the skill /{name}\nTo use it, type /{name} in the message box.");
            }
            // A heredoc given without `--body -` was never read.
            if text_kept {
                println!("{}", if ko { "본문은 그대로예요. 새 본문은 `--body -`와 heredoc으로 주세요." } else { "Its text is unchanged. Give new text with `--body -` and a heredoc." });
            }
        }
        Event::Error { message } => anyhow::bail!(message),
        ev @ Event::Pending { .. } => client::print_event(ev)?,
        _ => anyhow::bail!("unexpected daemon response"),
    }
    Ok(())
}

fn remote_list_cmd() -> anyhow::Result<()> {
    client::ensure_daemon()?;
    let Event::Remotes { remotes } = client::rpc(Request::RemoteList)? else {
        anyhow::bail!("unexpected daemon response");
    };
    if remotes.is_empty() {
        println!("(no routers)");
    }
    for r in remotes {
        let state = if r.connected { "connected" } else { "offline" };
        println!("{} {} as {} via {} ({state})", r.alias, r.url, r.name, r.bot);
        if let Some(error) = &r.error {
            println!("  ! {error}");
        }
        for m in r.members.iter().filter(|m| m.account != r.account) {
            let online = if m.online { m.status.as_str() } else { "offline" };
            println!("  {}/{} — {} ({online})", r.alias, m.account, m.name);
        }
    }
    Ok(())
}

fn team_memory_cmd(remote: Option<String>, cmd: TeamMemoryCmd) -> anyhow::Result<()> {
    client::ensure_daemon()?;
    let bot = session_agent_id();
    let ev = match cmd {
        TeamMemoryCmd::Show => client::rpc(Request::TeamMemory { alias: remote, bot })?,
        TeamMemoryCmd::Set { text } => {
            let text = memory_body(text)?;
            if text.trim().is_empty() {
                anyhow::bail!("team memory set needs text; it replaces the team notes");
            }
            client::rpc(Request::TeamMemorySet {
                alias: remote,
                bot,
                text,
                version: None,
            })?
        }
        TeamMemoryCmd::Append { text } => {
            let text = memory_body(text)?;
            if text.trim().is_empty() {
                anyhow::bail!("team memory append needs text");
            }
            client::rpc(Request::TeamMemoryAppend {
                alias: remote,
                bot,
                text,
            })?
        }
    };
    match ev {
        Event::TeamMemory { text, .. } => {
            print!("{text}");
            if !text.ends_with('\n') {
                println!();
            }
            Ok(())
        }
        Event::Ok => Ok(()),
        Event::TeamMemoryConflict => {
            anyhow::bail!("someone changed the team notes first; run `crew team memory show` and try again")
        }
        Event::Error { message } => anyhow::bail!(message),
        _ => anyhow::bail!("unexpected daemon response"),
    }
}

fn run_share(cmd: ShareCmd) -> anyhow::Result<()> {
    match cmd {
        ShareCmd::Show => {
            show_notes(memory::Notes::Shared { agent: session_agent_id() })
        }
        ShareCmd::Set { text } => {
            let body = memory_body(text)?;
            if body.trim().is_empty() {
                anyhow::bail!("share set needs text; it replaces the shared notes");
            }
            save_notes(memory::Notes::Shared { agent: None }, body, memory::Save::Set)
        }
        ShareCmd::Append { text } => {
            let body = memory_body(text)?;
            if body.trim().is_empty() {
                anyhow::bail!("share append needs text");
            }
            save_notes(memory::Notes::Shared { agent: None }, body, memory::Save::Append)
        }
    }
}

/// The daemon writes the notes, so that it can refuse a secret's value. With
/// none running there is no one who holds a value, and `crew` writes them.
fn save_notes(notes: memory::Notes, text: String, how: memory::Save) -> anyhow::Result<()> {
    if !paths::is_socket_live() {
        memory::save(&notes, &text, &how)?;
        return Ok(());
    }
    match client::rpc(Request::SaveNotes { notes, text, how })? {
        Event::Ok => Ok(()),
        Event::Error { message } => anyhow::bail!(message),
        _ => anyhow::bail!("unexpected daemon response"),
    }
}

/// Notes as they are for the user. A bot reads them through the daemon, which
/// masks a secret's value as in all it gives a bot.
fn show_notes(notes: memory::Notes) -> anyhow::Result<()> {
    let text = if session_agent_id().is_some() {
        match client::rpc(Request::Notes { notes })? {
            Event::Notes { text } => text,
            Event::Error { message } => anyhow::bail!(message),
            _ => anyhow::bail!("unexpected daemon response"),
        }
    } else {
        memory::shown(&notes)?
    };
    print!("{text}");
    Ok(())
}

fn run_memory(cmd: MemoryCmd) -> anyhow::Result<()> {
    match cmd {
        MemoryCmd::Show { agent } => {
            let id = memory_agent(agent, &mut Vec::new())?;
            show_notes(memory::Notes::Bot { agent: id })
        }
        MemoryCmd::Set { agent, mut text } => {
            let id = memory_agent(agent, &mut text)?;
            let body = memory_body(text)?;
            // Bots run with stdin closed, so a bare `set` or an empty `$VAR`
            // would erase every note.
            if body.trim().is_empty() {
                anyhow::bail!("memory set needs text; it replaces the whole memory");
            }
            save_notes(memory::Notes::Bot { agent: id }, body, memory::Save::Set)
        }
        MemoryCmd::Append { agent, mut text } => {
            let id = memory_agent(agent, &mut text)?;
            let body = memory_body(text)?;
            if body.trim().is_empty() {
                anyhow::bail!("memory append needs text");
            }
            save_notes(memory::Notes::Bot { agent: id }, body, memory::Save::Append)
        }
    }
}

/// The AI a new bot runs on: the one named, or for a sub bot with neither
/// `--cli` nor `--cmd`, the calling bot's own (`own`).
fn sub_cli(cli: Option<AgentCli>, cmd: &[String], sub: bool, own: impl FnOnce() -> Option<AgentCli>) -> Option<AgentCli> {
    if cli.is_some() || !cmd.is_empty() || !sub {
        return cli;
    }
    own()
}

/// A bot's request to make, change or remove a bot is the daemon's to check
/// (it is the lead's, by `groups.json`), so with no daemon it waits. `as_bot`:
/// a bot runs it.
fn bot_needs_crew(as_bot: bool, what: &str) -> anyhow::Result<()> {
    if as_bot {
        anyhow::bail!("Crew is not running, so a bot cannot {what} now. Wait for Crew to start again, then run this again.");
    }
    Ok(())
}

fn session_agent_id() -> Option<String> {
    std::env::var("CREW_AGENT_ID")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn require_agent_id(explicit: Option<String>, what: &str) -> anyhow::Result<String> {
    explicit
        .and_then(empty_to_none)
        .or_else(session_agent_id)
        .ok_or_else(|| anyhow::anyhow!("{what} needs an agent id (or CREW_AGENT_ID)"))
}

fn memory_agent(flag: Option<String>, rest: &mut Vec<String>) -> anyhow::Result<String> {
    if let Some(id) = flag.and_then(empty_to_none) {
        return Ok(id);
    }
    if let Some(id) = session_agent_id() {
        return Ok(id);
    }
    if !rest.is_empty() {
        return Ok(rest.remove(0));
    }
    anyhow::bail!("memory needs an agent id (or CREW_AGENT_ID)")
}

fn memory_body(text: Vec<String>) -> anyhow::Result<String> {
    args_or_stdin(text, "memory")
}

/// The words after the command, or stdin when there are none.
fn args_or_stdin(text: Vec<String>, what: &str) -> anyhow::Result<String> {
    if !text.is_empty() {
        return Ok(text.join(" "));
    }
    use std::io::{self, IsTerminal, Read};
    if io::stdin().is_terminal() {
        anyhow::bail!("{what} needs text (args or stdin)");
    }
    let mut buf = String::new();
    io::stdin().read_to_string(&mut buf)?;
    Ok(buf)
}

fn connect_for_tell() -> anyhow::Result<()> {
    // Agents already have a parent daemon; never spawn a second one. A restart
    // leaves the socket down for a while, so wait before failing the tell.
    if session_agent_id().is_some() {
        if !paths::wait_for_socket(client::DAEMON_WAIT) {
            anyhow::bail!(
                "daemon is not running ({}); agent processes will not start one",
                paths::socket_path().display()
            );
        }
        Ok(())
    } else {
        client::ensure_daemon()
    }
}

fn run_reconnect(agent: Option<String>) -> anyhow::Result<()> {
    let agent = require_agent_id(agent, "reconnect")?;
    connect_for_tell()?;
    match client::rpc(Request::Reconnect { agent: agent.clone() })? {
        Event::Error { message } => anyhow::bail!(message),
        Event::Reconnecting { now, fresh_each_turn } => {
            println!("{}", reconnect_text(&agent, now, fresh_each_turn));
            Ok(())
        }
        _ => anyhow::bail!("the daemon did not say whether {agent} starts again"),
    }
}

fn reconnect_text(agent: &str, now: bool, fresh_each_turn: bool) -> String {
    if fresh_each_turn {
        return format!(
            "ok {agent}: this CLI starts anew every turn, so its tools connect again on the next one. Crew sends that turn once this one ends. End your turn now."
        );
    }
    let when = if now {
        "Crew stopped your CLI and starts it again on the same session now"
    } else {
        "Once this turn ends, Crew stops your CLI and starts it again on the same session"
    };
    let end = if now { "" } else { " End your turn now." };
    format!(
        "ok {agent}: {when}, so its tools (MCP) connect anew, and a [crew system] note tells you to go on. Anything it runs in the background (subagents, watches, shells) stops with it.{end}"
    )
}

fn run_show(path: String, agent: Option<String>) -> anyhow::Result<()> {
    let agent = require_agent_id(agent, "show")?;
    let cwd = std::env::current_dir()?;
    let (file, line) = match files::resolve_show(&path, &cwd) {
        Ok(found) => found,
        // A relative path not under the shell's folder: the daemon looks
        // from the folders the bot's chat and recent tool calls name.
        Err(err) if err.starts_with("not found") && files::is_relative(&path) => {
            connect_for_tell()?;
            show_elsewhere(&agent, &path, &cwd, &err)?
        }
        Err(err) => anyhow::bail!(err),
    };
    let text = files::row_text(&file, line);
    connect_for_tell()?;
    match client::rpc(Request::ShowFile {
        agent,
        path: text.clone(),
    })? {
        Event::Error { message } => anyhow::bail!(message),
        _ => {
            println!("ok {text}");
            Ok(())
        }
    }
}

/// `crew show` of a relative path that is not under `cwd`: the one place the
/// daemon finds it, or why not, with the places it found it in or looked.
fn show_elsewhere(
    agent: &str,
    raw: &str,
    cwd: &std::path::Path,
    not_found: &str,
) -> anyhow::Result<(std::path::PathBuf, Option<u32>)> {
    let (rel, line) = files::split_show_line(raw);
    let located = match client::rpc(Request::LocateFile {
        agent: agent.to_string(),
        rel: rel.to_string(),
        base: Some(cwd.display().to_string()),
    })? {
        Event::Located { located } => located,
        Event::Error { message } => anyhow::bail!(message),
        _ => anyhow::bail!("unexpected daemon response"),
    };
    match located.found.as_slice() {
        [one] => Ok((std::path::PathBuf::from(one), line)),
        [] => anyhow::bail!(
            "{not_found}\nalso looked under: {}",
            located.looked.join(", ")
        ),
        many => anyhow::bail!(
            "{rel} is in more than one place; run `crew show` again with one of these absolute paths:\n{}",
            many.join("\n")
        ),
    }
}

fn run_secret(cmd: SecretCmd) -> anyhow::Result<()> {
    match cmd {
        SecretCmd::Request {
            names,
            abouts,
            user,
            domains,
            scope,
            new,
            agent,
        } => {
            let agent = require_agent_id(agent, "secret request")?;
            connect_for_tell()?;
            let req = Request::SecretRequest {
                agent,
                names,
                abouts,
                user,
                domains,
                scope,
                new,
            };
            match client::ask_within(req, client::ASK_WAIT)? {
                client::AskOutcome::Answer(Event::Answered { text }) => {
                    println!("{text}");
                    Ok(())
                }
                client::AskOutcome::Answer(Event::Error { message }) => anyhow::bail!(message),
                client::AskOutcome::Answer(_) => anyhow::bail!("unexpected daemon response"),
                client::AskOutcome::StillOpen => {
                    eprintln!("{}", client::SECRET_STILL_OPEN);
                    Ok(())
                }
            }
        }
        SecretCmd::List { agent } => {
            let agent = require_agent_id(agent, "secret list")?;
            connect_for_tell()?;
            match client::rpc(Request::SecretList { agent: Some(agent) })? {
                Event::Secrets { secrets, .. } => {
                    if secrets.is_empty() {
                        println!("(no secrets)");
                    }
                    for s in &secrets {
                        println!("{}", secret_row(s));
                    }
                    for line in several_accounts(&secrets) {
                        println!("{line}");
                    }
                    Ok(())
                }
                Event::Error { message } => anyhow::bail!(message),
                _ => anyhow::bail!("unexpected daemon response"),
            }
        }
        SecretCmd::Curl { agent, args } => secret_run(agent, "curl", args, None, None),
        SecretCmd::Git { with, user, agent, args } => secret_run(agent, "git", args, with, user),
        SecretCmd::Fill {
            with,
            user,
            url,
            user_selector,
            pass_selector,
            submit_selector,
            agent,
        } => {
            let mut args = vec!["--url".to_string(), url];
            for (flag, value) in [
                ("--user-selector", user_selector),
                ("--pass-selector", pass_selector),
                ("--submit-selector", submit_selector),
            ] {
                if let Some(v) = value {
                    args.push(flag.into());
                    args.push(v);
                }
            }
            secret_run(agent, "fill", args, with, user)
        }
        SecretCmd::Forget { name, agent } => {
            let agent = require_agent_id(agent, "secret forget")?;
            connect_for_tell()?;
            match client::rpc(Request::SecretForget {
                name: name.clone(),
                agent: Some(agent),
                scope: None,
            })? {
                Event::Error { message } => anyhow::bail!(message),
                _ => {
                    println!("ok forgot {name}");
                    Ok(())
                }
            }
        }
    }
}

/// Run a helper in the daemon and pass on what it printed and its exit code.
fn secret_run(
    agent: Option<String>,
    tool: &str,
    args: Vec<String>,
    with: Option<String>,
    user: Option<String>,
) -> anyhow::Result<()> {
    let agent = require_agent_id(agent, &format!("secret {tool}"))?;
    connect_for_tell()?;
    let cwd = std::env::current_dir().map(|d| d.display().to_string()).unwrap_or_default();
    match client::rpc(Request::SecretRun {
        agent,
        tool: tool.into(),
        args,
        cwd,
        with,
        user,
    })? {
        Event::SecretRan { code, stdout, stderr } => {
            print!("{stdout}");
            eprint!("{stderr}");
            let _ = std::io::Write::flush(&mut std::io::stdout());
            if code != 0 {
                std::process::exit(code.clamp(1, 255));
            }
            Ok(())
        }
        Event::Error { message } => anyhow::bail!(message),
        _ => anyhow::bail!("unexpected daemon response"),
    }
}

/// For each site with several accounts: tell the bot to let the user choose.
fn several_accounts(secrets: &[crate::secrets::SecretInfo]) -> Vec<String> {
    let mut sites: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
    // An account's password is the entry named as its account.
    for s in secrets.iter().filter(|s| s.account.as_deref() == Some(s.name.as_str())) {
        for domain in &s.domains {
            sites.entry(domain).or_default().push(&s.name);
        }
    }
    sites
        .into_iter()
        .filter(|(_, names)| names.len() > 1)
        .map(|(site, names)| {
            format!(
                "{site} has {} accounts ({}). Unless the user told you which, leave --with out of crew secret fill and git: Crew asks them.",
                names.len(),
                names.join(", ")
            )
        })
        .collect()
}

/// `GITHUB_PW · GitHub 비밀번호 · bot · until 2026-12-01 18:00`: the name first.
fn secret_row(s: &crate::secrets::SecretInfo) -> String {
    let mut row = s.name.clone();
    if let Some(about) = &s.about {
        row.push_str(&format!(" · {about}"));
    }
    if let Some(user) = &s.shown {
        row.push_str(&format!(" · {user}"));
    }
    row.push_str(&format!(" · {}", s.scope.key()));
    row.push_str(match (s.storage, s.keychain) {
        (crate::secrets::Storage::Memory, _) => " · this turn only",
        (_, true) => " · kept, with a Keychain copy",
        (_, false) => " · kept",
    });
    if !s.domains.is_empty() {
        row.push_str(&format!(" · {}", s.domains.join(", ")));
    }
    row
}

/// `crew ask close [ID] [--last] --reason "..."`: the bot takes back a
/// question card of its own that nobody has answered.
fn ask_close_command() -> clap::Command {
    clap::Command::new("crew ask close")
        .about("Close a question card of yours that has no answer yet, saying why")
        .after_help(
            "Use it when something else has settled the question, such as another bot's \
             answer. The card shows as closed with your reason, and the user can no longer \
             answer it. A card that was already answered or closed, or that is not yours, \
             is an error. With several open cards, name one by its ID or take the newest \
             with --last.",
        )
        .arg(clap::Arg::new("id").value_name("ID").help("The card's id (an error lists them when several are open)"))
        .arg(
            clap::Arg::new("last")
                .long("last")
                .action(clap::ArgAction::SetTrue)
                .help("Close the newest open card"),
        )
        .arg(
            clap::Arg::new("reason")
                .long("reason")
                .required(true)
                .value_name("TEXT")
                .help("Why, e.g. \"the implementer already answered\""),
        )
        .arg(clap::Arg::new("agent").long("agent").value_name("ID").help("Agent id. Defaults to $CREW_AGENT_ID"))
}

fn run_ask_close(args: &[String]) -> anyhow::Result<()> {
    let m = ask_close_command()
        .try_get_matches_from(std::iter::once("crew ask close".to_string()).chain(args.iter().cloned()))
        .unwrap_or_else(|err| err.exit());
    connect_for_tell()?;
    let agent = require_agent_id(m.get_one::<String>("agent").cloned(), "ask close")?;
    let req = Request::AskClose {
        agent,
        id: m.get_one::<String>("id").cloned(),
        last: m.get_flag("last"),
        reason: m.get_one::<String>("reason").cloned().unwrap_or_default(),
    };
    match client::rpc(req)? {
        Event::AskClosed { id, question } => {
            println!("Closed question card {id}: {question}");
            Ok(())
        }
        Event::Error { message } => anyhow::bail!("{message}"),
        other => client::print_event(other),
    }
}

const ANSWER_HELP: &str = "\
Examples:
  crew answer c-7f3a --pick B
  crew answer c-7f3a --pick A --pick \"2=쿠키 도메인\"
  crew answer c-7f3a --pick A,C --value \"이유=로그에 401이 찍혀요\"
  crew answer c-7f3a --decline \"로그 권한이 없어요\"
  crew answer c-7f3a --ask-user

Only a card handed to you can be answered: one the user handed you, or one Crew
sent you from a bot working for you. The bot that asked gets your answer,
marked as yours. --ask-user puts the question on a card in your chat; the user's
answer goes straight to the bot that asked, and you hear it as a note. You
cannot hand a card on to another bot.";

/// `crew answer <card>`: a bot answers a card the user handed it.
fn run_answer(
    card: String,
    picks: Vec<String>,
    values: Vec<String>,
    decline: Option<String>,
    ask_user: bool,
    from: Option<String>,
) -> anyhow::Result<()> {
    connect_for_tell()?;
    let from = client::tell_from(from);
    if from == "user" {
        anyhow::bail!("crew answer is for the bot a card was handed to (CREW_AGENT_ID, or --from)");
    }
    match client::rpc(Request::AnswerAs {
        from,
        card_id: card,
        picks,
        values,
        decline,
        ask_user,
    })? {
        Event::Answered { text } => {
            println!("{text}");
            Ok(())
        }
        Event::Error { message } => anyhow::bail!("{message}"),
        other => client::print_event(other),
    }
}

fn run_ask(card: AskCard) -> anyhow::Result<()> {
    connect_for_tell()?;
    let agent = require_agent_id(None, "ask")?;
    let mut asks = card.questions.into_iter();
    let first = asks.next().expect("ask_questions returns at least one");
    let cwd = std::env::current_dir().unwrap_or_default();
    let req = Request::Ask {
        agent,
        question: first.question,
        options: first.options,
        inputs: first.inputs,
        input_specs: first.input_specs,
        hint: first.hint,
        multi: first.multi,
        images: absolute_images(first.images, &cwd),
        recommended: first.recommended,
        more: asks
            .map(|a| AskQuestion {
                images: absolute_images(a.images, &cwd),
                ..a
            })
            .collect(),
        title: card.title,
        about: card.about,
        optional: first.optional,
        option_fields: first.option_fields,
    };
    match client::ask_within(req, client::ASK_WAIT)? {
        client::AskOutcome::Answer(ev) => client::print_event(ev),
        // Not an answer, so not on stdout: a script reading the pick gets
        // nothing, and a bot still reads the note.
        client::AskOutcome::StillOpen => {
            eprintln!("{}", client::ASK_STILL_OPEN);
            Ok(())
        }
    }
}

/// What one `crew ask` puts on its card: a title and its background, then
/// the questions.
#[derive(Debug, Default, PartialEq)]
struct AskCard {
    title: Option<String>,
    about: Option<String>,
    questions: Vec<AskQuestion>,
}

/// `--title` and `--about` are the card's own, wherever they were typed.
fn ask_card(m: &ArgMatches) -> anyhow::Result<AskCard> {
    let text = |id: &str| -> anyhow::Result<Option<String>> {
        match m.get_one::<String>(id) {
            Some(v) if v.trim().is_empty() => anyhow::bail!("crew ask: --{id} needs a value"),
            v => Ok(v.map(|v| v.trim().to_string())),
        }
    };
    Ok(AskCard {
        title: text("title")?,
        about: text("about")?,
        questions: ask_questions(m)?,
    })
}

/// The questions of one `crew ask`, in the order they were typed. Each
/// `--option`, `--input`, `--hint` and `--multi` belongs to the `--question`
/// before it, or to the first one when it comes before them all.
///
/// The older form `crew ask "Q" A B --multi` still works: without a
/// `--question` the first plain argument is the question, the rest its options.
/// The daemon copies a picture, and it does not run where `crew ask` was
/// typed: a relative path or `~` is made whole here. A URL stays as it is.
fn absolute_images(images: Vec<AskImage>, cwd: &std::path::Path) -> Vec<AskImage> {
    images
        .into_iter()
        .map(|img| {
            let src = img.src.trim();
            if crate::ask_images::is_url(src) {
                return AskImage { src: src.to_string(), ..img };
            }
            let path = crate::paths::expand_tilde(src);
            let path = if path.is_absolute() { path } else { cwd.join(path) };
            AskImage {
                src: path.to_string_lossy().into_owned(),
                ..img
            }
        })
        .collect()
}

/// `crew ask --help` after the flags: each `--type`, its options, and what
/// the bot reads back.
const ASK_KINDS_HELP: &str = "\
Writing the card (read this before your first one):
  The card must make sense on its own. Say in your reply what is being
  decided and why; if you were asked to do something and are asking instead,
  what stopped you (what you found, what blocks you, a cost or risk bigger
  than expected), and why any option the user did not ask for (leaving it as
  it is, not doing it) is there.
  --title \"어떤 기능 · 무엇을 정하는지\" names it (--about: background all its
  questions share). Give every question a --hint of one or two lines: the
  situation now, what the pick changes. Write each option as
  \"label: what it leads to\" in one line, or compare options on the same
  points with --field \"기준=값\" rows right after each --option.
  Never point at another question (\"B·C일 때\"). A follow-up that only matters
  after question N got a pick takes --if \"N=label\".
  A card with options already takes the user's own words: do not add an
  option like \"기타: 아래에 적어 주세요\" or an --input for a free answer.
  --optional marks what may stay empty. An --input beside options may
  already stay empty; --required makes it a must.
  Several decisions go on one card, not a list in your reply: repeat
  --question; each --option, --input, --hint and --multi belongs to the
  --question before it.
  A question about a screen, a design, a mockup, a screenshot or how
  something looks needs --image <path or https URL>, never a bare path in the
  text. After an --option it goes on that option (one each); after a
  --question on the question (up to 6). png, jpg, gif, webp, heic or svg, up
  to 10 MB. For an HTML mockup, capture a PNG headlessly first, opening no
  window: one scene per question, one picture per option when they are
  compared. A decision in words only (a name, a behavior, a number) gets no
  picture.
  Mark your recommendation with --recommended right after that --option and
  give the reason in --hint; never \"(추천)\" in its label.
  A yes/no question (머지할까요?) is a pick too: --option 네 --option 아니요.

After you ask: it waits up to the time your rules name. If it ends without an
answer, or your CLI stops it, the card is still open and the answer comes
later as a message: do not ask again, and do not tell the user the card
closed. The user may send a message while it is open: the card stays open,
and its answer comes later on its own. If something else settles the
question first, such as another bot's answer, take the card back with
`crew ask close --reason \"...\"` (`crew ask close <id>`, or `--last` when
several are open) so the user is left no unanswered card. Until they answer,
do not carry out any option yourself, and do not take no answer as a pick.

Input kinds: --type <kind> right after an --input, then its options.
  text       plain text (the default); \"라벨: 값\" prefills it
             answer: 라벨: 값
  long       several lines             answer: 라벨: then each line indented
  url        a web address             answer: 라벨: https://…
  email      an email address          answer: 라벨: name@example.com
  date       --min --max --default (YYYY-MM-DD)
             answer: 라벨: 2026-12-20
  daterange  --min --max (YYYY-MM-DD), --default 2026-12-24/2026-12-27
             answer: 라벨: 2026-12-24/2026-12-27
  time       --default (HH:MM), --step (minutes)
             answer: 라벨: 15:30
  datetime   --min --max --default (YYYY-MM-DDTHH:MM), --step (minutes)
             answer: 라벨: 2026-12-01T22:00:00+09:00
  number     --min --max --step --default (numbers), --unit
             answer: 라벨: 4
  slider     --min --max (required), --step --default --unit,
             --left --right (end labels), --ticks
             answer: 라벨: 4
  order      --item for each thing, at least one
             answer: 라벨: then 1. A, 2. B in the user's order
  file       --accept \".pdf,image/*\", --many
             answer: 라벨: attached: /path (one line per file)
  folder     a folder from Finder      answer: 라벨: /path
  bot        a bot, --many, --groups (groups too)
             answer: 라벨: bot-x (이름), group:g1 (그룹)

Example: crew ask -q \"몇 명이 와요?\" -i 인원 --type number --min 1 --max 10 --unit 명
A follow-up: crew ask --title \"알림 · 한도 소진 표시 정하기\" -q \"표시할까요?\" -o 네 -o 아니요
             -q \"어디에 보일까요?\" --if \"1=네\" -o \"배지: 숫자 옆\" -o \"배너: 맨 위\"

A card the user closes is a cancel: the command, or a message, says so. Do
not go on with what it asked about, and do not ask it again. When they leave
words on closing it, go by those words instead.

The card closes too when the user stops your turn or cuts into it: no answer
comes, and your next message says so. A teammate's `crew tell --now` or a
retry leaves it open, and the answer comes as a message.";

fn ask_questions(m: &ArgMatches) -> anyhow::Result<Vec<AskQuestion>> {
    enum Part {
        Question(String),
        Option(String),
        Input(String),
        Hint(String),
        Image(String),
        Field(String),
        If(String),
        Kind(String),
        /// An option of the --input before it: its flag, and its value
        /// unless it is a bare flag.
        Setting(&'static str, Option<String>),
        Recommended,
        Multi,
        Optional,
        Required,
    }
    fn indexed(m: &ArgMatches, id: &str) -> Vec<(usize, String)> {
        match (m.indices_of(id), m.get_many::<String>(id)) {
            (Some(at), Some(values)) => at.zip(values.cloned()).collect(),
            _ => Vec::new(),
        }
    }
    let mut parts: Vec<(usize, Part)> = Vec::new();
    let typed: [(&str, fn(String) -> Part); 7] = [
        ("question", Part::Question),
        ("options", Part::Option),
        ("inputs", Part::Input),
        ("hint", Part::Hint),
        ("images", Part::Image),
        ("option_fields", Part::Field),
        ("when", Part::If),
    ];
    for (id, part) in typed {
        parts.extend(indexed(m, id).into_iter().map(|(i, v)| (i, part(v))));
    }
    // Appended, so each question keeps the index of its own `--multi`.
    if let Some(at) = m.indices_of("multi") {
        parts.extend(at.map(|i| (i, Part::Multi)));
    }
    if let Some(at) = m.indices_of("recommended") {
        parts.extend(at.map(|i| (i, Part::Recommended)));
    }
    if let Some(at) = m.indices_of("optional") {
        parts.extend(at.map(|i| (i, Part::Optional)));
    }
    if let Some(at) = m.indices_of("required") {
        parts.extend(at.map(|i| (i, Part::Required)));
    }
    parts.extend(indexed(m, "kinds").into_iter().map(|(i, v)| (i, Part::Kind(v))));
    let settings: [(&str, &'static str); 9] = [
        ("min", "--min"),
        ("max", "--max"),
        ("step", "--step"),
        ("unit", "--unit"),
        ("defaults", "--default"),
        ("left", "--left"),
        ("right", "--right"),
        ("accept", "--accept"),
        ("items", "--item"),
    ];
    for (id, flag) in settings {
        parts.extend(indexed(m, id).into_iter().map(|(i, v)| (i, Part::Setting(flag, Some(v)))));
    }
    for (id, flag) in [("ticks", "--ticks"), ("many", "--many"), ("groups", "--groups")] {
        if let Some(at) = m.indices_of(id) {
            parts.extend(at.map(|i| (i, Part::Setting(flag, None))));
        }
    }
    parts.sort_by_key(|(i, _)| *i);

    let mut asks: Vec<AskQuestion> = Vec::new();
    // Whether the last --option or --question typed was an option: an
    // --image goes on the option right before it, or else on the question.
    let mut after_option = false;
    // Whether the last --input, --option or --question typed was an input:
    // --type and its options go on the --input right before them.
    let mut after_input = false;
    // The inputs that already have a --type, by question and input.
    let mut typed: Vec<(usize, usize)> = Vec::new();
    for (_, part) in parts {
        if let Part::Kind(_) | Part::Setting(..) = part {
            let at = asks
                .len()
                .checked_sub(1)
                .filter(|_| after_input)
                .and_then(|q| Some((q, asks[q].inputs.len().checked_sub(1)?)));
            let Some((q, i)) = at else {
                let flag = match &part {
                    Part::Setting(flag, _) => flag,
                    _ => "--type",
                };
                anyhow::bail!("crew ask: {flag} goes right after the --input it sets");
            };
            let spec = &mut asks[q].input_specs[i];
            match part {
                Part::Kind(raw) => {
                    let Some(kind) = protocol::FieldKind::parse(&raw) else {
                        let kinds: Vec<&str> = protocol::FieldKind::ALL.iter().map(|k| k.name()).collect();
                        anyhow::bail!(
                            "crew ask: --type {raw} is not a kind; use one of {}",
                            kinds.join(", ")
                        );
                    };
                    if typed.contains(&(q, i)) {
                        anyhow::bail!("crew ask: an input takes one --type; {raw} is a second one");
                    }
                    typed.push((q, i));
                    spec.kind = kind;
                }
                Part::Setting(flag, None) => match flag {
                    "--ticks" => spec.ticks = true,
                    "--many" => spec.many = true,
                    _ => spec.groups = true,
                },
                Part::Setting(flag, Some(raw)) => {
                    let v = raw.trim().to_string();
                    if v.is_empty() {
                        anyhow::bail!("crew ask: {flag} needs a value");
                    }
                    if flag == "--item" {
                        spec.items.push(v);
                        continue;
                    }
                    if flag == "--step" {
                        let Some(step) = v.parse::<f64>().ok().filter(|s| s.is_finite()) else {
                            anyhow::bail!("crew ask: --step {v} is not a number");
                        };
                        if spec.step.replace(step).is_some() {
                            anyhow::bail!("crew ask: an input takes one --step; {v} is a second one");
                        }
                        continue;
                    }
                    let slot = match flag {
                        "--min" => &mut spec.min,
                        "--max" => &mut spec.max,
                        "--unit" => &mut spec.unit,
                        "--default" => &mut spec.default_value,
                        "--left" => &mut spec.left,
                        "--right" => &mut spec.right,
                        _ => &mut spec.accept,
                    };
                    if slot.replace(v.clone()).is_some() {
                        anyhow::bail!("crew ask: an input takes one {flag}; {v} is a second one");
                    }
                }
                _ => unreachable!(),
            }
            continue;
        }
        if let Part::Recommended = part {
            let option = asks
                .last()
                .filter(|a| after_option && !a.options.is_empty())
                .map(|a| a.options.len() - 1);
            let Some(option) = option else {
                anyhow::bail!("crew ask: --recommended goes right after the --option it marks");
            };
            let ask = asks.last_mut().expect("one ask");
            if !ask.recommended.contains(&option) {
                ask.recommended.push(option);
            }
            continue;
        }
        if let Part::Field(raw) = part {
            let option = asks
                .last()
                .filter(|a| after_option && !after_input && !a.options.is_empty())
                .map(|a| a.options.len() - 1);
            let Some(option) = option else {
                anyhow::bail!("crew ask: --field goes right after the --option it describes");
            };
            let Some((key, value)) = raw
                .split_once('=')
                .map(|(k, v)| (k.trim(), v.trim()))
                .filter(|(k, v)| !k.is_empty() && !v.is_empty())
            else {
                anyhow::bail!("crew ask: --field {raw} needs key=value, e.g. --field \"비용=하루\"");
            };
            let ask = asks.last_mut().expect("one ask");
            if ask.option_fields.iter().any(|f| f.option == option && f.key == key) {
                anyhow::bail!("crew ask: an option takes one --field {key}; {raw} is a second one");
            }
            ask.option_fields.push(protocol::AskOptionField {
                option,
                key: key.to_string(),
                value: value.to_string(),
            });
            continue;
        }
        if let Part::If(raw) = part {
            if asks.is_empty() {
                asks.push(AskQuestion::default());
            }
            let at = asks.len();
            let Some((n, labels)) = raw.split_once('=') else {
                anyhow::bail!("crew ask: --if {raw} needs N=label, e.g. --if \"1=네\"");
            };
            let n = n.trim();
            let Some(q) = n.parse::<usize>().ok().and_then(|n| n.checked_sub(1)) else {
                anyhow::bail!("crew ask: --if {raw}: {n} is not a question number; they count from 1");
            };
            if q + 1 >= at {
                anyhow::bail!("crew ask: --if {raw} is on question {at}; it can only follow an earlier question");
            }
            let options = &asks[q].options;
            if options.is_empty() {
                anyhow::bail!("crew ask: --if {raw}: question {n} has no --option to follow");
            }
            let mut any: Vec<String> = Vec::new();
            for want in labels.split(',').map(str::trim).filter(|l| !l.is_empty()) {
                let label = options
                    .iter()
                    .find_map(|o| choice::option_label(o).filter(|l| l == want || o.trim() == want));
                let Some(label) = label else {
                    anyhow::bail!("crew ask: --if {raw}: {want} is not an option of question {n}");
                };
                if !any.contains(&label) {
                    any.push(label);
                }
            }
            if any.is_empty() {
                anyhow::bail!("crew ask: --if {raw} needs N=label, e.g. --if \"1=네\"");
            }
            asks[at - 1].when.push(protocol::Condition { q, any });
            continue;
        }
        if let Part::Optional = part {
            if asks.is_empty() {
                asks.push(AskQuestion::default());
            }
            let ask = asks.last_mut().expect("one ask");
            match ask.input_specs.last_mut().filter(|_| after_input) {
                Some(spec) if spec.required => {
                    anyhow::bail!("crew ask: an --input is --optional or --required, not both")
                }
                Some(spec) => spec.optional = true,
                None => ask.optional = true,
            }
            continue;
        }
        if let Part::Required = part {
            let Some(spec) = asks.last_mut().and_then(|a| a.input_specs.last_mut()).filter(|_| after_input) else {
                anyhow::bail!("crew ask: --required goes right after the --input it makes required");
            };
            if spec.optional {
                anyhow::bail!("crew ask: an --input is --optional or --required, not both");
            }
            spec.required = true;
            continue;
        }
        if let Part::Image(src) = part {
            let Some(ask) = asks.last_mut() else {
                anyhow::bail!("crew ask: --image {src} comes before any --question or --option");
            };
            let option = (after_option && !ask.options.is_empty()).then(|| ask.options.len() - 1);
            if option.is_some_and(|o| ask.images.iter().any(|i| i.option == Some(o))) {
                anyhow::bail!("crew ask: an option takes one --image; {src} is a second one");
            }
            if option.is_none()
                && ask.images.iter().filter(|i| i.option.is_none()).count() >= crate::ask_images::MAX_PER_QUESTION
            {
                anyhow::bail!(
                    "crew ask: a question takes at most {} pictures",
                    crate::ask_images::MAX_PER_QUESTION
                );
            }
            ask.images.push(AskImage { option, src });
            continue;
        }
        if let Part::Question(q) = part {
            after_option = false;
            after_input = false;
            // Flags typed before the first question belong to it.
            if asks.len() == 1 && asks[0].question.is_empty() {
                asks[0].question = q;
            } else {
                asks.push(AskQuestion {
                    question: q,
                    ..AskQuestion::default()
                });
            }
            continue;
        }
        if asks.is_empty() {
            asks.push(AskQuestion::default());
        }
        let ask = asks.last_mut().expect("one ask");
        match part {
            Part::Option(v) => {
                after_option = true;
                after_input = false;
                ask.options.push(v)
            }
            Part::Input(v) => {
                after_input = true;
                ask.inputs.push(v);
                ask.input_specs.push(protocol::InputSpec::default());
            }
            Part::Hint(v) => ask.hint = empty_to_none(v),
            Part::Multi => ask.multi = true,
            Part::Question(_)
            | Part::Image(_)
            | Part::Recommended
            | Part::Optional
            | Part::Required
            | Part::Field(_)
            | Part::If(_)
            | Part::Kind(_)
            | Part::Setting(..) => unreachable!(),
        }
    }
    for ask in &mut asks {
        for (raw, spec) in ask.inputs.iter().zip(&ask.input_specs) {
            if let Err(why) = choice::check_input(spec) {
                anyhow::bail!("crew ask: {why} (--input {})", raw.trim());
            }
        }
        // Plain text everywhere: the request an older daemon reads.
        if ask.input_specs.iter().all(protocol::InputSpec::is_plain) {
            ask.input_specs.clear();
        }
    }

    let mut rest: Vec<String> = m
        .get_many::<String>("rest")
        .into_iter()
        .flatten()
        .cloned()
        .collect();
    let multi = take_late_multi(&mut rest);
    if let Some(flag) = rest.iter().find(|a| looks_like_flag(a)) {
        anyhow::bail!("{}", stray_ask_flag(flag));
    }
    if !rest.is_empty() || multi {
        if asks.is_empty() {
            asks.push(AskQuestion::default());
        }
        let ask = if asks[0].question.trim().is_empty() {
            &mut asks[0]
        } else {
            asks.last_mut().expect("one ask")
        };
        if ask.question.trim().is_empty() && !rest.is_empty() {
            ask.question = rest.remove(0);
        }
        ask.options.extend(rest);
        ask.multi |= multi;
    }
    if asks.is_empty() || asks.iter().any(|a| a.question.trim().is_empty()) {
        anyhow::bail!("ask needs a question");
    }
    Ok(asks)
}

/// `crew ask "Q" A B --multi`: after the first plain argument clap keeps the
/// flag as one more option, so it is taken back out here.
fn take_late_multi(rest: &mut Vec<String>) -> bool {
    let before = rest.len();
    rest.retain(|a| a != "--multi");
    rest.len() != before
}

/// clap hands `crew ask` any flag it does not know as one more plain
/// argument, and the older form would have shown it as an option on the card
/// (`--timeout 600` became options "--timeout" and "600"). A negative number
/// such as `-1` is still a plain option.
fn looks_like_flag(arg: &str) -> bool {
    match arg.strip_prefix('-') {
        Some(after) => after
            .trim_start_matches('-')
            .starts_with(|c: char| c.is_ascii_alphabetic()),
        None => false,
    }
}

fn stray_ask_flag(arg: &str) -> String {
    let flag = arg.split('=').next().unwrap_or(arg);
    match flag {
        "-q" | "--question" | "-o" | "--option" | "-i" | "--input" | "--hint" | "--image" | "--recommended"
        | "--type" | "--min" | "--max" | "--step" | "--unit" | "--default" | "--left" | "--right" | "--ticks"
        | "--accept" | "--many" | "--groups" | "--item" | "--title" | "--about"
        | "--optional" | "--required" | "--field" | "--if" => format!(
            "crew ask: {flag} came after a plain argument; pass the question with --question too"
        ),
        _ if flag.contains("timeout") || flag.contains("time-limit") => {
            format!("crew ask has no {flag} flag; set the time limit on your shell tool instead")
        }
        _ => format!("crew ask has no {flag} flag"),
    }
}

fn run_tell(
    to: String,
    from: Option<String>,
    now: bool,
    fyi: bool,
    summary: Option<String>,
    message: Vec<String>,
) -> anyhow::Result<()> {
    connect_for_tell()?;
    let from = client::tell_from(from);
    let to = to.trim().to_string();
    if to.is_empty() {
        anyhow::bail!("tell needs a recipient");
    }
    // `crew memory` and `crew share` read a heredoc, and bots hand `crew tell`
    // one too. Without this the message came out empty.
    let text = args_or_stdin(message, "tell")?;
    let text = text.trim_end_matches('\n').to_string();
    if text.trim().is_empty() {
        anyhow::bail!("tell needs a message");
    }
    let summary = summary.and_then(|s| {
        let s = s.trim().to_string();
        (!s.is_empty()).then_some(s)
    });
    client::print_event(client::rpc(Request::Tell {
        from,
        to,
        text,
        now,
        fyi,
        summary,
    })?)
}


fn apply_agent_set(
    agent: &mut AgentConfig,
    model: Option<String>,
    effort: Option<Effort>,
    unset_model: bool,
    unset_effort: bool,
    title: Option<String>,
    description: Option<String>,
    role: Option<String>,
    unset_title: bool,
    unset_description: bool,
    unset_role: bool,
    avatar: Option<String>,
    unset_avatar: bool,
    shape: Option<AvatarShape>,
    color: Option<String>,
    name: Option<String>,
    cwd: Option<String>,
    unset_cwd: bool,
) -> anyhow::Result<()> {
    if unset_model {
        agent.model = None;
    } else if let Some(model) = model {
        agent.model = empty_to_none(model);
    }
    if unset_effort {
        agent.effort = None;
    } else if let Some(effort) = effort {
        agent.effort = Some(effort);
    }
    if unset_title {
        agent.title = None;
    } else if let Some(title) = title {
        agent.title = empty_to_none(title);
    }
    if unset_description {
        agent.description = None;
    } else if let Some(description) = description {
        agent.description = empty_to_none(description);
    }
    if unset_role {
        agent.role = None;
    } else if let Some(role) = role {
        agent.role = empty_to_none(role);
    }
    if let Some(shape) = shape {
        agent.avatar_shape = Some(shape);
    }
    if let Some(color) = color {
        agent.avatar_color = Some(parse_hex_color(&color)?);
    }
    if let Some(name) = name {
        let name = name.trim();
        if !name.is_empty() {
            agent.name = name.to_string();
        }
    }
    if unset_cwd {
        agent.cwd = None;
    } else if let Some(cwd) = cwd {
        agent.cwd = empty_to_none(cwd);
    }
    crate::avatar::apply(agent, avatar, unset_avatar)?;
    Ok(())
}

fn run_routine(cmd: RoutineCmd) -> anyhow::Result<()> {
    let agent = match cmd {
        RoutineCmd::List { agent } => {
            let agent = agent.and_then(empty_to_none).or_else(session_agent_id);
            return print_routine_list(agent.as_deref());
        }
        RoutineCmd::Add {
            agent,
            name,
            schedule,
            prompt,
            skip_if_running,
        } => {
            let agent = require_agent_id(agent, "routine add")?;
            let (name, schedule, prompt) =
                crate::nl_routine::resolve_routine_fields(name, schedule, prompt)?;
            if paths::is_socket_live() {
                routine_rpc(Request::AddRoutine {
                    agent: agent.clone(),
                    name,
                    schedule,
                    prompt,
                    skip_if_running,
                })?;
            } else {
                add_offline_routine(&agent, name, schedule, prompt, skip_if_running)?;
            }
            agent
        }
        RoutineCmd::Edit {
            target,
            name,
            schedule,
            prompt,
            skip_if_running,
        } => {
            let (agent, key) = target.resolve("routine edit")?;
            if name.is_none() && schedule.is_none() && prompt.is_none() && skip_if_running.is_none() {
                anyhow::bail!("routine edit needs --name, --schedule, --prompt, or --skip-if-running");
            }
            if paths::is_socket_live() {
                routine_rpc(Request::EditRoutine {
                    agent: agent.clone(),
                    key,
                    name,
                    schedule,
                    prompt,
                    skip_if_running,
                })?;
            } else {
                mutate_offline_routine(&agent, &key, |routines, idx| {
                    routines[idx].edit(name, schedule, prompt)?;
                    if let Some(skip) = skip_if_running {
                        routines[idx].skip_if_running = skip;
                    }
                    Ok(())
                })?;
            }
            agent
        }
        RoutineCmd::Remove(target) => {
            let (agent, key) = target.resolve("routine remove")?;
            if paths::is_socket_live() {
                routine_rpc(Request::RemoveRoutine {
                    agent: agent.clone(),
                    key,
                })?;
            } else {
                mutate_offline_routine(&agent, &key, |routines, idx| {
                    routines.remove(idx);
                    Ok(())
                })?;
            }
            agent
        }
        RoutineCmd::Pause(target) => {
            let (agent, key) = target.resolve("routine pause")?;
            set_routine_enabled(&agent, key, false)?;
            agent
        }
        RoutineCmd::Resume(target) => {
            let (agent, key) = target.resolve("routine resume")?;
            set_routine_enabled(&agent, key, true)?;
            agent
        }
        RoutineCmd::Run(target) => {
            let (agent, key) = target.resolve("routine run")?;
            client::ensure_daemon()?;
            return match client::rpc(Request::RunRoutine { agent, key })? {
                Event::Error { message } => anyhow::bail!("{message}"),
                ev => client::print_event(ev),
            };
        }
    };
    // The caller is often a bot in chat. A bare "ok" let it report a schedule
    // it never saw; the saved row and its next run let a misread show.
    print_routine_list(Some(&agent))
}

// From agents.json, not the daemon's List: the daemon writes the file before
// it answers a change, and List leaves out a bot whose session never started,
// so a saved change on that bot read back as "unknown bot".
fn print_routine_list(agent: Option<&str>) -> anyhow::Result<()> {
    let cfg = Config::load()?;
    client::print_routines_from_config(&cfg.agents, agent)
}

fn routine_rpc(req: Request) -> anyhow::Result<()> {
    match client::rpc(req)? {
        Event::Error { message } => anyhow::bail!("{message}"),
        _ => Ok(()),
    }
}

fn set_routine_enabled(agent: &str, key: String, enabled: bool) -> anyhow::Result<()> {
    if paths::is_socket_live() {
        routine_rpc(Request::SetRoutineEnabled {
            agent: agent.to_string(),
            key,
            enabled,
            notify: false,
        })
    } else {
        mutate_offline_routine(agent, &key, |routines, idx| {
            routines[idx].enabled = enabled;
            Ok(())
        })
    }
}

fn list_groups_cmd() -> anyhow::Result<()> {
    let groups = groups::load()?;
    let shown: Vec<&groups::SidebarGroup> = groups
        .iter()
        .filter(|g| g.id != groups::UNGROUPED_ID)
        .collect();
    // A bot archived on its own is no group.
    let mut archived = group_archive::load();
    archived.retain(|g| g.solo.is_none());
    if shown.is_empty() && archived.is_empty() {
        println!("(no groups)");
        return Ok(());
    }
    for g in shown {
        println!("{}\t{}\t{}", g.id, g.name, bot_ids(&g.items));
    }
    // Put away with their bots: `crew group restore <id>` brings them back.
    for g in archived {
        println!("{}\t{}\t{}\tarchived", g.group.id, g.group.name, bot_ids(&g.group.items));
    }
    Ok(())
}

/// `crew group archive|restore <id>`, answered by the daemon, which holds the bots.
fn group_archive_cmd(action: &str, id: String, stop: bool) -> anyhow::Result<()> {
    let id = id.trim().to_string();
    if id.is_empty() {
        anyhow::bail!("group id is empty");
    }
    client::ensure_daemon()?;
    match client::rpc(Request::GroupArchive {
        action: action.to_string(),
        id,
        stop,
        slot: None,
    })? {
        Event::GroupArchive { info } => {
            let bots = info.get("bots").and_then(|v| v.as_u64()).unwrap_or(0);
            println!("ok {action} {bots} bots");
            Ok(())
        }
        Event::Error { message } => anyhow::bail!(message),
        ev @ Event::Pending { .. } => client::print_event(ev),
        _ => anyhow::bail!("unexpected daemon response"),
    }
}

/// `--group`, else the group the calling bot sits in.
fn memory_group_id(explicit: Option<String>) -> anyhow::Result<String> {
    let groups = groups::load()?;
    if let Some(id) = explicit.and_then(empty_to_none) {
        if !groups.iter().any(|g| g.id == id && g.id != groups::UNGROUPED_ID) {
            anyhow::bail!("unknown group {id}");
        }
        return Ok(id);
    }
    let agent = session_agent_id()
        .ok_or_else(|| anyhow::anyhow!("group memory needs --group (or CREW_AGENT_ID)"))?;
    groups::group_of(&groups, &agent)
        .map(|g| g.id.clone())
        .ok_or_else(|| anyhow::anyhow!("{agent} is in no group; pass --group"))
}

fn group_memory_cmd(group: Option<String>, cmd: GroupMemoryCmd) -> anyhow::Result<()> {
    let id = memory_group_id(group)?;
    match cmd {
        GroupMemoryCmd::Show => {
            show_notes(memory::Notes::Group { group: id })
        }
        GroupMemoryCmd::Set { text } => {
            let body = memory_body(text)?;
            if body.trim().is_empty() {
                anyhow::bail!("group memory set needs text; it replaces the group's notes");
            }
            save_notes(memory::Notes::Group { group: id }, body, memory::Save::Set)
        }
        GroupMemoryCmd::Append { text } => {
            let body = memory_body(text)?;
            if body.trim().is_empty() {
                anyhow::bail!("group memory append needs text");
            }
            save_notes(memory::Notes::Group { group: id }, body, memory::Save::Append)
        }
    }
}

#[cfg(test)]
fn add_group_cmd(name: String, bots: Vec<String>) -> anyhow::Result<()> {
    add_group_with(name, bots, None, None, None, false)
}

/// `crew group add`: the daemon makes it, so a bot's call is checked as any
/// other request about bots is. With no daemon, it is written here, and a
/// new lead waits for the daemon. `as_bot`: a bot runs it, which the daemon
/// refuses, so it is not written past the daemon either.
fn add_group_with(
    name: String,
    bots: Vec<String>,
    folder: Option<String>,
    lead: Option<String>,
    new_lead: Option<NewBot>,
    as_bot: bool,
) -> anyhow::Result<()> {
    let name = name.trim();
    if name.is_empty() {
        anyhow::bail!("group name is empty");
    }
    let folder = folder.map(|f| f.trim().to_string()).filter(|f| !f.is_empty());
    let lead = lead.map(|l| l.trim().to_string()).filter(|l| !l.is_empty());
    if paths::is_socket_live() {
        let asked = lead.clone().or_else(|| new_lead.as_ref().map(|_| String::new()));
        return match client::rpc(Request::GroupAdd {
            name: name.to_string(),
            bots: config::unique_ids(bots),
            folder,
            lead,
            new_lead,
            worktree: None,
            memory: None,
        })? {
            ev @ Event::Group { .. } => {
                let lead = match &ev {
                    Event::Group { group } => group.lead.clone(),
                    _ => None,
                };
                // A daemon older than this command makes the group and leaves
                // the lead out: say so rather than print a plain "ok".
                let missed = match (&asked, &lead) {
                    (Some(want), Some(got)) => !want.is_empty() && want != got,
                    (Some(_), None) => true,
                    (None, _) => false,
                };
                if missed {
                    anyhow::bail!(
                        "the running Crew made the group but did not set its lead; it may be older than this command. Restart Crew, then set the lead with crew group lead."
                    );
                }
                client::print_event(ev)?;
                if let Some(lead) = lead {
                    println!("lead {lead}");
                }
                Ok(())
            }
            Event::Error { message } => anyhow::bail!(message),
            _ => anyhow::bail!("unexpected daemon response"),
        };
    }
    if as_bot {
        anyhow::bail!("Crew is not running, and a bot cannot make groups. Ask the user to make the group in the Crew window.");
    }
    if new_lead.is_some() {
        anyhow::bail!("Crew makes the new lead while it runs, and it is not running. Start it with crew daemon, then run this again.");
    }
    let cfg = Config::load()?;
    let ids = config::unique_ids(bots.into_iter().chain(lead.clone()));
    for id in &ids {
        if !config::valid_agent_id(id) {
            anyhow::bail!("{}", config::id_rule(id));
        }
        if !cfg.agents.iter().any(|a| a.id == *id) {
            anyhow::bail!("unknown bot {id}");
        }
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let created = groups::update(|groups| {
        let made = groups::add_group(groups, name, &ids, now)?;
        let g = groups.iter_mut().find(|g| g.id == made.id).expect("just made");
        g.path = folder.clone();
        g.lead = lead.clone();
        Ok(g.clone())
    })?;
    println!(
        "ok {}\t{}\t{}",
        created.id,
        created.name,
        bot_ids(&created.items)
    );
    Ok(())
}

/// `crew group lead <group> <bot|none>` or `--new`: the daemon changes it,
/// so the sub bots the old lead made go with the lead.
fn group_lead_cmd(group: String, bot: Option<String>, new: bool, new_args: NewLeadArgs) -> anyhow::Result<()> {
    let group = group.trim().to_string();
    if group.is_empty() {
        anyhow::bail!("The group id is empty. Pass one from crew group list.");
    }
    let lead = match bot.map(|b| b.trim().to_string()) {
        Some(b) if b.eq_ignore_ascii_case("none") => None,
        Some(b) if b.is_empty() => anyhow::bail!("The bot id is empty. Pass one from crew agent list, or none."),
        other => other,
    };
    // The default name is the group's own, when it can be read here.
    let shown = groups::load()
        .ok()
        .and_then(|gs| gs.into_iter().find(|g| g.id == group).map(|g| g.name))
        .unwrap_or_else(|| group.clone());
    let new_lead = new_args.into_bot(new, &shown)?;
    if !paths::is_socket_live() {
        anyhow::bail!("Crew is not running, so the lead cannot change now: its sub bots go with it. Start it with crew daemon, then run this again.");
    }
    match client::rpc(Request::GroupSetLead { group, lead, new_lead })? {
        Event::Group { group } => {
            let bots: Vec<&str> = group.items.iter().filter_map(|i| i.strip_prefix("agent:")).collect();
            println!("ok {}\t{}\t{}", group.id, group.name, bots.join(","));
            println!("lead {}", group.lead.as_deref().unwrap_or("none"));
            Ok(())
        }
        Event::Error { message } => anyhow::bail!(message),
        _ => anyhow::bail!("unexpected daemon response"),
    }
}

/// `crew group join|leave`: the daemon moves the bot, so a bot's call is
/// checked as any other request about bots is. With no daemon, it is written
/// here.
fn group_member_cmd(bot: String, group: Option<String>) -> anyhow::Result<()> {
    let bot = bot.trim().to_string();
    if bot.is_empty() {
        anyhow::bail!("The bot id is empty. Pass one from crew agent list.");
    }
    let group = group.map(|g| g.trim().to_string());
    if group.as_deref() == Some("") {
        anyhow::bail!("The group id is empty. Pass one from crew group list.");
    }
    if paths::is_socket_live() {
        return match client::rpc(Request::GroupMember {
            bot: bot.clone(),
            group,
        })? {
            ev @ Event::Group { .. } => client::print_event(ev),
            Event::Ok => {
                println!("ok {bot}");
                Ok(())
            }
            Event::Error { message } => anyhow::bail!(message),
            ev @ Event::Pending { .. } => client::print_event(ev),
            _ => anyhow::bail!("unexpected daemon response"),
        };
    }
    group_member_offline(&bot, group, session_agent_id().is_some())
}

/// `crew group join|leave` with no daemon. `as_bot`: a bot runs it, and a
/// bot's move is the daemon's to check, so it waits for one.
fn group_member_offline(bot: &str, group: Option<String>, as_bot: bool) -> anyhow::Result<()> {
    let bot = bot.to_string();
    if as_bot {
        anyhow::bail!("Crew is not running, so a bot cannot move bots now. Wait for Crew to start again, then run this again.");
    }
    if group.as_deref() == Some("mine") {
        anyhow::bail!("mine is the calling bot's group, and only a bot can use it. Pass a group id from crew group list.");
    }
    let cfg = Config::load()?;
    if !cfg.agents.iter().any(|a| a.id == bot) {
        anyhow::bail!("There is no bot {bot}. Check the id with crew agent list.");
    }
    let now = groups::update(|gs| {
        if let Some(g) = &group {
            if !gs
                .iter()
                .any(|x| x.id == *g && x.id != groups::UNGROUPED_ID)
            {
                anyhow::bail!("There is no group {g}. Check the id with crew group list.");
            }
        }
        groups::move_member(gs, &bot, group.as_deref())?;
        Ok(group
            .as_ref()
            .and_then(|g| gs.iter().find(|x| x.id == *g).cloned()))
    })?;
    match now {
        Some(g) => println!("ok {}\t{}\t{}", g.id, g.name, bot_ids(&g.items)),
        None => println!("ok {bot}"),
    }
    Ok(())
}

fn bot_ids(items: &[String]) -> String {
    items
        .iter()
        .filter_map(|item| item.strip_prefix("agent:"))
        .collect::<Vec<_>>()
        .join(",")
}

fn add_offline_routine(
    target: &str,
    name: String,
    schedule: String,
    prompt: String,
    skip_if_running: bool,
) -> anyhow::Result<()> {
    let mut routine = Routine::new(name, schedule, prompt)?;
    routine.skip_if_running = skip_if_running;
    let mut cfg = Config::load()?;
    let slot = cfg
        .agents
        .iter_mut()
        .find(|a| a.id == target)
        .ok_or_else(|| anyhow::anyhow!("unknown agent {target}"))?;
    slot.routines.push(routine);
    cfg.save()?;
    Ok(())
}

fn mutate_offline_routine(
    agent: &str,
    key: &str,
    f: impl FnOnce(&mut Vec<Routine>, usize) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let mut cfg = Config::load()?;
    let slot = cfg
        .agents
        .iter_mut()
        .find(|a| a.id == agent)
        .ok_or_else(|| anyhow::anyhow!("unknown agent {agent}"))?;
    let idx = config::find_routine_index(&slot.routines, key)
        .ok_or_else(|| anyhow::anyhow!("unknown routine {key}"))?;
    f(&mut slot.routines, idx)?;
    cfg.save()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_bot_cannot_make_change_or_remove_bots_with_no_daemon() {
        for what in ["make bots", "change another bot", "remove bots", "copy bots"] {
            let err = bot_needs_crew(true, what).unwrap_err().to_string();
            assert!(err.contains("Crew is not running") && err.contains(what), "{err}");
            assert!(bot_needs_crew(false, what).is_ok(), "the user's own command goes on");
        }
    }

    /// A sub bot with no AI named takes its maker's; anything named wins,
    /// and a bot that is not a sub bot still has to name one.
    #[test]
    fn a_sub_bot_runs_on_its_makers_ai_unless_named() {
        use super::{sub_cli, AgentCli};
        let own = || Some(AgentCli::Codex);
        assert_eq!(sub_cli(None, &[], true, own), Some(AgentCli::Codex));
        assert_eq!(sub_cli(Some(AgentCli::Claude), &[], true, own), Some(AgentCli::Claude));
        assert_eq!(sub_cli(None, &["x".to_string()], true, own), None);
        assert_eq!(sub_cli(None, &[], false, own), None);
        assert_eq!(sub_cli(None, &[], true, || None), None);
    }

    use super::*;
    use clap::Parser;

    fn parse_ok(args: &[&str]) -> Cli {
        Cli::try_parse_from(args).expect("parse")
    }

    /// `--effort` takes every name an AI's CLI uses, on `agent set` and `agent add`.
    #[test]
    fn agent_set_and_add_take_every_effort() {
        for effort in Effort::ALL {
            match parse_ok(&["crew", "agent", "set", "bot", "--effort", effort.as_str()]).cmd {
                Some(Cmd::Agent(AgentCmd::Set { effort: got, .. })) => assert_eq!(got, Some(effort)),
                _ => panic!("not agent set"),
            }
            match parse_ok(&["crew", "agent", "add", "--cli", "claude", "--effort", effort.as_str()]).cmd {
                Some(Cmd::Agent(AgentCmd::Add { effort: got, .. })) => assert_eq!(got, Some(effort)),
                _ => panic!("not agent add"),
            }
        }
        assert!(Cli::try_parse_from(["crew", "agent", "set", "bot", "--effort", "careful"]).is_err());
    }

    /// `skill edit` reads stdin only when told to with `--body -`.
    #[test]
    fn skill_edit_asks_for_new_text_with_a_dash() {
        let body = |args: &[&str]| match parse_ok(args).cmd {
            Some(Cmd::Skill(SkillCmd::Edit { body, .. })) => body,
            _ => panic!("not skill edit"),
        };
        assert_eq!(body(&["crew", "skill", "edit", "daily", "--body", "-"]).as_deref(), Some("-"));
        assert_eq!(body(&["crew", "skill", "edit", "daily", "--about", "x"]), None);
        assert!(Cli::try_parse_from(["crew", "skill", "edit", "daily", "--body", "new text"]).is_err());
    }

    /// The name comes first and is required; what it is for is optional.
    #[test]
    fn secret_request_takes_the_name_first() {
        match parse_ok(&[
            "crew", "secret", "request", "GITHUB_PW", "--about", "GitHub 비밀번호", "--user", "GITHUB_USER",
            "--domain", "github.com", "--domain", "api.github.com", "--scope", "group",
        ])
        .cmd
        {
            Some(Cmd::Secret(SecretCmd::Request { names, abouts, user, domains, scope, .. })) => {
                assert_eq!(names, vec!["GITHUB_PW".to_string()]);
                assert_eq!(abouts, vec!["GitHub 비밀번호".to_string()]);
                assert_eq!(user.as_deref(), Some("GITHUB_USER"));
                assert_eq!(domains, vec!["github.com".to_string(), "api.github.com".to_string()]);
                assert_eq!(scope.as_deref(), Some("group"));
            }
            _ => panic!("not a secret request"),
        }
        assert!(Cli::try_parse_from(["crew", "secret", "request"]).is_err());
        match parse_ok(&["crew", "secret", "request", "API_KEY", "API_SECRET", "--about", "키", "--about", "비밀"]).cmd {
            Some(Cmd::Secret(SecretCmd::Request { names, abouts, .. })) => {
                assert_eq!(names, vec!["API_KEY".to_string(), "API_SECRET".to_string()]);
                assert_eq!(abouts, vec!["키".to_string(), "비밀".to_string()]);
            }
            _ => panic!("not a secret request"),
        }
        assert!(matches!(parse_ok(&["crew", "secret", "list"]).cmd, Some(Cmd::Secret(SecretCmd::List { .. }))));
        assert!(matches!(
            parse_ok(&["crew", "secret", "forget", "TOKEN"]).cmd,
            Some(Cmd::Secret(SecretCmd::Forget { .. }))
        ));
    }

    #[test]
    fn a_secret_row_puts_the_name_first() {
        let row = secret_row(&crate::secrets::SecretInfo {
            name: "GITHUB_PW".into(),
            about: Some("GitHub 비밀번호".into()),
            scope: crate::secrets::Scope::Bot("b1".into()),
            storage: crate::secrets::Storage::Saved,
            keychain: true,
            domains: vec!["github.com".into()],
            created_at: 0,
            short: false,
            shown: None,
            account: None,
            last_activity: None,
        });
        assert_eq!(row, "GITHUB_PW · GitHub 비밀번호 · bot/b1 · kept, with a Keychain copy · github.com");
    }

    #[test]
    fn ask_close_takes_a_reason_and_optionally_an_id_or_last() {
        let parse = |args: &[&str]| {
            ask_close_command().try_get_matches_from(std::iter::once("crew ask close").chain(args.iter().copied()))
        };
        let m = parse(&["--reason", "구현이 답을 줘서 해결됨"]).unwrap();
        assert_eq!(m.get_one::<String>("reason").unwrap(), "구현이 답을 줘서 해결됨");
        assert!(m.get_one::<String>("id").is_none() && !m.get_flag("last"));
        let m = parse(&["card-1", "--reason", "해결"]).unwrap();
        assert_eq!(m.get_one::<String>("id").unwrap(), "card-1");
        assert!(parse(&["--last", "--reason", "해결"]).unwrap().get_flag("last"));
        // The reason is not optional: the card has to say why.
        assert!(parse(&[]).is_err());
        assert!(parse(&["card-1"]).is_err());
    }

    fn asks(args: &[&str]) -> anyhow::Result<Vec<AskQuestion>> {
        let m = Cli::command().try_get_matches_from(args).expect("parse");
        ask_questions(m.subcommand_matches("ask").expect("ask"))
    }

    fn ask(question: &str, options: &[&str]) -> AskQuestion {
        AskQuestion {
            question: question.into(),
            options: options.iter().map(|s| s.to_string()).collect(),
            ..AskQuestion::default()
        }
    }

    #[test]
    fn ask_flags_and_trailing_args() {
        let got = asks(&[
            "crew", "ask", "--question", "어느 쪽을 고를래?", "--option", "A", "--option", "B",
            "--option", "C",
        ])
        .unwrap();
        assert_eq!(got, vec![ask("어느 쪽을 고를래?", &["A", "B", "C"])]);

        let got = asks(&["crew", "ask", "--multi", "-q", "뭘 넣을까?", "-o", "A", "-o", "B"]).unwrap();
        assert_eq!(
            got,
            vec![AskQuestion {
                multi: true,
                ..ask("뭘 넣을까?", &["A", "B"])
            }]
        );

        let got = asks(&["crew", "ask", "뭘 넣을까?", "A", "B", "--multi"]).unwrap();
        assert_eq!(
            got,
            vec![AskQuestion {
                multi: true,
                ..ask("뭘 넣을까?", &["A", "B"])
            }]
        );

        let got = asks(&["crew", "ask", "어느 쪽을 고를래?", "A", "B", "C"]).unwrap();
        assert_eq!(got, vec![ask("어느 쪽을 고를래?", &["A", "B", "C"])]);

        let got = asks(&[
            "crew", "ask", "--question", "로그인", "--hint", "이 계정으로 로그인해주세요.",
            "--input", "아이디", "--input", "비밀번호",
        ])
        .unwrap();
        assert_eq!(
            got,
            vec![AskQuestion {
                question: "로그인".into(),
                inputs: vec!["아이디".into(), "비밀번호".into()],
                hint: Some("이 계정으로 로그인해주세요.".into()),
                ..AskQuestion::default()
            }]
        );

        assert!(asks(&["crew", "ask"]).is_err());
        assert!(asks(&["crew", "ask", "-o", "A", "-o", "B"]).is_err());
    }

    #[test]
    fn an_image_goes_on_the_option_or_question_before_it() {
        let got = asks(&[
            "crew", "ask", "-q", "숙소", "--image", "a.png", "--image", "https://x.example/b.jpg",
            "-o", "사월 호텔: 강남", "--image", "/tmp/c.webp", "-o", "누하당",
            "-q", "날짜", "--hint", "주말", "--image", "d.gif", "-o", "토", "-o", "일",
        ])
        .unwrap();
        let img = |option: Option<usize>, src: &str| AskImage { option, src: src.into() };
        assert_eq!(
            got[0].images,
            vec![img(None, "a.png"), img(None, "https://x.example/b.jpg"), img(Some(0), "/tmp/c.webp")]
        );
        assert_eq!(got[1].images, vec![img(None, "d.gif")]);

        // Nothing to go on, a second picture for one option, too many on a question.
        assert!(asks(&["crew", "ask", "--image", "a.png", "-q", "Q", "-o", "A", "-o", "B"]).is_err());
        assert!(asks(&["crew", "ask", "-q", "Q", "-o", "A", "--image", "a.png", "--image", "b.png", "-o", "B"]).is_err());
        let mut many = vec!["crew", "ask", "-q", "Q"];
        for _ in 0..7 {
            many.extend(["--image", "a.png"]);
        }
        many.extend(["-o", "A", "-o", "B"]);
        assert!(asks(&many).is_err());
    }

    #[test]
    fn a_title_and_about_belong_to_the_card_wherever_they_are_typed() {
        let card = |args: &[&str]| {
            let m = Cli::command().try_get_matches_from(args).expect("parse");
            ask_card(m.subcommand_matches("ask").expect("ask"))
        };
        let got = card(&[
            "crew", "ask", "-q", "Q", "-o", "A", "--title", " AI 한도 소진 표시 정하기 ", "-o", "B",
            "-q", "R", "-o", "x", "-o", "y", "--about", "지금은 표시가 없어요.",
        ])
        .unwrap();
        assert_eq!(got.title.as_deref(), Some("AI 한도 소진 표시 정하기"));
        assert_eq!(got.about.as_deref(), Some("지금은 표시가 없어요."));
        assert_eq!(got.questions, vec![ask("Q", &["A", "B"]), ask("R", &["x", "y"])]);
        let got = card(&["crew", "ask", "--title", "T", "-q", "Q", "-o", "A", "-o", "B"]).unwrap();
        assert_eq!((got.title.as_deref(), got.about), (Some("T"), None));

        let err = card(&["crew", "ask", "--title", "  ", "-q", "Q", "-o", "A", "-o", "B"]).unwrap_err();
        assert_eq!(err.to_string(), "crew ask: --title needs a value");
        let err = card(&["crew", "ask", "-q", "Q", "-o", "A", "-o", "B", "--about", ""]).unwrap_err();
        assert_eq!(err.to_string(), "crew ask: --about needs a value");
        // Once each.
        assert!(Cli::command()
            .try_get_matches_from(["crew", "ask", "--title", "a", "--title", "b", "-q", "Q", "-o", "A", "-o", "B"])
            .is_err());
        let err = card(&["crew", "ask", "Q", "A", "B", "--title", "T"]).unwrap_err();
        assert!(err.to_string().contains("--title came after a plain argument"), "{err}");
    }

    #[test]
    fn required_marks_the_input_before_it_and_only_an_input() {
        let got = asks(&["crew", "ask", "-q", "키?", "-o", "그대로", "-o", "새로", "-i", "새 Key ID", "--required"]).unwrap();
        assert!(got[0].input_specs[0].required && !got[0].input_specs[0].optional);
        assert!(asks(&["crew", "ask", "-q", "Q", "-o", "A", "--required"]).is_err());
        assert!(asks(&["crew", "ask", "-q", "Q", "-i", "칸", "--required", "--optional"]).is_err());
        assert!(asks(&["crew", "ask", "-q", "Q", "-i", "칸", "--optional", "--required"]).is_err());
    }

    #[test]
    fn optional_marks_the_input_before_it_or_else_the_question() {
        let got = asks(&[
            "crew", "ask", "-q", "연락처", "-i", "이메일", "-i", "메모", "--type", "long", "--optional",
            "-q", "더 할 말?", "--optional", "-o", "A", "-o", "B",
            "-q", "어느 쪽?", "-o", "A", "-o", "B", "--optional",
            "-q", "꼭", "-o", "A", "-o", "B",
        ])
        .unwrap();
        let optional: Vec<bool> = got[0].input_specs.iter().map(|s| s.optional).collect();
        assert_eq!(optional, vec![false, true]);
        assert_eq!(got[0].input_specs[1].kind, protocol::FieldKind::Long);
        let questions: Vec<bool> = got.iter().map(|a| a.optional).collect();
        assert_eq!(questions, vec![false, true, true, false]);
        // An optional text input is still sent, though it is otherwise plain.
        let got = asks(&["crew", "ask", "-q", "Q", "-i", "메모", "--optional"]).unwrap();
        assert!(got[0].input_specs[0].optional && !got[0].optional);
    }

    #[test]
    fn a_field_compares_the_option_before_it() {
        let got = asks(&[
            "crew", "ask", "-q", "어떻게 보일까요?",
            "-o", "배지만", "--field", "비용=반나절", "--recommended", "--field", " 눈에 띔 = 낮음 ",
            "-o", "배너", "--field", "비용=하루",
        ])
        .unwrap();
        let f = |option: usize, key: &str, value: &str| protocol::AskOptionField {
            option,
            key: key.into(),
            value: value.into(),
        };
        assert_eq!(got[0].option_fields, vec![f(0, "비용", "반나절"), f(0, "눈에 띔", "낮음"), f(1, "비용", "하루")]);
        assert_eq!(got[0].recommended, vec![0]);
        // A value may hold an equals sign; only the first one splits.
        let got = asks(&["crew", "ask", "-q", "Q", "-o", "A", "--field", "식=a=b", "-o", "B"]).unwrap();
        assert_eq!(got[0].option_fields, vec![f(0, "식", "a=b")]);

        assert_eq!(
            ask_err(&["crew", "ask", "-q", "Q", "--field", "비용=하루", "-o", "A", "-o", "B"]),
            "crew ask: --field goes right after the --option it describes"
        );
        assert_eq!(
            ask_err(&["crew", "ask", "-q", "Q", "-o", "A", "-i", "메모", "--field", "비용=하루"]),
            "crew ask: --field goes right after the --option it describes"
        );
        for bad in ["비용", "=하루", "비용=", " = "] {
            assert_eq!(
                ask_err(&["crew", "ask", "-q", "Q", "-o", "A", "--field", bad, "-o", "B"]),
                format!("crew ask: --field {bad} needs key=value, e.g. --field \"비용=하루\"")
            );
        }
        assert_eq!(
            ask_err(&["crew", "ask", "-q", "Q", "-o", "A", "--field", "비용=1", "--field", "비용=2", "-o", "B"]),
            "crew ask: an option takes one --field 비용; 비용=2 is a second one"
        );
    }

    #[test]
    fn if_asks_a_question_only_after_an_earlier_pick() {
        let got = asks(&[
            "crew", "ask",
            "-q", "바꿀까요?", "-o", "네: 지금 바꿈", "-o", "아니요",
            "-q", "어느 쪽으로?", "--if", "1=네", "-o", "A", "-o", "배너 (추천)", "-o", "C",
            "-q", "문구는?", "-i", "문구", "--if", "2=배너 (추천), C", "--if", "1=네: 지금 바꿈",
        ])
        .unwrap();
        let when = |q: usize, any: &[&str]| protocol::Condition { q, any: any.iter().map(|s| s.to_string()).collect() };
        assert!(got[0].when.is_empty());
        assert_eq!(got[1].when, vec![when(0, &["네"])]);
        assert_eq!(got[2].when, vec![when(1, &["배너", "C"]), when(0, &["네"])]);

        let base = ["crew", "ask", "-q", "Q1", "-o", "A", "-o", "B", "-q", "Q2", "-i", "메모", "-q", "Q3", "-o", "x", "-o", "y", "--if"];
        let err = |cond: &str| {
            let mut args = base.to_vec();
            args.push(cond);
            ask_err(&args)
        };
        assert_eq!(err("1"), "crew ask: --if 1 needs N=label, e.g. --if \"1=네\"");
        assert_eq!(err("1= , "), "crew ask: --if 1= ,  needs N=label, e.g. --if \"1=네\"");
        assert_eq!(err("0=A"), "crew ask: --if 0=A: 0 is not a question number; they count from 1");
        assert_eq!(err("one=A"), "crew ask: --if one=A: one is not a question number; they count from 1");
        assert_eq!(err("3=x"), "crew ask: --if 3=x is on question 3; it can only follow an earlier question");
        assert_eq!(err("4=x"), "crew ask: --if 4=x is on question 3; it can only follow an earlier question");
        assert_eq!(err("2=메모"), "crew ask: --if 2=메모: question 2 has no --option to follow");
        assert_eq!(err("1=A,C"), "crew ask: --if 1=A,C: C is not an option of question 1");
        assert_eq!(
            ask_err(&["crew", "ask", "--if", "1=A", "-q", "Q1", "-o", "A", "-o", "B"]),
            "crew ask: --if 1=A is on question 1; it can only follow an earlier question"
        );
    }

    #[test]
    fn recommended_marks_the_option_before_it() {
        let got = asks(&["crew", "ask", "-q", "Q", "-o", "A", "--recommended", "-o", "B", "-o", "C", "--recommended", "-q", "R", "-o", "x", "-o", "y", "--recommended"]).unwrap();
        assert_eq!(got[0].recommended, vec![0, 2]);
        assert_eq!(got[1].recommended, vec![1]);
        assert!(asks(&["crew", "ask", "-q", "Q", "--recommended", "-o", "A", "-o", "B"]).is_err());
        assert!(asks(&["crew", "ask", "--recommended", "-q", "Q", "-o", "A", "-o", "B"]).is_err());
    }

    #[test]
    fn image_paths_are_made_whole_where_ask_runs() {
        let cwd = std::path::Path::new("/work/bot");
        let absolute_c = if cfg!(windows) { "C:/tmp/c.png" } else { "/tmp/c.png" };
        let got = absolute_images(
            vec![
                AskImage { option: None, src: "shots/a.png".into() },
                AskImage { option: Some(1), src: " https://x.example/b.png ".into() },
                AskImage { option: None, src: absolute_c.into() },
            ],
            cwd,
        );
        let srcs: Vec<&str> = got.iter().map(|i| i.src.as_str()).collect();
        assert_eq!(srcs, [cwd.join("shots/a.png").to_str().unwrap(), "https://x.example/b.png", absolute_c]);
        assert_eq!(got[1].option, Some(1));
    }

    #[test]
    fn ask_refuses_a_flag_it_does_not_know() {
        let err = asks(&[
            "crew",
            "ask",
            "-q",
            "어느 쪽?",
            "-o",
            "A",
            "-o",
            "B",
            "-o",
            "C",
            "--timeout",
            "600",
        ])
        .unwrap_err()
        .to_string();
        assert_eq!(
            err,
            "crew ask has no --timeout flag; set the time limit on your shell tool instead"
        );

        let err = asks(&["crew", "ask", "어느 쪽?", "A", "B", "--timeout=600"])
            .unwrap_err()
            .to_string();
        assert!(err.contains("no --timeout flag"), "{err}");

        let err = asks(&["crew", "ask", "-q", "어느 쪽?", "-o", "A", "--verbose"])
            .unwrap_err()
            .to_string();
        assert_eq!(err, "crew ask has no --verbose flag");

        let err = asks(&["crew", "ask", "어느 쪽?", "A", "-o", "B"])
            .unwrap_err()
            .to_string();
        assert!(err.contains("-o came after a plain argument"), "{err}");

        // The older form keeps working, and a negative number is still an option.
        let got = asks(&["crew", "ask", "얼마나 바꿀까?", "-1", "+1", "--multi"]).unwrap();
        assert_eq!(
            got,
            vec![AskQuestion {
                multi: true,
                ..ask("얼마나 바꿀까?", &["-1", "+1"])
            }]
        );
    }

    #[test]
    fn ask_multi_belongs_to_its_own_question() {
        let got = asks(&[
            "crew", "ask", "-q", "1", "--multi", "-o", "A", "-o", "B", "-q", "2", "-o", "A",
            "-o", "B", "-q", "3", "-o", "A", "-o", "B", "--multi",
        ])
        .unwrap();
        let multi: Vec<bool> = got.iter().map(|a| a.multi).collect();
        assert_eq!(multi, vec![true, false, true]);
    }

    #[test]
    fn ask_takes_many_questions_in_order() {
        let got = asks(&[
            "crew", "ask",
            "-q", "9개 브랜치를 머지해도 될까요?", "-o", "네", "-o", "아니요",
            "-q", "#125~#127은 어떻게 할까요?", "--hint", "지금은 결과 없음으로 끝나요.",
            "-o", "이대로 머지", "-o", "규칙을 추정해서 넣기",
            "-q", "어느 스키마를 추가할까요?", "--multi", "-o", "48", "-o", "36", "-o", "56",
            "-q", "브랜치 이름", "-i", "이름",
        ])
        .unwrap();
        assert_eq!(
            got,
            vec![
                ask("9개 브랜치를 머지해도 될까요?", &["네", "아니요"]),
                AskQuestion {
                    hint: Some("지금은 결과 없음으로 끝나요.".into()),
                    ..ask("#125~#127은 어떻게 할까요?", &["이대로 머지", "규칙을 추정해서 넣기"])
                },
                AskQuestion {
                    multi: true,
                    ..ask("어느 스키마를 추가할까요?", &["48", "36", "56"])
                },
                AskQuestion {
                    question: "브랜치 이름".into(),
                    inputs: vec!["이름".into()],
                    ..AskQuestion::default()
                },
            ]
        );
    }

    /// The spec of each --input of the first question.
    fn specs(args: &[&str]) -> Vec<protocol::InputSpec> {
        asks(args).unwrap().remove(0).input_specs
    }

    fn ask_err(args: &[&str]) -> String {
        asks(args).unwrap_err().to_string()
    }

    #[test]
    fn ask_input_takes_each_kind() {
        use protocol::{FieldKind, InputSpec};
        for kind in FieldKind::ALL {
            let mut args = vec!["crew", "ask", "-q", "Q", "-i", "칸", "--type", kind.name()];
            match kind {
                FieldKind::Order => args.extend(["--item", "A"]),
                FieldKind::Slider => args.extend(["--min", "0", "--max", "10"]),
                _ => {}
            }
            let got = asks(&args).unwrap_or_else(|e| panic!("{}: {e}", kind.name()));
            let want = if kind.is_text() { None } else { Some(kind) };
            assert_eq!(got[0].input_specs.first().map(|s| s.kind), want, "{}", kind.name());
        }
        assert_eq!(specs(&["crew", "ask", "-q", "Q", "-i", "날", "--type", "DATE"])[0].kind, FieldKind::Date);

        assert_eq!(
            specs(&[
                "crew", "ask", "-q", "몇 명?", "-i", "인원", "--type", "number", "--min", "1", "--max", "10",
                "--step", "1", "--unit", "명", "--default", "2",
            ]),
            vec![InputSpec {
                kind: FieldKind::Number,
                min: Some("1".into()),
                max: Some("10".into()),
                step: Some(1.0),
                unit: Some("명".into()),
                default_value: Some("2".into()),
                ..InputSpec::default()
            }]
        );
        // Options may come before --type, and a negative number is a value.
        assert_eq!(
            specs(&["crew", "ask", "-q", "Q", "-i", "온도", "--min", "-5", "--max", "5", "--type", "slider",
                "--left", "춥게", "--right", "덥게", "--ticks"]),
            vec![InputSpec {
                kind: FieldKind::Slider,
                min: Some("-5".into()),
                max: Some("5".into()),
                left: Some("춥게".into()),
                right: Some("덥게".into()),
                ticks: true,
                ..InputSpec::default()
            }]
        );
        assert_eq!(
            specs(&["crew", "ask", "-q", "Q", "-i", "순서", "--type", "order", "--item", "A", "--item", "B"])[0].items,
            vec!["A", "B"]
        );
        let file = &specs(&["crew", "ask", "-q", "Q", "-i", "자료", "--type", "file", "--accept", ".pdf", "--many"])[0];
        assert_eq!((file.accept.as_deref(), file.many), (Some(".pdf"), true));
        let bot = &specs(&["crew", "ask", "-q", "Q", "-i", "담당", "--type", "bot", "--many", "--groups"])[0];
        assert!(bot.many && bot.groups);
        let range = &specs(&["crew", "ask", "-q", "Q", "-i", "기간", "--type", "daterange", "--min", "2026-12-01",
            "--default", "2026-12-24/2026-12-27"])[0];
        assert_eq!(range.default_value.as_deref(), Some("2026-12-24/2026-12-27"));
        let at = &specs(&["crew", "ask", "-q", "Q", "-i", "시각", "--type", "datetime", "--min", "2026-12-01T09:00",
            "--step", "30"])[0];
        assert_eq!((at.min.as_deref(), at.step), (Some("2026-12-01T09:00"), Some(30.0)));
        assert_eq!(
            specs(&["crew", "ask", "-q", "Q", "-i", "시간", "--type", "time", "--default", "15:30"])[0].default_value.as_deref(),
            Some("15:30")
        );
    }

    #[test]
    fn ask_type_goes_on_the_input_right_before_it() {
        use protocol::FieldKind;
        let got = asks(&[
            "crew", "ask", "-q", "Q", "-i", "이름", "-i", "날짜", "--type", "date", "--hint", "h", "-i", "메모",
            "-q", "R", "-o", "A", "-o", "B", "-i", "수", "--type", "number",
        ])
        .unwrap();
        let kinds: Vec<FieldKind> = got[0].input_specs.iter().map(|s| s.kind).collect();
        assert_eq!(kinds, [FieldKind::Text, FieldKind::Date, FieldKind::Text]);
        assert_eq!(got[1].input_specs.len(), 1);
        assert_eq!(got[1].input_specs[0].kind, FieldKind::Number);
        // Plain inputs send what an older daemon reads.
        let plain = asks(&["crew", "ask", "-q", "Q", "-i", "아이디", "-i", "비밀번호"]).unwrap();
        assert_eq!(plain[0].inputs, vec!["아이디", "비밀번호"]);
        assert!(plain[0].input_specs.is_empty());
        assert!(asks(&["crew", "ask", "-q", "Q", "-i", "이름", "--type", "text"]).unwrap()[0].input_specs.is_empty());
    }

    #[test]
    fn ask_type_and_its_options_say_what_is_wrong() {
        assert_eq!(
            ask_err(&["crew", "ask", "-q", "Q", "--type", "date", "-i", "날"]),
            "crew ask: --type goes right after the --input it sets"
        );
        assert_eq!(
            ask_err(&["crew", "ask", "-q", "Q", "-i", "날", "-o", "A", "-o", "B", "--type", "date"]),
            "crew ask: --type goes right after the --input it sets"
        );
        assert_eq!(
            ask_err(&["crew", "ask", "-q", "Q", "-i", "날", "-q", "R", "--type", "date", "-i", "x"]),
            "crew ask: --type goes right after the --input it sets"
        );
        assert_eq!(
            ask_err(&["crew", "ask", "-q", "Q", "--min", "1", "-i", "수"]),
            "crew ask: --min goes right after the --input it sets"
        );
        assert_eq!(
            ask_err(&["crew", "ask", "-q", "Q", "-o", "A", "--many", "-o", "B"]),
            "crew ask: --many goes right after the --input it sets"
        );
        let err = ask_err(&["crew", "ask", "-q", "Q", "-i", "날", "--type", "calendar"]);
        assert!(err.starts_with("crew ask: --type calendar is not a kind; use one of text, date, time,"), "{err}");
        assert!(err.ends_with("folder, bot"), "{err}");
        assert_eq!(
            ask_err(&["crew", "ask", "-q", "Q", "-i", "날", "--type", "date", "--type", "time"]),
            "crew ask: an input takes one --type; time is a second one"
        );
        assert_eq!(
            ask_err(&["crew", "ask", "-q", "Q", "-i", "수", "--type", "number", "--min", "1", "--min", "2"]),
            "crew ask: an input takes one --min; 2 is a second one"
        );
        assert_eq!(
            ask_err(&["crew", "ask", "-q", "Q", "-i", "수", "--type", "number", "--step", "x"]),
            "crew ask: --step x is not a number"
        );
        assert_eq!(
            ask_err(&["crew", "ask", "-q", "Q", "-i", "날", "--type", "date", "--unit", "일"]),
            "crew ask: --unit does not fit --type date; it goes on number or slider (--input 날)"
        );
        assert_eq!(
            ask_err(&["crew", "ask", "-q", "Q", "-i", "이름", "--min", "1"]),
            "crew ask: --min does not fit --type text; it goes on date, datetime, daterange, number or slider (--input 이름)"
        );
        let unfit: [(&[&str], &str); 12] = [
            (&["--type", "number", "--item", "A"], "--item does not fit --type number; it goes on order"),
            (&["--type", "url", "--accept", ".pdf"], "--accept does not fit --type url; it goes on file"),
            (&["--type", "folder", "--many"], "--many does not fit --type folder; it goes on file or bot"),
            (&["--type", "file", "--groups"], "--groups does not fit --type file; it goes on bot"),
            (&["--type", "number", "--left", "a"], "--left does not fit --type number; it goes on slider"),
            (&["--type", "number", "--right", "a"], "--right does not fit --type number; it goes on slider"),
            (&["--type", "number", "--ticks"], "--ticks does not fit --type number; it goes on slider"),
            (&["--type", "time", "--min", "09:00"], "--min does not fit --type time"),
            (&["--type", "date", "--step", "1"], "--step does not fit --type date; it goes on time, datetime, number or slider"),
            (&["--type", "long", "--default", "a"], "--default does not fit --type long"),
            (&["--type", "order"], "--type order needs the things to put in order: an --item for each"),
            (&["--type", "slider", "--min", "1"], "--type slider needs --min and --max"),
        ];
        for (rest, want) in unfit {
            let mut args = vec!["crew", "ask", "-q", "Q", "-i", "칸"];
            args.extend(rest);
            let err = ask_err(&args);
            assert!(err.starts_with(&format!("crew ask: {want}")), "{rest:?}: {err}");
        }
        let bad: [(&[&str], &str); 11] = [
            (&["--type", "number", "--min", "하나"], "--min 하나 is not a number"),
            (&["--type", "slider", "--min", "1", "--max", "열"], "--max 열 is not a number"),
            (&["--type", "number", "--default", "x"], "--default x is not a number"),
            (&["--type", "number", "--min", "5", "--max", "5"], "--min 5 has to be below --max 5"),
            (&["--type", "number", "--min", "1", "--max", "3", "--default", "4"], "--default 4 is outside --min and --max"),
            (&["--type", "number", "--step", "0"], "--step has to be above 0"),
            (&["--type", "date", "--min", "2026-02-30"], "--min 2026-02-30 is not a date as YYYY-MM-DD"),
            (&["--type", "date", "--min", "2026-12-10", "--max", "2026-12-01"], "--min 2026-12-10 has to be below --max 2026-12-01"),
            (&["--type", "datetime", "--default", "2026-12-01"], "--default 2026-12-01 is not a datetime as YYYY-MM-DDTHH:MM"),
            (&["--type", "time", "--default", "25:00"], "--default 25:00 is not a time as HH:MM"),
            (&["--type", "daterange", "--default", "2026-12-27/2026-12-24"], "--default 2026-12-27/2026-12-24 is not a range"),
        ];
        for (rest, want) in bad {
            let mut args = vec!["crew", "ask", "-q", "Q", "-i", "칸"];
            args.extend(rest);
            let err = ask_err(&args);
            assert!(err.starts_with(&format!("crew ask: {want}")), "{rest:?}: {err}");
        }
        assert!(ask_err(&["crew", "ask", "-q", "Q", "-i", "시각", "--type", "time", "--step", "1.5"])
            .contains("--step on a time is whole minutes"));
        // After the older form's plain arguments, clap keeps the flag as one.
        assert!(ask_err(&["crew", "ask", "어느 쪽?", "A", "B", "--type", "date"])
            .contains("--type came after a plain argument"));
        assert!(ask_err(&["crew", "ask", "어느 쪽?", "A", "B", "--ticks"])
            .contains("--ticks came after a plain argument"));
    }

    #[test]
    fn ask_help_lists_every_kind() {
        let help = Cli::command()
            .find_subcommand_mut("ask")
            .expect("ask")
            .render_long_help()
            .to_string();
        for kind in protocol::FieldKind::ALL {
            assert!(help.contains(&format!("\n  {}", kind.name())), "{} missing:\n{help}", kind.name());
        }
        for flag in ["--type", "--min", "--max", "--step", "--unit", "--default", "--left", "--right", "--ticks",
            "--accept", "--many", "--groups", "--item"] {
            assert!(help.contains(flag), "{flag}");
        }
        assert!(help.contains("attached: /path"));
    }

    /// The rules a bot reads every turn keep the card's core and point here for
    /// the rest, so everything they used to say has to be in `crew ask --help`.
    #[test]
    fn ask_help_holds_the_card_writing_the_rules_leave_out() {
        let help = Cli::command()
            .find_subcommand_mut("ask")
            .expect("ask")
            .render_long_help()
            .to_string();
        // Line breaks in the help are not part of what it says.
        let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        for phrase in [
            "The card must make sense on its own",
            "what is being decided and why",
            "--title \"어떤 기능 · 무엇을 정하는지\"",
            "Give every question a --hint of one or two lines",
            "\"label: what it leads to\"",
            "--field \"기준=값\"",
            "--if \"N=label\"",
            "--optional marks what may stay empty",
            "--required makes it a must",
            "Several decisions go on one card",
            "--image <path or https URL>",
            "to 10 MB",
            "capture a PNG headlessly first, opening no window",
            "one picture per option when they are compared",
            "A decision in words only (a name, a behavior, a number) gets no picture",
            "--recommended right after that --option",
            "A yes/no question (머지할까요?) is a pick too",
            "do not ask again",
            "The user may send a message while it is open",
            "crew ask close --reason",
            "do not carry out any option yourself",
        ] {
            assert!(flat(&help).contains(&flat(phrase)), "{phrase} is not in the help:\n{help}");
        }
    }

    #[test]
    fn agent_set_accepts_name() {
        match parse_ok(&["crew", "agent", "set", "grok", "--name", "그록봇 테스터"]).cmd {
            Some(Cmd::Agent(AgentCmd::Set { id, name, .. })) => {
                assert_eq!(id.as_deref(), Some("grok"));
                assert_eq!(name.as_deref(), Some("그록봇 테스터"));
            }
            _ => panic!("expected agent set"),
        }
    }

    #[test]
    fn agent_add_can_omit_the_id() {
        match parse_ok(&[
            "crew", "agent", "add", "--cli", "grok", "--name", "리뷰어",
        ])
        .cmd
        {
            Some(Cmd::Agent(AgentCmd::Add { id, name, cli, .. })) => {
                assert!(id.is_none());
                assert_eq!(name.as_deref(), Some("리뷰어"));
                assert_eq!(cli, Some(AgentCli::Grok));
            }
            _ => panic!("expected agent add"),
        }
        match parse_ok(&["crew", "agent", "add", "review", "--cli", "claude"]).cmd {
            Some(Cmd::Agent(AgentCmd::Add { id, cli, .. })) => {
                assert_eq!(id.as_deref(), Some("review"));
                assert_eq!(cli, Some(AgentCli::Claude));
            }
            _ => panic!("expected agent add"),
        }
    }

    #[test]
    fn agent_add_takes_a_group_and_a_sub_bot_job() {
        match parse_ok(&[
            "crew", "agent", "add", "--sub", "--name", "API 조사", "--task", "문서 읽기", "--group", "mine", "--cli",
            "claude",
        ])
        .cmd
        {
            Some(Cmd::Agent(AgentCmd::Add { group, sub, task, .. })) => {
                assert_eq!(group.as_deref(), Some("mine"));
                assert!(sub);
                assert_eq!(task.as_deref(), Some("문서 읽기"));
            }
            _ => panic!("expected agent add"),
        }
        match parse_ok(&["crew", "agent", "add", "x", "--cli", "grok"]).cmd {
            Some(Cmd::Agent(AgentCmd::Add { group, sub, task, members, .. })) => {
                assert!(group.is_none() && !sub && task.is_none() && members.is_empty());
            }
            _ => panic!("expected agent add"),
        }
        match parse_ok(&[
            "crew", "agent", "add", "--sub", "--member", "조사|문서를 읽어요|claude", "--member",
            "정리 | 결과를 정리해요 | codex | | low",
        ])
        .cmd
        {
            Some(Cmd::Agent(AgentCmd::Add { sub, members, name, task, cli, .. })) => {
                assert!(sub && name.is_none() && task.is_none() && cli.is_none());
                assert_eq!(
                    members,
                    vec!["조사|문서를 읽어요|claude".to_string(), "정리 | 결과를 정리해요 | codex | | low".into()]
                );
            }
            _ => panic!("expected agent add"),
        }
        let parsed = parse_sub_member("정리 | 결과를 정리해요 | codex | | low").unwrap();
        assert_eq!(
            (parsed.name.as_str(), parsed.task.as_str(), parsed.cli.as_str(), parsed.model, parsed.effort),
            ("정리", "결과를 정리해요", "codex", None, Some(Effort::Low))
        );
        assert!(parse_sub_member("조사|일").is_err());
        assert!(Cli::try_parse_from(["crew", "agent", "add", "--member", "조사|일|claude"]).is_err());
        assert!(Cli::try_parse_from(["crew", "agent", "add", "--sub", "--member", "조사|일|claude", "--name", "다른"]).is_err());
        assert!(matches!(parse_ok(&["crew", "agent", "list"]).cmd, Some(Cmd::Agent(AgentCmd::List { json: false }))));
        assert!(matches!(
            parse_ok(&["crew", "agent", "list", "--json"]).cmd,
            Some(Cmd::Agent(AgentCmd::List { json: true }))
        ));
        match parse_ok(&["crew", "group", "join", "g1", "kid"]).cmd {
            Some(Cmd::Group(GroupCmd::Join { group, bot })) => assert_eq!((group.as_str(), bot.as_str()), ("g1", "kid")),
            _ => panic!("expected group join"),
        }
        match parse_ok(&["crew", "group", "leave", "kid"]).cmd {
            Some(Cmd::Group(GroupCmd::Leave { bot })) => assert_eq!(bot, "kid"),
            _ => panic!("expected group leave"),
        }
    }

    #[test]
    fn a_custom_bot_keeps_the_name_when_cmd_comes_last() {
        match parse_ok(&[
            "crew",
            "agent",
            "add",
            "--headless",
            "--name",
            "내 봇",
            "--cmd",
            "my-ai",
            "--print",
        ])
        .cmd
        {
            Some(Cmd::Agent(AgentCmd::Add {
                id,
                name,
                cmd,
                headless,
                ..
            })) => {
                assert!(id.is_none());
                assert_eq!(name.as_deref(), Some("내 봇"));
                assert_eq!(cmd, vec!["my-ai".to_string(), "--print".into()]);
                assert!(headless);
            }
            _ => panic!("expected agent add"),
        }
    }

    #[test]
    fn group_add_flags() {
        match parse_ok(&[
            "crew", "group", "add", "--name", "리뷰", "--bot", "review", "--bot", "impl",
        ])
        .cmd
        {
            Some(Cmd::Group(GroupCmd::Add { name, bots, .. })) => {
                assert_eq!(name, "리뷰");
                assert_eq!(bots, vec!["review", "impl"]);
            }
            _ => panic!("expected group add"),
        }
    }

    #[test]
    fn group_lead_and_team_flags() {
        let _home = crate::paths::testing::temp_home("main");
        match parse_ok(&[
            "crew", "group", "add", "--name", "작업", "--folder", "~/w", "--new-lead", "--lead-name", "대표", "--cli", "codex",
            "--effort", "low",
        ])
        .cmd
        {
            Some(Cmd::Group(GroupCmd::Add { name, folder, lead, new_lead, new, .. })) => {
                assert_eq!((name.as_str(), folder.as_deref(), lead, new_lead), ("작업", Some("~/w"), None, true));
                let bot = new.into_bot(true, "작업").unwrap().unwrap();
                assert_eq!(bot.name, "대표");
                assert_eq!(bot.cmd, AgentCli::Codex.default_cmd());
                assert_eq!(bot.effort, Some(Effort::Low));
                assert!(bot.id.is_empty());
            }
            _ => panic!("expected group add"),
        }
        match parse_ok(&["crew", "group", "add", "--name", "작업", "--lead", "review"]).cmd {
            Some(Cmd::Group(GroupCmd::Add { lead, new_lead, new, .. })) => {
                assert_eq!((lead.as_deref(), new_lead), (Some("review"), false));
                assert!(new.into_bot(false, "작업").unwrap().is_none());
            }
            _ => panic!("expected group add"),
        }
        assert!(Cli::try_parse_from(["crew", "group", "add", "--name", "x", "--lead", "a", "--new-lead"]).is_err());
        // The new lead's flags without it are a mistake, said so.
        match parse_ok(&["crew", "group", "add", "--name", "x", "--cli", "claude"]).cmd {
            Some(Cmd::Group(GroupCmd::Add { new_lead, new, .. })) => assert!(new.into_bot(new_lead, "x").is_err()),
            _ => panic!("expected group add"),
        }
        match parse_ok(&["crew", "group", "add", "--name", "x", "--new-lead", "--cli", "claude"]).cmd {
            Some(Cmd::Group(GroupCmd::Add { new_lead, new, .. })) => {
                let name = new.into_bot(new_lead, "x").unwrap().unwrap().name;
                assert!(name == "x 대표" || name == "x lead", "{name}");
            }
            _ => panic!("expected group add"),
        }
        match parse_ok(&["crew", "group", "lead", "g1", "none"]).cmd {
            Some(Cmd::Group(GroupCmd::Lead { group, bot, new, .. })) => {
                assert_eq!((group.as_str(), bot.as_deref(), new), ("g1", Some("none"), false));
            }
            _ => panic!("expected group lead"),
        }
        match parse_ok(&["crew", "group", "lead", "mine", "--new", "--lead-name", "새 대표", "--cli", "claude"]).cmd {
            Some(Cmd::Group(GroupCmd::Lead { bot, new, new_args, .. })) => {
                assert_eq!((bot, new), (None, true));
                assert_eq!(new_args.into_bot(true, "g").unwrap().unwrap().name, "새 대표");
            }
            _ => panic!("expected group lead"),
        }
        assert!(Cli::try_parse_from(["crew", "group", "lead", "g1"]).is_err(), "a bot, none or --new");
        assert!(Cli::try_parse_from(["crew", "group", "lead", "g1", "a", "--new"]).is_err());
        match parse_ok(&["crew", "team", "propose", "--member", "리뷰어|PR을 리뷰해요|claude", "--member", "코더 | 기능 | codex | | high"]).cmd {
            Some(Cmd::Team(TeamCmd::Propose { members, json, template })) => {
                assert!(json.is_none() && template.is_none());
                let got: Vec<TeamMember> = members.iter().map(|m| parse_member(m).unwrap()).collect();
                assert_eq!(got[0], TeamMember { name: "리뷰어".into(), role: "PR을 리뷰해요".into(), cli: "claude".into(), model: None, effort: None });
                assert_eq!(got[1], TeamMember { name: "코더".into(), role: "기능".into(), cli: "codex".into(), model: None, effort: Some(Effort::High) });
            }
            _ => panic!("expected team propose"),
        }
        assert!(parse_member("이름|역할").is_err());
        assert!(parse_member("a|b|c|d|e|f").is_err());
        assert!(parse_member("a|b|claude|opus|careful").is_err());
        assert_eq!(parse_member("a|b|claude|opus").unwrap().model.as_deref(), Some("opus"));
    }

    /// `crew team templates` lists what a lead may offer, `--template` turns
    /// one into its members (by id or name), and one that does not fit on a
    /// card, or is not there, is refused with what to do.
    #[test]
    fn team_templates_and_propose_by_template() {
        match parse_ok(&["crew", "team", "propose", "--template", "crew-dev"]).cmd {
            Some(Cmd::Team(TeamCmd::Propose { members, json, template })) => {
                assert!(members.is_empty() && json.is_none());
                assert_eq!(template.as_deref(), Some("crew-dev"));
            }
            _ => panic!("expected team propose"),
        }
        assert!(Cli::try_parse_from(["crew", "team", "propose", "--template", "crew-dev", "--member", "a|b|claude"]).is_err());
        match parse_ok(&["crew", "team", "templates", "--json"]).cmd {
            Some(Cmd::Team(TeamCmd::Templates { json })) => assert!(json),
            _ => panic!("expected team templates"),
        }
        paths::testing::with_home("team-templates", || {
            let offers = templates::team_offers(false);
            let by_id = template_members("crew-dev", false).unwrap();
            assert_eq!(by_id, offers[0].members);
            assert_eq!(template_members(" 개발 팀 ", false).unwrap(), by_id, "by name");
            assert_eq!(template_members("Dev team", true).unwrap().len(), 3);
            let big = template_members("crew-ops", false).unwrap_err().to_string();
            assert!(big.contains("7명") && big.contains("--member"), "{big}");
            assert!(template_members("nope", false).unwrap_err().to_string().contains("crew team templates"));

            // Two of the user's with one name: the id picks.
            for _ in 0..2 {
                templates::save(templates::Template { id: String::new(), name: "둘".into(), description: String::new(), bots: vec![], lead: None, memory: String::new(), worktree: true, builtin: false }).unwrap();
            }
            assert!(template_members("둘", false).unwrap_err().to_string().contains("여럿"));
            let mut broken = templates::save(templates::Template { id: String::new(), name: "빈 역할".into(), description: String::new(), bots: vec![], lead: None, memory: String::new(), worktree: true, builtin: false }).unwrap();
            broken.bots.push(templates::TemplateBot { name: "a".into(), role: String::new(), cli: "claude".into(), model: String::new(), tier: templates::Tier::Normal, effort: String::new(), shape: None });
            templates::save(broken).unwrap();
            assert!(template_members("빈 역할", false).unwrap_err().to_string().contains("--member"));

            let offers: Vec<templates::TeamOffer> =
                templates::list(false).iter().take(4).map(|t| templates::team_offer(t, false, &templates::ALL_CLIS)).collect();
            let text = templates_text(&offers);
            assert!(text.starts_with("crew-dev\t개발 팀\t개발자, 주니어 개발자, 디버거로 3명이에요.\n"), "{text}");
            assert!(text.contains("  개발자|맡은 기능을 구현하고 테스트까지 돌려요.|claude|opus|high\n"), "{text}");
            assert!(text.contains("  주니어 개발자|작고 분명한 일을 빠르게 처리해요.|grok||medium\n"), "{text}");
            assert!(text.contains("crew-ops\t복잡한 업무\t"), "{text}");
            assert!(text.lines().any(|l| l.starts_with("crew-ops") && l.ends_with("(not offerable as it is)")), "{text}");
            let json: serde_json::Value = serde_json::to_value(&offers).unwrap();
            assert_eq!(json[0]["id"], "crew-dev");
            assert_eq!(json[0]["fits"], true);
            assert_eq!(json[0]["members"][0]["model"], "opus");
            assert_eq!(json[0]["members"][1].get("model"), None, "no model: the AI's default");
            assert_eq!(json[3]["fits"], false);
        });
    }

    #[test]
    fn group_archive_and_restore_take_a_group_id() {
        match parse_ok(&["crew", "group", "archive", "g1", "--stop"]).cmd {
            Some(Cmd::Group(GroupCmd::Archive { id, stop })) => {
                assert_eq!((id.as_str(), stop), ("g1", true));
            }
            _ => panic!("expected group archive"),
        }
        match parse_ok(&["crew", "group", "archive", "g1"]).cmd {
            Some(Cmd::Group(GroupCmd::Archive { stop, .. })) => assert!(!stop),
            _ => panic!("expected group archive"),
        }
        match parse_ok(&["crew", "group", "restore", "g1"]).cmd {
            Some(Cmd::Group(GroupCmd::Restore { id })) => assert_eq!(id, "g1"),
            _ => panic!("expected group restore"),
        }
    }

    /// Bots may run these, but they are not in what `crew group --help` tells.
    #[test]
    fn group_archive_stays_out_of_the_help() {
        use clap::CommandFactory;
        let mut cmd = Cli::command();
        let group = cmd.find_subcommand_mut("group").expect("group");
        let help = group.render_help().to_string();
        assert!(help.contains("add"), "{help}");
        assert!(!help.contains("archive") && !help.contains("restore"), "{help}");
    }

    #[test]
    fn group_memory_flags() {
        match parse_ok(&["crew", "group", "memory", "append", "--group", "g1", "ship", "it"]).cmd {
            Some(Cmd::Group(GroupCmd::Memory {
                group,
                cmd: GroupMemoryCmd::Append { text },
            })) => {
                assert_eq!(group.as_deref(), Some("g1"));
                assert_eq!(text, vec!["ship", "it"]);
            }
            _ => panic!("expected group memory append"),
        }
        match parse_ok(&["crew", "group", "memory", "show"]).cmd {
            Some(Cmd::Group(GroupCmd::Memory {
                group: None,
                cmd: GroupMemoryCmd::Show,
            })) => {}
            _ => panic!("expected group memory show"),
        }
    }

    #[test]
    fn group_memory_writes_the_named_group() {
        paths::testing::with_home("group-memory", || {
            groups::save(&[groups::SidebarGroup {
                id: "g1".into(),
                name: "app".into(),
                collapsed: false,
                items: vec!["agent:review".into()],
                path: None,
                lead: None,
                worktree: crate::groups::WorktreeChoice::On,
            }])
            .unwrap();
            let append = |text: &str| GroupMemoryCmd::Append {
                text: vec![text.into()],
            };
            group_memory_cmd(Some("g1".into()), append("one")).unwrap();
            group_memory_cmd(Some("g1".into()), append("two")).unwrap();
            assert_eq!(crate::memory::read_group("g1"), "one\ntwo\n");
            assert!(group_memory_cmd(Some("nope".into()), append("x")).is_err());
            group_memory_cmd(
                Some("g1".into()),
                GroupMemoryCmd::Set {
                    text: vec!["fresh".into()],
                },
            )
            .unwrap();
            assert_eq!(crate::memory::read_group("g1"), "fresh");
        });
    }

    /// With no daemon, `crew group join|leave` writes the file itself, for
    /// a bot and a group that exist; `mine` needs a bot to ask.
    #[test]
    fn group_join_and_leave_write_the_file_with_no_daemon() {
        paths::testing::with_home("group-join", || {
            let cfg = Config {
                agents: vec![AgentConfig::new("review".into(), "리뷰어".into(), vec!["grok".into()], None)],
            };
            cfg.save().unwrap();
            let folder = |id: &str| groups::SidebarGroup {
                id: id.into(),
                name: id.into(),
                collapsed: false,
                items: vec![],
                path: None,
                lead: None,
                worktree: crate::groups::WorktreeChoice::On,
            };
            groups::save(&[folder("g1"), folder("g2")]).unwrap();
            assert!(group_member_offline("review", Some("g1".into()), true).is_err(), "a bot waits for Crew");
            group_member_offline("review", Some("g1".into()), false).unwrap();
            group_member_offline("review", Some("g2".into()), false).unwrap();
            let gs = groups::load().unwrap();
            assert_eq!(groups::group_of(&gs, "review").map(|g| g.id.as_str()), Some("g2"));
            assert!(gs[0].items.is_empty(), "one group only");
            assert!(group_member_offline("missing", Some("g1".into()), false).is_err());
            assert!(group_member_offline("review", Some("g9".into()), false).is_err());
            assert!(group_member_offline("review", Some("mine".into()), false).is_err());
            group_member_offline("review", None, false).unwrap();
            assert!(groups::group_of(&groups::load().unwrap(), "review").is_none());
        });
    }

    #[test]
    fn group_add_writes_a_folder_for_a_known_bot() {
        paths::testing::with_home("group-add", || {
            let cfg = Config {
                agents: vec![AgentConfig::new(
                    "review".into(),
                    "리뷰어".into(),
                    vec!["grok".into()],
                    None,
                )],
            };
            cfg.save().unwrap();
            assert!(add_group_cmd("작업".into(), vec!["review".into(), "missing".into()]).is_err());
            add_group_cmd("작업".into(), vec!["review".into()]).unwrap();
            add_group_cmd("작업".into(), vec!["review".into()]).unwrap();
            let groups = groups::load().unwrap();
            let named: Vec<_> = groups
                .iter()
                .filter(|g| g.id != groups::UNGROUPED_ID)
                .collect();
            assert_eq!(named.len(), 2);
            assert_eq!(named[0].name, "작업");
            assert!(named[0].items.is_empty());
            assert_eq!(named[1].name, "작업 2");
            assert_eq!(named[1].items, vec!["agent:review".to_string()]);
            assert!(add_group_cmd("  ".into(), vec![]).is_err());
            // With no daemon a lead that is here, and a folder, are written too;
            // a new lead waits for the daemon.
            add_group_with("리드".into(), vec![], Some(" ~/w ".into()), Some("review".into()), None, false).unwrap();
            // A bot's call waits for the daemon, which refuses it.
            assert!(add_group_with("봇".into(), vec![], None, Some("review".into()), None, true).is_err());
            assert!(!groups::load().unwrap().iter().any(|g| g.name == "봇"));
            let led = groups::load().unwrap().into_iter().find(|g| g.name == "리드").unwrap();
            assert_eq!((led.lead.as_deref(), led.path.as_deref()), (Some("review"), Some("~/w")));
            assert_eq!(led.items, vec!["agent:review".to_string()]);
            let bot = NewBot { name: "대표".into(), cmd: vec!["claude".into()], ..NewBot::default() };
            assert!(add_group_with("새".into(), vec![], None, None, Some(bot), false).is_err());
            assert!(!groups::load().unwrap().iter().any(|g| g.name == "새"));
        });
    }

    #[test]
    fn agent_set_name_can_omit_id() {
        match parse_ok(&["crew", "agent", "set", "--name", "그록봇 테스터"]).cmd {
            Some(Cmd::Agent(AgentCmd::Set { id, name, .. })) => {
                assert!(id.is_none());
                assert_eq!(name.as_deref(), Some("그록봇 테스터"));
            }
            _ => panic!("expected agent set"),
        }
    }

    #[test]
    fn routine_add_can_omit_agent() {
        match parse_ok(&[
            "crew",
            "routine",
            "add",
            "--name",
            "아침",
            "--schedule",
            "평일 8시에 브리핑",
            "--prompt",
            "오늘 할 일",
        ])
        .cmd
        {
            Some(Cmd::Routine(RoutineCmd::Add {
                agent,
                name,
                schedule,
                prompt,
                ..
            })) => {
                assert!(agent.is_none());
                assert_eq!(name, "아침");
                assert_eq!(schedule, "평일 8시에 브리핑");
                assert_eq!(prompt, "오늘 할 일");
            }
            _ => panic!("expected routine add"),
        }
    }

    #[test]
    fn apply_agent_set_renames() {
        let mut agent = AgentConfig::new("grok".into(), "Grok".into(), vec!["grok".into()], None);
        apply_agent_set(
            &mut agent,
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
            None,
            false,
            None,
            None,
            Some("그록봇 테스터".into()),
            None,
            false,
        )
        .unwrap();
        assert_eq!(agent.display_name(), "그록봇 테스터");
    }

    #[test]
    fn require_agent_id_prefers_explicit() {
        assert_eq!(
            require_agent_id(Some("grok".into()), "agent set").unwrap(),
            "grok"
        );
    }

    #[test]
    fn routine_ref_takes_a_bot_and_key_or_just_a_key() {
        match parse_ok(&["crew", "routine", "remove", "grok", "아침"]).cmd {
            Some(Cmd::Routine(RoutineCmd::Remove(target))) => {
                assert_eq!(
                    target.resolve("routine remove").unwrap(),
                    ("grok".into(), "아침".into())
                );
            }
            _ => panic!("expected routine remove"),
        }
        match parse_ok(&["crew", "routine", "edit", "아침", "--schedule", "0 9 * * 1-5"]).cmd {
            Some(Cmd::Routine(RoutineCmd::Edit {
                target,
                name,
                schedule,
                prompt,
                skip_if_running,
            })) => {
                assert_eq!(target.first, "아침");
                assert!(target.second.is_none());
                assert!(name.is_none() && prompt.is_none() && skip_if_running.is_none());
                assert_eq!(schedule.as_deref(), Some("0 9 * * 1-5"));
            }
            _ => panic!("expected routine edit"),
        }
        match parse_ok(&["crew", "routine", "edit", "아침", "--skip-if-running", "true"]).cmd {
            Some(Cmd::Routine(RoutineCmd::Edit { skip_if_running, .. })) => {
                assert_eq!(skip_if_running, Some(true));
            }
            _ => panic!("expected routine edit"),
        }
        match parse_ok(&["crew", "routine", "add", "--name", "a", "--schedule", "0 9 * * *", "--prompt", "p", "--skip-if-running"]).cmd {
            Some(Cmd::Routine(RoutineCmd::Add { skip_if_running, .. })) => assert!(skip_if_running),
            _ => panic!("expected routine add"),
        }
    }

    #[test]
    fn routine_edit_keeps_fields_left_out() {
        let mut r = Routine::new("아침".into(), "0 8 * * *".into(), "브리핑".into()).unwrap();
        r.edit(None, Some("0 9 * * 1-5".into()), Some("  ".into()))
            .unwrap();
        assert_eq!(r.name, "아침");
        assert_eq!(r.schedule, "0 9 * * 1-5");
        assert_eq!(r.prompt, "브리핑");
        assert!(r.edit(None, Some("61 * * * *".into()), None).is_err());
    }
}
