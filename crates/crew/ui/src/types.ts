export type AgentStatus = "working" | "idle" | "blocked" | "exited";
/** An effort under the name its CLI takes it by: low, medium, high, xhigh, max... */
export type Effort = string;
export type Role = "user" | "assistant" | "system";
export type Kind = "agent";
export type PaneTab = "info" | "routines" | "archive" | "feedback";
/** How saving an edit to a waiting message ended. "gone": it went out first. */
export type EditResult = "saved" | "gone" | "failed";
export type CtxKind = Kind | "group" | "create" | "split";
export type ConfirmKind =
  | "reset"
  | "remove"
  | "remove-group"
  | "shorten-retention"
  | "archive-group"
  | "delete-archived"
  | "archive-bot"
  | "delete-archived-bot"
  | "leave-remote"
  | "move-lead"
  | "delete-skill"
  | "delete-template"
  | "delete-lesson"
  | "discard-edits"
  | "overwrite-skill"
  | "delete-account"
  | "delete-secret"
  | "mask-secrets";

/** A bot of an archived group, as the daemon kept it. */
export type ArchivedBot = {
  id: string;
  name: string;
  avatar?: string | null;
  avatar_shape?: string | null;
  avatar_color?: string | null;
};

/**
 * A group put away with its bots: off the sidebar until it is restored. With
 * `solo` it is one bot put away on its own: `id` and `name` are the bot's.
 */
export type ArchivedGroup = {
  id: string;
  name: string;
  /** Unix milliseconds. */
  archived_at: number;
  /** Where the sidebar had it, so a restore puts it back there. */
  slot?: number | null;
  bots: ArchivedBot[];
  routines: number;
  solo?: boolean;
  /** The group a `solo` bot was in. */
  from?: string | null;
  /** Crew cleared this sub bot. Absent for a group or a bot the user archived. */
  cleared?: boolean;
  /** When a cleared sub bot is deleted for good. Unix milliseconds. */
  purge_at?: number | null;
  /** Who made a cleared sub bot. */
  maker?: string | null;
};

export type Group = {
  id: string;
  name: string;
  collapsed: boolean;
  items: string[];
  /** Working folder for the group's bots. A group need not have one. */
  path?: string;
  /** The bot id that leads the group: still shown while it is collapsed.
      Not a router representative. */
  lead?: string;
  /** `on` or `off`. A new group is `on`. Absent is an old group not copied yet. */
  worktree?: "on" | "off";
};
export type CliKind =
  | "grok"
  | "claude"
  | "codex"
  | "agy"
  | "gemini"
  | "copilot"
  | "opencode"
  | "custom";

export type ModelList = {
  models: string[];
  default?: string | null;
  installed: boolean;
  /** The efforts the CLI takes, weakest first. */
  efforts?: string[];
  /** Models that take other efforts than `efforts`. */
  modelEfforts?: Record<string, string[]>;
};

export type Routine = {
  id: string;
  name: string;
  prompt: string;
  schedule: string;
  enabled: boolean;
  last_run?: string | null;
  /** Skip a run while this routine's last run is still going. */
  skip_if_running?: boolean;
  /** The last time it came due it was skipped, not run. */
  last_skipped?: boolean;
};

export type Skill = {
  name: string;
  body: string;
  /** One line on what it is for. */
  about?: string;
  /** Where it can be used. Absent: every bot. */
  only?: SkillOnly;
};

/** The bots named, and every bot in a named group. Nothing left: no bot. */
export type SkillOnly = { bots: string[]; groups: string[] };

export type SavedSkill =
  | { kind: "saved"; skill: Skill }
  | { kind: "exists"; name: string };

export type SearchHit = {
  kind: "bot" | "routine" | "message" | "tool" | string;
  id: string;
  title: string;
  snippet: string;
  /** The bot the hit is in. */
  bot?: string;
  /** When a message was written; 0 for a routine. */
  ts?: number;
};

export type FocusTarget = {
  kind: string;
  id: string;
  body: string;
  event?: string;
  name?: string;
};

/** One limit window. `resetsAt` is Unix seconds. */
export type PlanWindow = {
  usedPercent: number;
  resetsAt?: number | null;
  /** How long the window runs before it starts over, in minutes. Unknown on an old reading. */
  minutes?: number | null;
};

/** How much of a CLI's plan is used. A window it does not have right now is null. */
export type PlanUsage = {
  cli: string;
  /** Each limit the plan has now, shortest first. */
  windows?: PlanWindow[];
  capturedAt?: number | null;
  /** Separate pools inside one plan, each with its own window. */
  groups?: { name: string; window: PlanWindow }[];
};

/** How a lead's sub bots are cleared away (`get_sub_cleanup`). */
export type SubCleanupView = {
  /** It leads its group, so it may make sub bots. */
  lead: boolean;
  /** Another bot made it. */
  sub: boolean;
  /** Sub bots it removes have their chats kept first. */
  archive_on_remove: boolean;
  /** Minutes the sub bots it makes may rest before Crew clears them away. */
  idle_min: number;
};

/** A bot another bot made for one job (`perms.json`). */
export type SubBot = {
  made_by: string;
  made_at?: number;
  task?: string | null;
  idle_min?: number;
};

/**
 * A part of a message that is bookmarked on its own: one picture, by its path
 * or address as the message writes it, or the card the row holds.
 */
export type BookmarkPart = { kind: "image"; path: string } | { kind: "card" };

export type AgentInfo = {
  /** The ids of the messages whose words the user bookmarked in this chat. */
  bookmarks?: string[];
  /** Pictures and cards bookmarked in this chat. */
  bookmarked_parts?: { id: string; part: BookmarkPart }[];
  id: string;
  name: string;
  status: AgentStatus;
  cmd: string[];
  cwd: string;
  model?: string | null;
  effort?: Effort | null;
  avatar?: string | null;
  avatar_shape?: string | null;
  avatar_color?: string | null;
  title?: string | null;
  description?: string | null;
  role?: string | null;
  routines: Routine[];
  preview?: string | null;
  /**
   * One line for the work a teammate just handed this bot (`crew tell --summary`).
   * About 40 characters. Gone once that result is in and nothing else is running.
   */
  task?: string | null;
  /** Another bot made it for one job; the sidebar shows it as a sub bot. */
  sub?: SubBot | null;
  /** A sub bot at rest: when Crew clears it away (ms since the epoch). Unset while it works. */
  clears_at?: number | null;
  last_ts?: number;
  /** What the bot's last reply said the user could send next (the input box offers it). */
  suggest?: string | null;
  /** The message id of the reply that said it: the same words later are another one. */
  suggest_id?: string | null;
  /** Unknown command that chats. A terminal stub leaves this unset. */
  headless?: boolean;
  /** The last turn ended in an error with nothing said. Clears when the next turn starts. */
  failed?: boolean;
  /** A question card is open and waiting for the user. */
  asking?: boolean;
  /**
   * While `asking`: what that card is called. Its title (`crew ask --title`),
   * else its first question's heading, else that question; one line.
   */
  ask_title?: string;
  /**
   * Its turn, the running one or the last, answers a bot waiting on it. That
   * bot finishes in its own chat, so this one's end is no news for the user.
   */
  for_bot?: boolean;
  /**
   * Lead-only notifications are on and another bot leads its group: its
   * finish, failed or not, says nothing. The daemon decides, so the OS
   * notification and the island follow one rule.
   */
  finish_quiet?: boolean;
  /** Teammates it gave work to have not answered: not done yet. */
  awaiting?: boolean;
  /** While `awaiting`: this turn answers the user, so its end is news. */
  answered?: boolean;
  /** Alias of the router a teammate's bot is on. Set only for remote bots. */
  remote?: string;
  /** The teammate's PC is connected to the router. */
  remote_online?: boolean;
  /** It answered, and its CLI is up only for this background work, such as a CI watch. */
  watch?: Watch[];
  /** Its CLI's subagents: those running, and those that ended since its last turn began. */
  subagents?: SubAgent[];
  /** The folder its CLI runs in: its own worktree when worktrees are on. Paths it writes are read from here. */
  work_dir?: string | null;
  /**
   * Bots it ran `crew tell` to and still waits on, in the order it asked.
   * A teammate's bot on another PC counts too. Absent when it waits on none.
   */
  waiting_on?: string[];
  /**
   * Of `waiting_on`, the bots whose turn for this one failed with nothing
   * said. It was told so and not woken. Absent when none failed.
   */
  waiting_failed?: string[];
  /**
   * Its CLI is out of its plan, it has no turn, and no other AI on the list
   * is free to take one: it rests until the limit is over.
   */
  asleep?: Asleep;
  /**
   * The secret's name when its own CLI runs on an API key and not its login.
   * Never the key itself.
   */
  api_key?: string;
  /** Its CLI needs a login: the CLI's name. */
  login?: string | null;
  /** Its CLI is out of its plan, and its next turn runs on another AI. */
  covered?: Covered;
  /** Lines held for it to send once its CLI's limit is over. Not in the chat yet. */
  held?: HeldLine[];
  /** Its CLI is folding the earlier conversation into a summary right now. */
  compacting?: boolean;
};

/** The CLI's program name (`grok`), and when its plan resets in unix seconds, if it said. */
export type Asleep = { cli: string; key?: string; until?: number };
/** `via_key` is the API key's secret name when `to` runs on a key and not its login. */
export type Covered = { from: string; from_key?: string; to: string; via_key?: string; until?: number };
/** A line the user typed for a sleeping bot, kept to send when it wakes. `id` is the row it takes in the chat once sent. */
export type HeldLine = { id: string; text: string; at: number };

/** One task a bot left running after it answered. */
export type Watch = {
  /** The task's own description. */
  what: string;
  /** When it started, in ms since the epoch. */
  since: number;
};

export type SignupMode = "open" | "invite" | "closed";

/** What a router says about itself before anyone signs up. */
export type RemoteServer = {
  url: string;
  name: string;
  version: string;
  protocol: number;
  title: string;
  signup: SignupMode;
};

/** A teammate's representative bot on a router. */
export type RemoteMember = {
  account: string;
  name: string;
  role?: string | null;
  avatar?: string | null;
  avatar_shape?: string | null;
  avatar_color?: string | null;
  online: boolean;
  status: "idle" | "working" | "asking";
};

/** A teammate, by router account. The name is only for showing. */
export type RemoteAccount = { account: string; name: string };

/** One router this PC is signed up to. */
export type RemoteInfo = {
  alias: string;
  url: string;
  /** My representative bot's name on the router. */
  name: string;
  /** Id of my local representative bot. */
  bot: string;
  connected: boolean;
  members: RemoteMember[];
  trusted: RemoteAccount[];
  blocked: RemoteAccount[];
  /** Why this PC stopped trying to connect: same account elsewhere, or removed. */
  error?: string | null;
};

export type TeamMemory = { text: string; version: number };

/** What the add-remote dialog hands back: the sign-up and the bot's AI. */
export type RemoteJoin = {
  url: string;
  alias: string;
  name: string;
  invite: string | null;
  role: string | null;
  cli: CliKind;
  model: string;
  effort: string;
  cmd: string;
  shape: string | null;
  color: string | null;
};

export type MessageKind =
  | "sent"
  | "received"
  | "routine"
  | "handoff"
  /** A teammate's reply while its background work still runs: not the result yet. */
  | "progress"
  | "tool"
  /** Kept from older chats only: a compact is now a passing balloon, not a line. */
  | "compact"
  /** `crew show`: the text is the file's path, `:line` when one was given. */
  | "file"
  /** Crew's line that the bot's CLI needs a login, with the login button. */
  | "login"
  /** That line once the login worked. */
  | "login_done";
export type ApprovalState = "pending" | "allowed" | "denied";
export type ChoiceState = "pending" | "answered" | "closed";

/**
 * A picture on a question card: the daemon's copy (`path`), or, for one from
 * the web it could not fetch, only the address and why.
 */
export type ChoiceImage = {
  path?: string;
  url?: string | null;
  w?: number | null;
  h?: number | null;
  error?: string | null;
  /** A file a user attached that is not a picture: a chip with its name and size. */
  file?: boolean;
  name?: string | null;
  size?: number | null;
};

export type ChoiceOption = {
  /** A sub bot this option offers; the card is then the spawn card. */
  spawn?: SpawnSpec | null;
  id: string;
  label: string;
  description?: string | null;
  image?: ChoiceImage | null;
  /** The asker recommends it: shown as a pill beside the label. */
  recommended?: boolean;
  /** Stands alone: select all leaves it out, and it is not picked with the others. */
  exclusive?: boolean;
  /** What the option comes to, row by row (`--field "기준=값"`), to compare options side by side. */
  fields?: OptionField[];
};

/** One row of an option's comparison: a key such as 비용, and its value. */
export type OptionField = { key: string; value: string };

export type StorageCardId = "images" | "cards" | "attached" | "other";

/**
 * One card of Settings › Storage. `unused` can be deleted now; `used` are in a
 * chat and go only when asked. `recent` (under a day old) and `locked`
 * (waiting questions, unsent messages) always stay.
 */
export type StorageCard = {
  id: StorageCardId;
  bytes: number;
  files: number;
  unused_files: number;
  unused_bytes: number;
  used_files: number;
  used_bytes: number;
  recent_files: number;
  /** Locked by the user. */
  kept_files: number;
  locked_files: number;
};

export type StorageReport = {
  cards: StorageCard[];
  removed_files: number;
  removed_bytes: number;
  /** Chats and records that could not be read: a clean-up then removes nothing. */
  unread_records?: number;
};

export type ChoiceField = {
  id: string;
  label: string;
  value?: string;
  secret?: boolean;
  /**
   * What the field takes (`crew ask -i "라벨" --type <kind>`); a line of text
   * when missing. The value sent back is what the bot reads: a day
   * `YYYY-MM-DD`, a time `HH:MM`, a date and time with its offset, a range
   * `a/b`, a number, lines for order and files, a path, `id (name)` for bots.
   */
  kind?:
    | "text"
    | "date"
    | "time"
    | "datetime"
    | "daterange"
    | "number"
    | "slider"
    | "long"
    | "url"
    | "email"
    | "order"
    | "file"
    | "folder"
    | "bot";
  /** Bounds: days (`YYYY-MM-DD`), date-times, or numbers, as typed. */
  min?: string | null;
  max?: string | null;
  /** A number's or slider's step; minutes for a time. */
  step?: number | null;
  unit?: string | null;
  default?: string | null;
  /** A slider's two ends. */
  left?: string | null;
  right?: string | null;
  ticks?: boolean;
  /** Files: what to take (`.pdf,image/*`). */
  accept?: string | null;
  /** Files or bots: more than one. */
  many?: boolean;
  /** Bots: groups too. */
  groups?: boolean;
  /** Order: the items to put in order. */
  items?: string[];
  /** The user may leave it empty (`--optional`); otherwise it is to be filled. */
  optional?: boolean;
  /** Has to be filled (`--required`), even beside options. */
  required?: boolean;
};

export type ChoiceQuestion = {
  /** Spawn card: the models and efforts the user picked, by option id. */
  spawn_picks?: SpawnPick[];
  spawn_facts?: SpawnFacts | null;
  question: string;
  header?: string | null;
  hint?: string | null;
  options: ChoiceOption[];
  fields?: ChoiceField[];
  multi?: boolean;
  selected?: string[];
  /** The user's own answer, typed into the "other" row. */
  other?: string;
  /** Pictures for the question itself. */
  images?: ChoiceImage[];
  /** Photos the user attached to their answer. */
  answer_images?: ChoiceImage[];
  /** The user may leave it unanswered (`--optional`); otherwise it is to be answered. */
  optional?: boolean;
  /** Asked only when every condition holds (`--if`); otherwise off the user's path. */
  when?: Condition[];
};

/** Question `q` (from 0, an earlier one) has one of the option labels `any` picked. */
export type Condition = { q: number; any: string[] };

/** Who may use a secret. `id` is the bot or group. */
export type SecretScope = { kind: "bot"; id: string } | { kind: "group"; id: string } | { kind: "all" };

/**
 * Where a value is kept. `memory`: not kept, a one-off for the asking bot
 * that goes when its turn ends. `saved`: kept until deleted, encrypted in the
 * Crew home (its key in the Keychain); `keychain` adds a Keychain copy.
 */
export type SecretStorage = "memory" | "saved";

/** One row of a secret card. Show the name first, then `about`. */
export type SecretField = {
  /** `GITHUB_PW`, an env name. It cannot be changed on the card. */
  name: string;
  /** `GitHub 비밀번호`. */
  about?: string | null;
  domains: string[];
};

/** A secret card in a chat: what a bot asked for and, once saved, how it is kept. Never holds a value. */
export type SecretCard = {
  id: string;
  /** One row per name the bot asked for, each with a value to type. */
  fields: SecretField[];
  /** The bots' name for the id field of a login. Never shown. */
  user?: string | null;
  /**
   * A login: show "<site> 로그인" (the first field's first domain) with an
   * "아이디" and a "비밀번호" field. Never show the names.
   */
  login?: boolean;
  /** Kept only: `bot`, `group`, or `all`. A one-off is always the asking bot's. */
  scope: "bot" | "group" | "all";
  /** The bot's group, when it is in one; `group` is offered only then. */
  group?: string | null;
  /** `memory` until the user turns keeping on. */
  storage: SecretStorage;
  /** Kept only: a Keychain copy too. */
  keychain: boolean;
  state: "pending" | "saved" | "closed";
  /** Once saved: names whose values are under 6 characters, so output masking does not look for them. */
  short?: string[];
};

/** One use of a secret, as a `used` or login line opens to. Never a value. */
export type SecretUseLine = {
  at: number;
  how: "fill" | "git" | "curl";
  /** `git push github.com`, `curl GET https://…`, or the login page. */
  target: string;
  /** What ran, with values as `{{NAME}}`. */
  command?: string | null;
  state: "ok" | "failed" | "running";
  /** `HTTP 401`, the page reached, or why it failed. */
  note?: string | null;
  masked: number;
};

/** A line in a chat about a secret. Never a value. */
export type SecretEvent = {
  kind: "saved" | "deleted" | "updated" | "used" | "login_ok" | "login_failed" | "login_pending";
  /** Env values' names. Empty for a login. */
  names: string[];
  /** A login's site: show it (and `user`) instead of names. */
  site?: string | null;
  /** A login's id, which may be shown. */
  user?: string | null;
  /** `bot/<id>`, `group/<id>`, `all`. */
  scope?: string | null;
  keychain: boolean;
  at: number;
  /** For a use: where (`git github.com`). */
  detail?: string | null;
  /** For a use: how many values were masked in what came back. */
  masked?: number | null;
  /** `login_failed` / `login_pending`: why. */
  reason?: "wrong_credentials" | "needs_2fa" | "captcha" | "timeout" | "site_error" | "unknown" | null;
  /** The site's own words for it, masked, when it said any. */
  reason_text?: string | null;
  /** `used` and login lines: each use, folded into one line per turn. */
  uses?: SecretUseLine[];
};

export type SecretActivity = {
  kind: "saved" | "updated" | "used";
  at: number;
  agent?: string | null;
  how?: string | null;
  domain?: string | null;
};

/** How an AI on the default list stands. */
export type AiStanding = "ok" | "limit" | "rejected" | "no_balance";

/** A kept secret, without its value. */
export type SecretInfo = {
  name: string;
  about?: string | null;
  scope: SecretScope;
  storage: SecretStorage;
  keychain: boolean;
  domains: string[];
  created_at: number;
  short: boolean;
  /** A login id, which may be shown. Never set on a password or token. */
  shown?: string | null;
  /** The account it is part of: that account's password name. */
  account?: string | null;
  last_activity?: SecretActivity | null;
};

/** A login: a site, an id that may be shown, and a password never shown again. */
export type AccountInfo = {
  /** `bot/<id>/GITHUB_PW`: pass it back to change or delete the account. */
  key: string;
  domains: string[];
  about?: string | null;
  scope: SecretScope;
  keychain: boolean;
  /** The id, which may be shown. */
  user: string;
  /** The bots' names for the id and the password. Never shown. */
  user_name: string;
  pass_name: string;
  last_activity?: SecretActivity | null;
};

/** "This bot uses this account on this site from now on", picked on a card. */
export type AccountPick = {
  agent: string;
  site: string;
  /** The account's `key`. */
  account: string;
};

export type ChoiceCard = {
  id: string;
  questions: ChoiceQuestion[];
  state: ChoiceState;
  /** The bot that asked took the card back (`crew ask close`), with its reason. A card the user closed has none. */
  closed_by_bot?: { reason: string };
  /** The user closed it. Not set when the bot took it back, its turn was stopped, or a message went past it. */
  closed_by_user?: boolean;
  /** The chat line that carried the user's close to the bot: the words they left, or the answer line of a close without any. */
  close_row?: string;
  /** Set by the window, not the daemon: the words the user left on closing the card, read from `close_row`. */
  close_note?: string;
  /** What the card decides (`crew ask --title`), above its questions. */
  title?: string | null;
  /** The background under the title (`crew ask --about`). */
  about?: string | null;
  /** A sent answer on its way: held so it can be undone, waiting in the bot's line, or read. */
  delivery?: "held" | "queued" | "read";
  /** While held: when it goes, ms since the epoch. */
  held_until?: number;
  /** While held: the whole wait, in ms. A daemon from before this sends none. */
  hold_ms?: number;
  /** The answer's row once it went as a message; while that row waits, the answer can change. */
  answer_row?: string;
  /** Put off by the user until then, ms since the epoch. */
  snoozed_until?: number;
  /** Back from being put off. */
  resurfaced?: boolean;
  /** The bot the user handed the card to; until it answers, the card is not waiting on the user. */
  handed_to?: string;
  /** What the user told that bot with it. */
  handed_note?: string;
  /** The bot that answered it for the user. */
  answered_by?: string;
  /** The bot it was handed to sent it back, and why. */
  declined?: { by: string; reason: string };
  /** A card Crew asks of the user itself: it is not handed to a bot. */
  crew_only?: boolean;
  /** Crew's own "which account" card: drawn as an account picker. Never holds a password. */
  account?: AccountAsk | null;
  /** Asked while doing another bot's work: Crew sent it there, so the chat shows a line and not the card. */
  routed?: { to: string; copy?: string };
  /** The user's copy of another bot's question, in the chat of the bot it works for. The answer goes to `bot`. */
  for_bot?: { bot: string; card: string };
};

/**
 * What an account card asks. Its first question's options are `accounts` in
 * order, then "new account" when `offer_new`; the second is "keep this pick".
 */
export type AccountAsk = {
  site: string;
  /** `git`, or `login` for a sign-in. */
  tool: string;
  /** The command that waits on it (`git push origin main`), masked. */
  command?: string | null;
  accounts: AccountChoice[];
  offer_new?: boolean;
  /** When the waiting command stops waiting, ms since the epoch. The card stays open after. */
  until?: number | null;
};

/** One account on the card: its id, never its password. */
export type AccountChoice = {
  user: string;
  about?: string | null;
  /** The bots' name for the password. */
  pass_name: string;
  /** Last used, ms since the epoch. */
  used_at?: number | null;
};

/** A chat's rows from index `start` of `total`: the end of it, not all. */
export type MessagesPage = {
  messages: ChatMessage[];
  start: number;
  total: number;
  /** Names the chat's rows as they are now. A daemon from before sends none. */
  rev?: string;
  /** The rows are the ones the `rev` asked with named: none came. */
  unchanged?: boolean;
  /** Cards still waiting above `start`. Absent when there are none. */
  waiting?: ChatMessage[];
  /**
   * The chat retention setting removed rows older than this (ms). Absent
   * when it never removed any.
   */
  cut?: number;
};

/**
 * A skill picked into a line: where its `/name` is, in characters. The bot
 * heard `body` in that place, as the skill was when the line was sent.
 */
export type SkillUse = { name: string; at: number; body?: string };

export type ChatMessage = {
  id: string;
  role: Role;
  from: string;
  text: string;
  skills?: SkillUse[];
  ts: number;
  queued?: boolean;
  /** Window-only. The daemon has not accepted this send yet; it is drawn as sending. */
  optimistic?: boolean;
  /** The bot that asked for the turn this row came from: it belongs beside the thread, with that bot. */
  peer?: string | null;
  kind?: MessageKind | null;
  approval?: ApprovalState | null;
  choice?: ChoiceCard | null;
  /** A secret card (docs/design/secrets.md). Never holds a value. */
  secret?: SecretCard | null;
  /** A line about a secret: saved, deleted, used, a login. */
  secret_event?: SecretEvent | null;
  /** Sent receipt of a user's @mention, in chats an older Crew wrote (it passed mentions on). A side chat leaves that sentence where it was typed. */
  mention?: boolean;
  /** A question card's answer, sent on as the user's line. While it waits it sits in the queue. Once it has gone, the thread keeps a short line, since the card shows the answer. */
  answer?: boolean;
  /** On the row that hands a subagent its work: how that subagent stood and went. */
  sub?: SubAgent | null;
};

export type SubState = "running" | "done" | "failed" | "stopped";

/** One subagent the bot's CLI started (Claude's Agent tool, grok's spawn_subagent). Not a roster bot. */
export type SubAgent = {
  /** The call that started it. */
  id: string;
  /** Its type, such as `Explore`. */
  kind: string;
  /** What it was asked to do, in the call's short description. May be empty. */
  what?: string;
  state: SubState;
  /** Started, in ms since the epoch. */
  since: number;
  /** Ended, in ms since the epoch. */
  until?: number | null;
  /** What it handed back. */
  report?: string | null;
};

export type PendingAvatar = {
  data: string;
  name: string;
};

/** What `file_stamp` says of a file: enough to tell it changed without reading it. */
export type FileStamp = {
  /** A file is there. */
  exists: boolean;
  size: number;
  /** Last write, in milliseconds since the epoch. */
  mtimeMs: number;
};

/** A text file read for the panel beside the chat. */
export type TextFile = {
  path: string;
  text: string;
  size: number;
  /** Only the first part was read; the file is longer. */
  truncated: boolean;
};

export type SpawnEnd = { kind: "made"; id: string } | { kind: "failed"; why: string } | { kind: "skipped" };

export type SpawnSpec = {
  name: string;
  task?: string;
  cli: string;
  model?: string | null;
  effort?: string | null;
  shape: string;
  color: string;
  /** The one model and effort that start on a key registered in settings. */
  key?: { model?: string | null; effort?: string | null } | null;
  /** A bot with this name is already here. */
  taken?: boolean;
  outcome?: SpawnEnd | null;
};

export type SpawnFacts = {
  group: string;
  folder: string;
  idle_min: number;
  keep_chat: boolean;
  more?: string[];
};

/** An empty word is the CLI's default. */
export type SpawnPick = { id: string; model: string; effort: string };

/** One line of the bookmark list, as `bookmarks` answers it. */
export type BookmarkItem = {
  /** The chat it is in. */
  agent: string;
  id: string;
  /** The user wrote it; else the bot did. */
  mine: boolean;
  /** When the message was sent, and when it was bookmarked. */
  ts: number;
  at: number;
  /** The start of its words; empty when it holds only attachments. */
  preview: string;
  /** What it holds besides words; a picture is named before a file. */
  attachment?: "image" | "file";
  /** The attachment's file name and, for a picture, where it is on disk. */
  name?: string;
  path?: string;
  /** The bookmark is the message's card; its `preview` is the title. */
  card?: "question" | "secret" | "approval";
  /** The one part of the message that is bookmarked; absent for its words. */
  part?: BookmarkPart;
};
