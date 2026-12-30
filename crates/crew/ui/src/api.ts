import { invoke } from "./transport";
import { isWeb } from "./web";

/** A bot to make as a group's lead: the fields of `addAgent`. */
export type NewLeadInput = {
  /** One from `reserveAgentIds`. Without it the daemon makes one up. */
  id?: string | null;
  name: string;
  cli: string;
  model?: string | null;
  effort?: string | null;
  /** Only for `custom`. */
  cmd?: string | null;
  shape?: string | null;
  color?: string | null;
  role?: string | null;
  description?: string | null;
  /** No first turn. */
  quiet?: boolean | null;
};
import type { ArchiveAsk, ArchivePage } from "./archive";
import type { CloneParts } from "./cloneParts";
import type { AnswerAttach } from "./answerFiles";
import type { MobilePair, MobileStatus } from "./mobileAccess";
import type { Template } from "./templates";
import type { PathKind } from "./dropAttach";
import type { DisplayPrefs } from "./displayPrefs";
import type {
  SpawnPick,
  AgentInfo,
  BookmarkItem,
  ArchivedGroup,
  ChatMessage,
  MessagesPage,
  Group,
  ModelList,
  FocusTarget,
  PlanUsage,
  RemoteInfo,
  RemoteServer,
  SearchHit,
  AccountInfo,
  AccountPick,
  SecretInfo,
  AiStanding,
  SecretStorage,
  SavedSkill,
  Skill,
  SkillOnly,
  StorageCardId,
  SubCleanupView,
  StorageReport,
  TeamMemory,
  TextFile,
  FileStamp,
  SkillUse,
  BookmarkPart,
} from "./types";
import type { Steer } from "./deliveryPref";

const modelLists = new Map<string, Promise<ModelList>>();

/** What `link_states` says of one link: no state when `gh` could not read it. */
export type LinkState = { url: string; kind?: string; state?: string; title?: string };
/** What GitHub says a link is now. `kind` is what it really is: GitHub sends an issue address of a PR on to the PR. */
export type GithubState = { state: "open" | "merged" | "closed"; title?: string; kind?: "pr" | "issue" };

export function linkStateMap(list: readonly LinkState[]): Record<string, GithubState> {
  const out: Record<string, GithubState> = {};
  for (const s of list) {
    if (s.state === "open" || s.state === "merged" || s.state === "closed") {
      const kind = s.kind === "pr" || s.kind === "issue" ? s.kind : undefined;
      out[s.url] = { state: s.state, title: s.title, ...(kind ? { kind } : {}) };
    }
  }
  return out;
}

/**
 * What the daemon says of a file: there, not there, or in a place it does not
 * show files from (a hidden folder, or outside the home and temp folders) and
 * so does not say whether it is there.
 */
export type FileState = "exists" | "missing" | "blocked";

/** `file_states` answers in the order it was asked. */
export function fileStateMap(paths: readonly string[], found: readonly unknown[]): Record<string, FileState> {
  const out: Record<string, FileState> = {};
  paths.forEach((p, i) => {
    const s = found[i];
    if (s === "exists" || s === "missing" || s === "blocked") out[p] = s;
  });
  return out;
}

export function errMsg(err: unknown): string {
  if (typeof err === "string") return err;
  if (err && typeof err === "object" && "message" in err) {
    return String((err as { message: unknown }).message);
  }
  return String(err);
}

/**
 * Daemon commands run off the main thread, side by side, so an answer can
 * land after one sent later. Null means a later call already landed and this
 * answer is older than what the window shows.
 */
export function newestOnly<A extends unknown[], T>(
  fetch: (...args: A) => Promise<T>,
): (...args: A) => Promise<T | null> {
  let sent = 0;
  let shown = 0;
  return async (...args) => {
    const seq = ++sent;
    const value = await fetch(...args);
    if (seq < shown) return null;
    shown = seq;
    return value;
  };
}

/**
 * A poll that skips its turn while the last one is still out. A daemon that
 * stops answering holds each call for the answer timeout, and an interval that
 * kept firing would stack one more call per tick until it came back.
 */
export function oneAtATime() {
  let busy = false;
  return async (work: () => Promise<void>) => {
    if (busy) return;
    busy = true;
    try {
      await work();
    } finally {
      busy = false;
    }
  };
}

/** A login Crew runs for a bot's CLI: its screen now, and how it stands. */
export type LoginScreen = {
  cli: string;
  text: string;
  state: "none" | "running" | "done" | "failed" | "cancelled";
  /** Where a running login is: `checking`, `starting`, `open`, `finishing`. An older daemon leaves it out. */
  step?: string;
};

/** One thumbs up or down the user left on a bot's reply (feedback.rs). */
export type FeedbackMark = {
  id: string;
  up: boolean;
  reason?: string;
  quote?: string;
  ts: number;
  lesson?: string | null;
  /** No line is coming for it, or it already gave one. */
  asked?: boolean;
  /** The reply is not in this bot's chat (a copy made without the chat). */
  gone?: boolean;
};

/** A line the bot keeps from the user's feedback. */
export type FeedbackLesson = {
  id: string;
  keep: boolean;
  text: string;
  count: number;
  last: number;
  pinned?: boolean;
  own?: boolean;
  dropped?: boolean;
};

export type BotFeedback = { marks: FeedbackMark[]; lessons?: FeedbackLesson[] };

export const api = {
  listAgents: () => invoke<AgentInfo[]>("list_agents"),
  /** `id` is the row id the window drew the line under; the daemon's row keeps it. */
  sendMessage: (agent: string, text: string, steer: Steer = false, id?: string, skills?: SkillUse[]) =>
    invoke<void>("send_message", {
      agent,
      text,
      steer: steer !== false,
      keepOrder: steer === "in-order",
      id,
      skills,
    }),
  /** Keep a line for a sleeping bot, to send once its AI's limit is over. */
  holdMessage: (agent: string, text: string, id?: string, skills?: SkillUse[]) =>
    invoke<void>("hold_message", { agent, text, id, skills }),
  cancelHeld: (agent: string, id: string) => invoke<void>("cancel_held", { agent, id }),
  stopAgent: (agent: string) => invoke<void>("stop_agent", { agent }),
  snoozeChoice: (agent: string, messageId: string, until: number | null, when: string) =>
    invoke<void>("snooze_choice", { agent, messageId, until, when }),
  handOffChoice: (agent: string, messageId: string, to: string, note: string) =>
    invoke<void>("hand_off_choice", { agent, messageId, to, note }),
  loginStart: (agent: string) => invoke<void>("login_start", { agent }),
  loginInput: (agent: string, data: string) => invoke<void>("login_input", { agent, data }),
  loginCancel: (agent: string) => invoke<void>("login_cancel", { agent }),
  loginScreen: (agent: string) => invoke<LoginScreen>("login_screen", { agent }),
  sendHeldNow: (agent: string, messageId: string) =>
    invoke<void>("send_held_now", { agent, messageId }),
  undoAnswer: (agent: string, messageId: string) =>
    invoke<void>("undo_answer", { agent, messageId }),
  cancelQueued: (agent: string, messageId: string) =>
    invoke<void>("cancel_queued", { agent, messageId }),
  editQueued: (agent: string, messageId: string, text: string, skills?: SkillUse[]) =>
    invoke<void>("edit_queued", { agent, messageId, text, skills }),
  sendQueued: (agent: string, messageId: string) =>
    invoke<void>("send_queued", { agent, messageId }),
  approveAgent: (agent: string, allow: boolean, always = false) =>
    invoke<void>("approve_agent", { agent, allow, always }),
  answerChoice: (args: {
    agent: string;
    messageId: string;
    answers: string[][];
    values?: string[][];
    others?: string[];
    closed: boolean;
    /** With `closed`: words the user left with it, for the bot to go by. */
    note?: string;
    /** Files attached to each question's answer: where they are, and the names the user saw. */
    attachments?: AnswerAttach[][];
    /** Spawn card: the models and efforts the user changed. */
    spawn?: SpawnPick[];
  }) =>
    invoke<void>("answer_choice", {
      agent: args.agent,
      messageId: args.messageId,
      answers: args.answers,
      values: args.values ?? [],
      others: args.others ?? [],
      closed: args.closed,
      note: args.note ?? "",
      attachments: (args.attachments ?? []).map((row) => row.map((a) => a.path)),
      attachmentNames: (args.attachments ?? []).map((row) => row.map((a) => a.name)),
      spawn: args.spawn ?? [],
    }),
  /** Fill in or close a secret card: one value per row, in order. Values go to the daemon and are never sent back. */
  secretAnswer: (args: {
    agent: string;
    messageId: string;
    values: string[];
    userValue?: string | null;
    /** Kept only; a one-off is the asking bot's. */
    scope: "bot" | "group" | "all";
    storage: SecretStorage;
    /** Kept only: a Keychain copy too. */
    keychain: boolean;
    /** Each row's sites, in order. */
    domains: string[][];
    closed?: boolean;
    /** With `closed`: words the user left with it. */
    note?: string;
  }) =>
    invoke<void>("secret_answer", {
      agent: args.agent,
      messageId: args.messageId,
      values: args.values,
      userValue: args.userValue ?? null,
      scope: args.scope,
      storage: args.storage,
      keychain: args.keychain,
      domains: args.domains,
      note: args.note ?? "",
      closed: args.closed ?? false,
    }),
  /** Every kept secret and account, without values (a login id is shown). One-offs are not listed. */
  secretList: () =>
    invoke<{ secrets: SecretInfo[]; accounts: AccountInfo[]; picks?: AccountPick[] }>("secret_list"),
  /** Takes back a kept account pick: the bot is asked again. */
  accountPickForget: (agent: string, site: string) => invoke<void>("account_pick_forget", { agent, site }),
  /** A site's own icon as a `data:` URL, or null (draw its initial). Only the host goes out, to that host. */
  siteIcon: (host: string) => invoke<string | null>("site_icon", { host }),
  /** `scope` as `bot/<id>`, `group/<id>`, or `all`. */
  secretForget: (name: string, scope: string) => invoke<void>("secret_forget", { name, scope }),
  /** A Keychain copy, or none. An account does it as one. */
  secretUpdate: (name: string, scope: string, keychain: boolean) =>
    invoke<SecretInfo>("secret_update", { name, scope, keychain }),
  /** Add a kept secret from Settings, or change one. Leave `value` out to keep the value it has. */
  secretPut: (args: {
    name: string;
    scope: string;
    /** Its scope before, when this moves it: the value moves along. */
    oldScope?: string | null;
    about?: string | null;
    keychain: boolean;
    domains: string[];
    value?: string | null;
  }) =>
    invoke<SecretInfo>("secret_put", {
      name: args.name,
      scope: args.scope,
      oldScope: args.oldScope ?? null,
      about: args.about ?? null,
      keychain: args.keychain,
      domains: args.domains,
      value: args.value ?? null,
    }),
  /** Add an account by its site and id, or change one (`old`: its key). Leave `pass` out to keep the password. */
  accountPut: (args: {
    old?: string | null;
    domains: string[];
    about?: string | null;
    scope: string;
    keychain: boolean;
    /** Leave out: an account keeps its own, a new one is named after its site. */
    userName?: string | null;
    user: string;
    passName?: string | null;
    pass?: string | null;
  }) =>
    invoke<AccountInfo>("account_put", {
      old: args.old ?? null,
      domains: args.domains,
      about: args.about ?? null,
      scope: args.scope,
      keychain: args.keychain,
      userName: args.userName ?? null,
      user: args.user,
      passName: args.passName ?? null,
      pass: args.pass ?? null,
    }),
  accountForget: (key: string) => invoke<void>("account_forget", { key }),
  tellMessage: (to: string, text: string, from = "user") =>
    invoke<void>("tell_message", { from, to, text }),
  getMessages: (agent: string) => invoke<ChatMessage[]>("get_messages", { agent }),
  /** Which messages of this chat were forwarded and sent: the original row, the
   * chat it went to, the row that carried it there and when. Oldest first. */
  forwards: (agent: string) =>
    invoke<{ id: string; to: string; row: string; ts: number }[]>("forwards", { agent }),
  /** Picture quotes in this chat, including rows the window has not loaded. */
  pictureQuotes: (agent: string) =>
    invoke<{ id: string; path: string; ts: number; note: string }[]>("picture_quotes", { agent }),
  /**
   * The end of a chat: from `start` (or the last `tail` rows), widened to hold
   * `need` and the rows after `sinceTs`. A card still waiting above that
   * start is named in `waiting`. `end` stops short of the rows already loaded.
   */
  getMessagesPage: (
    agent: string,
    page: {
      start?: number | null;
      end?: number | null;
      tail: number;
      need?: string | null;
      sinceTs?: number | null;
      /** The `rev` of the rows held: unchanged ones come back as such. */
      rev?: string | null;
    },
  ) =>
    invoke<MessagesPage>("get_messages_page", {
      agent,
      start: page.start ?? null,
      end: page.end ?? null,
      tail: page.tail,
      need: page.need ?? null,
      sinceTs: page.sinceTs ?? null,
      rev: page.rev ?? null,
    }),
  /** Bookmarks a message or one part of it, or takes that bookmark off. */
  setBookmark: (agent: string, id: string, on: boolean, part?: BookmarkPart) =>
    invoke<void>("set_bookmark", { agent, id, on, part }),
  /** Every live chat's bookmarked messages. */
  bookmarks: () => invoke<BookmarkItem[]>("bookmarks"),
  /**
   * How far each chat has been read, on any device (the window or a paired
   * phone), by chat key. A device keeps its own copy too; the later wins.
   */
  readMarks: () => invoke<Record<string, number>>("get_read_marks"),
  /** Move a chat's shared read mark forward. It never moves back. */
  markRead: (key: string, ts: number) => invoke<number>("mark_read", { key, ts }),
  /** 보관함: the bot's pinned links and files, by key (a link's address or a file's path). */
  archivePins: (agent: string) => invoke<string[]>("get_pins", { agent }),
  setArchivePin: (agent: string, key: string, pinned: boolean) =>
    invoke<string[]>("set_pin", { agent, key, pinned }),
  /** A page of the bot's 보관함 from the daemon's index. */
  archiveItems: (ask: ArchiveAsk) => invoke<ArchivePage>("archive_items", { ...ask }),
  /** Takes rows off the archive because the file was gone. The chat is unchanged. */
  dropArchive: (agent: string, keys: string[]) =>
    invoke<string[]>("drop_archive_items", { agent, keys }),
  /** What the user thought of a bot's replies: their marks and the lessons drawn from them. */
  feedbackGet: (agent: string) => invoke<BotFeedback>("feedback_get", { agent }),
  /**
   * Leaves a thumbs up or down on one reply, or (`up: null`) takes it back.
   * A down may say why; `quote` is the start of the reply, for the record.
   */
  feedbackRate: (agent: string, id: string, up: boolean | null, reason: string, quote: string) =>
    invoke<BotFeedback>("feedback_rate", { agent, id, up, reason, quote }),
  /** Writes a lesson line: a new one of the user's own without `id`, else changes that line (it becomes the user's). */
  feedbackLessonPut: (agent: string, id: string | null, text: string, keep: boolean) =>
    invoke<BotFeedback>("feedback_lesson_put", { agent, id, text, keep }),
  /** Pins a lesson line so it is never merged or dropped (three at most). */
  feedbackLessonPin: (agent: string, id: string, pinned: boolean) =>
    invoke<BotFeedback>("feedback_lesson_pin", { agent, id, pinned }),
  feedbackLessonRemove: (agent: string, id: string) =>
    invoke<BotFeedback>("feedback_lesson_remove", { agent, id }),
  /** Puts a line the rules dropped back among the ones the bot reads. */
  feedbackLessonRestore: (agent: string, id: string) =>
    invoke<BotFeedback>("feedback_lesson_restore", { agent, id }),
  /** The lessons block exactly as the bot gets it. */
  feedbackReads: (agent: string) => invoke<string>("feedback_reads", { agent }),
  /** GitHub PRs and issues `gh` could read, by address. Others are left out. */
  githubStates: async (urls: string[]) =>
    linkStateMap(await invoke<LinkState[]>("link_states", { urls })),
  /** Whether each file is there, is not, or is somewhere the archive cannot show files from, by path. */
  fileStates: async (paths: string[]) => fileStateMap(paths, await invoke<string[]>("file_states", { paths })),
  /**
   * Where to load each picture or video from: the path itself, or for one
   * under a hidden folder a copy the Mac makes in Crew's home; or why it
   * cannot be shown (`{ reason }`). In the order asked.
   */
  mediaPaths: (paths: string[]) => invoke<unknown[]>("media_paths", { paths }),
  /** The files the user locked against Settings › Storage, as full paths. */
  fileLocks: () => invoke<string[]>("file_locks"),
  setFileLock: (path: string, locked: boolean) => invoke<string[]>("set_file_lock", { path, locked }),
  /**
   * What the files Crew keeps take, card by card. With `purge`, first delete
   * those no chat shows (`used` takes a card's shown ones too).
   */
  /** How long chat lines are kept; null when the saved choice cannot be read. */
  getChatRetention: () => invoke<string | null>("get_chat_retention"),
  /** What keeping them for `keep` would delete now: the rows older than `cutoff`. */
  previewChatRetention: (keep: string) =>
    invoke<{ rows: number; chats: number; cutoff: number }>("preview_chat_retention", { keep }),
  /** A shorter time than now takes the `cutoff` its preview gave. */
  setChatRetention: (keep: string, cutoff: number | null = null) =>
    invoke<void>("set_chat_retention", { keep, cutoff }),
  storageFiles: (purge: boolean, card: StorageCardId | null, used: boolean, olderThanDays: number | null) =>
    invoke<StorageReport>("storage_files", { purge, card, used, olderThanDays }),
  /** The daemon's pid when it answers: a new one means it was replaced. */
  daemonPing: () => invoke<number | null>("daemon_ping"),
  /** Something the window could not do, into crew.log. */
  noteUiError: (text: string) => invoke<void>("note_ui_error", { text }),
  resetAgent: (agent: string, dropRoutines: boolean) =>
    invoke<string>("reset_agent", { agent, dropRoutines }),
  setAgent: (args: {
    id: string;
    model: string | null;
    effort: string | null;
    unsetModel: boolean;
    unsetEffort: boolean;
    title: string | null;
    description: string | null;
    role: string | null;
    unsetTitle: boolean;
    unsetDescription: boolean;
    unsetRole: boolean;
    shape?: string | null;
    color?: string | null;
    name?: string | null;
    cwd?: string | null;
    // Required, like the other five `unset*` flags: Tauri reads a missing key
    // for an `Option<T>` as `None`, but a `bool` with no key is an error. The
    // optional marker is what let a caller drop it.
    unsetCwd: boolean;
  }) => invoke<void>("set_agent", args),
  setAgentCli: (id: string, cli: string, cmd?: string | null) =>
    invoke<void>("set_agent_cli", { id, cli, cmd: cmd ?? null }),
  addAgent: (args: {
    name: string;
    cli: string;
    model: string | null;
    effort: string | null;
    role: string | null;
    description: string | null;
    cmd?: string | null;
    cwd?: string | null;
    /** No first turn asking what to take on. */
    quiet?: boolean;
    /** One from `reserveAgentIds`. Without it the daemon makes one up. */
    id?: string | null;
    /** The face, set as the bot is made. */
    shape?: string | null;
    color?: string | null;
    /** A group id: the daemon puts the bot there as it makes it. */
    group?: string | null;
  }) =>
    invoke<string>("add_agent", {
      ...args,
      cwd: args.cwd ?? null,
      quiet: args.quiet ?? null,
      id: args.id ?? null,
      shape: args.shape ?? null,
      color: args.color ?? null,
      group: args.group ?? null,
    }),
  /** Ids for bots about to be made, free now and of each other. */
  reserveAgentIds: (names: string[]) => invoke<string[]>("reserve_agent_ids", { names }),
  /** Display name only. The other set_agent fields stay as they are. */
  setName: (id: string, name: string) =>
    invoke<void>("set_agent", {
      id,
      model: null,
      effort: null,
      unsetModel: false,
      unsetEffort: false,
      title: null,
      description: null,
      role: null,
      unsetTitle: false,
      unsetDescription: false,
      unsetRole: false,
      name,
      unsetCwd: false,
    }),
  /** Working folder only. The other set_agent fields stay as they are. */
  setCwd: (id: string, cwd: string) =>
    invoke<void>("set_agent", {
      id,
      model: null,
      effort: null,
      unsetModel: false,
      unsetEffort: false,
      title: null,
      description: null,
      role: null,
      unsetTitle: false,
      unsetDescription: false,
      unsetRole: false,
      cwd,
      unsetCwd: false,
    }),
  /** Finder's folder window; `prompt` is its line (a group's folder when left out). */
  pickFolder: (prompt?: string) => invoke<string | null>("pick_folder", { prompt: prompt ?? null }),
  /** Without `parts` the daemon clones as it always did. */
  cloneAgent: (id: string, name: string | null = null, parts: CloneParts | null = null) =>
    invoke<string>("clone_agent", { id, name, parts }),
  removeAgent: (id: string) => invoke<void>("remove_agent", { id }),
  getSubCleanup: (bot: string) => invoke<SubCleanupView>("get_sub_cleanup", { bot }),
  /** Fields left out stay as they are. It changes no right. */
  setSubCleanup: (bot: string, change: { archiveOnRemove?: boolean; idleMin?: number }) =>
    invoke<SubCleanupView>("set_sub_cleanup", {
      bot,
      archiveOnRemove: change.archiveOnRemove ?? null,
      idleMin: change.idleMin ?? null,
    }),
  /** Sub bot `id` stays for good, a bot like any other. */
  keepSubBot: (id: string) => invoke<void>("keep_sub_bot", { id }),
  setAvatar: (id: string, data: string, name?: string | null) =>
    invoke<void>("set_avatar", { id, data, name: name ?? null }),
  clearAvatar: (id: string) => invoke<void>("clear_avatar", { id }),
  removeRoutine: (agent: string, key: string) =>
    invoke<void>("remove_routine", { agent, key }),
  setRoutineEnabled: (agent: string, key: string, enabled: boolean) =>
    invoke<void>("set_routine_enabled", { agent, key, enabled }),
  setRoutineSkipIfRunning: (agent: string, key: string, skipIfRunning: boolean) =>
    invoke<void>("edit_routine", {
      agent,
      key,
      name: null,
      schedule: null,
      prompt: null,
      skipIfRunning,
    }),
  runRoutine: (agent: string, key: string) =>
    invoke<void>("run_routine", { agent, key }),
  getSharedMemory: () => invoke<string>("get_shared_memory"),
  setSharedMemory: (text: string, base: string) =>
    invoke<boolean>("set_shared_memory", { text, base }),
  getGroupMemory: (group: string) => invoke<string>("get_group_memory", { group }),
  setGroupMemory: (group: string, text: string, base: string) =>
    invoke<boolean>("set_group_memory", { group, text, base }),
  removeGroupMemory: (group: string) => invoke<void>("remove_group_memory", { group }),
  listGroups: () => invoke<Group[]>("list_groups"),
  /**
   * A new group made by the daemon. With `newLead` the group and its lead are
   * made together or not at all; `worktree` and `memory` are in place before
   * the lead's first turn. Answers the group as the daemon wrote it.
   */
  createGroup: (args: {
    name: string;
    folder?: string | null;
    bots?: string[] | null;
    lead?: string | null;
    newLead?: NewLeadInput | null;
    worktree?: boolean | null;
    memory?: string | null;
  }) =>
    invoke<Group>("create_group", {
      name: args.name,
      folder: args.folder ?? null,
      bots: args.bots ?? null,
      lead: args.lead ?? null,
      newLead: args.newLead ?? null,
      worktree: args.worktree ?? null,
      memory: args.memory ?? null,
    }),
  /**
   * Who leads `group` from now: `lead` (a bot of the group), `newLead` made in
   * it, or neither for no lead. The old lead's sub bots go to the new one.
   * The window's layout save does not do this, so a lead changes only here.
   */
  setGroupLead: (group: string, lead: string | null, newLead: NewLeadInput | null = null) =>
    invoke<Group>("set_group_lead", { group, lead, newLead }),
  /** Put a group away with its bots. `stop` is the user's yes to stopping bots at work. */
  archiveGroup: (id: string, stop: boolean, slot: number | null) =>
    invoke<{ bots: number; routines: number; stopped: number }>("archive_group", { id, stop, slot }),
  /** The archived groups, and the bots archived on their own. */
  listArchivedGroups: () => invoke<ArchivedGroup[]>("list_archived_groups"),
  /** Names kept with a removed bot's chat, so an old `@id` can still show the name. */
  archivedMentionNames: () => invoke<{ id: string; name: string }[]>("archived_mention_names"),
  restoreGroup: (id: string) =>
    invoke<{ id: string; bots: number; slot?: number | null }>("restore_group", { id }),
  deleteArchivedGroup: (id: string) => invoke<unknown>("delete_archived_group", { id }),
  /** Put one bot away, its chat kept. `slot` is where the rail had a bot in no group. */
  archiveBot: (id: string, stop: boolean, slot: number | null) =>
    invoke<unknown>("archive_bot", { id, stop, slot }),
  restoreBot: (id: string) =>
    invoke<{ id: string; group?: string | null; slot?: number | null }>("restore_bot", { id }),
  deleteArchivedBot: (id: string) => invoke<unknown>("delete_archived_bot", { id }),
  planUsage: (clis: string[]) => invoke<PlanUsage[]>("plan_usage", { clis }),
  /** Ask each CLI again now. `failed`: those that could not be asked; their
      last reading is in `usage` as before. */
  refreshPlanUsage: (clis: string[]) =>
    invoke<{ usage: PlanUsage[]; failed: string[] }>("refresh_plan_usage", { clis }),
  /** `base`: the layout the window last read or wrote, so a bot the daemon
      placed since, and the window left alone, keeps its place. */
  setGroups: (groups: Group[], base: Group[] | null) => invoke<void>("set_groups", { groups, base }),
  searchCrew: (query: string) => invoke<SearchHit[]>("search_crew", { query }),
  /** With a bot, the skills it can use; without, all of them. */
  listSkills: (agent?: string) => invoke<Skill[]>("list_skills", { agent }),
  lookupSkill: (query: string, agent: string) => invoke<Skill | null>("lookup_skill", { query, agent }),
  saveSkill: (
    name: string,
    body: string,
    about: string,
    only: SkillOnly | null,
    previous: string | null,
    overwrite: string | null,
  ) =>
    invoke<SavedSkill>("save_skill", { name, body, about, only, previous, overwrite }),
  removeSkill: (name: string) => invoke<void>("remove_skill", { name }),
  saveUpload: (name: string, data: string) =>
    invoke<string>("save_upload", { name, data }),
  /** Keep a long paste as a text file. Refused when it holds a secret's value. */
  savePaste: (text: string) => invoke<string>("save_paste", { text }),
  /** Copy a local file, or the bytes of a remote one, into Downloads. */
  saveToDownloads: (args: { path?: string; name: string; data?: string }) =>
    invoke<string>("save_to_downloads", {
      path: args.path ?? null,
      name: args.name,
      data: args.data ?? null,
    }),
  pathKinds: (paths: string[]) => invoke<PathKind[]>("path_kinds", { paths }),
  peekPendingFocus: () => invoke<FocusTarget | null>("peek_pending_focus"),
  takePendingFocus: () => invoke<FocusTarget | null>("take_pending_focus"),
  openPath: (path: string) => invoke<void>("open_path", { path }),
  /** Where a file is, and whether it may be shown, for its menu. */
  resolveFile: (path: string, near?: { base?: string; rel?: string }) =>
    invoke<{ path: string; state: FileState }>("resolve_file", { path, base: near?.base ?? null, rel: near?.rel ?? null }),
  revealPath: (path: string) => invoke<void>("reveal_path", { path }),
  trashFile: (path: string) => invoke<void>("trash_file", { path }),
  readTextFile: (path: string, near?: { base: string; rel: string }) =>
    invoke<TextFile>("read_text_file", { path, base: near?.base ?? null, rel: near?.rel ?? null }),
  /** Where a file a bot wrote as `rel` may be, when it is not under `base`. */
  locateFile: (agent: string, rel: string, base?: string) =>
    invoke<{ found: string[]; looked: string[] }>("locate_file", { agent, rel, base: base ?? null }),
  /** Whether a shown file is there, how big, and when it was last written. */
  fileStamp: (path: string, near?: { base: string; rel: string }) =>
    invoke<FileStamp>("file_stamp", { path, base: near?.base ?? null, rel: near?.rel ?? null }),
  openUrl: (url: string) => invoke<void>("open_url", { url }),
  setDockBadge: (count: number) => invoke<void>("set_dock_badge", { count }),
  setLocale: (locale: string) => invoke<void>("set_locale", { locale }),
  setNotifications: (enabled: boolean) =>
    invoke<void>("set_notifications", { enabled }),
  setLeadOnlyNotify: (enabled: boolean) =>
    invoke<void>("set_lead_only_notify", { enabled }),
  /** The daemon's alert switches: the value both the window and a phone show. */
  setPushSkipWatching: (enabled: boolean) =>
    invoke<void>("set_push_skip_watching", { enabled }),
  getNotifyPrefs: () =>
    invoke<{ enabled: boolean; leadOnly: boolean; pushSkipWatching?: boolean }>("get_notify_prefs"),
  setAnswerHold: (enabled: boolean, secs: number) =>
    invoke<void>("set_answer_hold", { enabled, secs }),
  /** How long the daemon holds an answer to a question card. */
  getAnswerHold: () => invoke<{ enabled: boolean; secs: number }>("get_answer_hold"),
  setNextSuggest: (enabled: boolean) => invoke<void>("set_next_suggest", { enabled }),
  /** Whether the input box offers the user's next message. */
  getNextSuggest: () => invoke<boolean>("get_next_suggest"),
  /** The window's fonts and text size, for a paired phone to read. */
  setDisplayPrefs: (prefs: DisplayPrefs) => invoke<void>("set_display_prefs", { prefs }),
  getDisplayPrefs: () => invoke<DisplayPrefs>("get_display_prefs"),
  /** Empty clears it, so bots go back to "the user". */
  setUserName: (name: string) => invoke<void>("set_user_name", { name }),
  /** Installed Nerd Fonts. Each entry is the `local()` names of one family. */
  listNerdFonts: () => invoke<string[][]>("list_nerd_fonts"),
  setEscapeLayer: (open: boolean) => invoke<void>("set_escape_layer", { open }),
  /** Whether the app reports when fingers land on a trackpad and lift. A phone's page never gets it. */
  scrollPhases: async () => !isWeb() && (await invoke<boolean>("scroll_phases")) === true,
  remoteProbe: (url: string) => invoke<RemoteServer>("remote_probe", { url }),
  /** The new local representative bot's id. */
  remoteJoin: (args: {
    url: string;
    alias: string;
    name: string;
    invite: string | null;
    cli: string;
    avatar: string | null;
    avatarShape: string | null;
    avatarColor: string | null;
    role: string | null;
  }) => invoke<string>("remote_join", args),
  remoteList: () => invoke<RemoteInfo[]>("remote_list"),
  /** Null leaves that list as it is. Trusted and blocked are account ids. */
  remoteSet: (args: {
    alias: string;
    trusted: string[] | null;
    blocked: string[] | null;
  }) => invoke<void>("remote_set", args),
  remoteLeave: (alias: string) => invoke<void>("remote_leave", { alias }),
  getTeamMemory: (alias: string) => invoke<TeamMemory>("team_memory_get", { alias }),
  /** False when a teammate changed it after `version` was read. */
  setTeamMemory: (alias: string, text: string, version: number) =>
    invoke<boolean>("team_memory_set", { alias, text, version }),
  /** Mobile access: on or off, its addresses and paired devices. */
  mobileStatus: () => invoke<MobileStatus>("mobile_status"),
  mobileSet: (enabled: boolean) => invoke<MobileStatus>("mobile_set", { enabled }),
  /** A new pairing code, good for a few minutes, with its QR code. */
  mobilePair: () => invoke<MobilePair>("mobile_pair"),
  mobileRevoke: (id: string) => invoke<MobileStatus>("mobile_revoke", { id }),
  /** https on the Tailscale name (port 47824), for a phone's web notifications. */
  mobileSetHttps: (on: boolean) => invoke<MobileStatus>("mobile_set_https", { on }),
  /**
   * Set or change (a password) or turn off (null) the password a new phone
   * gives with its code. `dropDevices` disconnects the phones connected now.
   */
  mobilePassword: (password: string | null, on: boolean, dropDevices: boolean) =>
    invoke<MobileStatus>("mobile_password", { password, on, dropDevices }),
  /** Stop or resume web notifications to one connected device. */
  mobileDevicePush: (id: string, on: boolean) => invoke<MobileStatus>("mobile_device_push", { id, on }),
  /** The Mac's window is (or is no longer) the one in front: phones stay quiet meanwhile. */
  setWindowActive: (active: boolean) => invoke<void>("set_window_active", { active }),
  /** Crew's templates, then the user's. */
  listTemplates: () => invoke<Template[]>("list_templates"),
  /** Returns it as saved: a new one comes back with its id. */
  saveTemplate: (template: Template) => invoke<Template>("save_template", { template }),
  removeTemplate: (id: string) => invoke<void>("remove_template", { id }),
  /** The default AI and the ones a turn falls back to. Null until first saved. */
  getFallbackAis: () => invoke<unknown>("get_fallback_ais"),
  setFallbackAis: (list: { cli: string; model: string; effort: string; cmd: string; key?: string }[]) =>
    invoke<void>("set_fallback_ais", { list }),
  /** How each AI on that list stands, in its order: out of limit, or on a refused or empty API key. */
  getFallbackStandings: () => invoke<AiStanding[]>("get_fallback_standings"),
  listModels: (cli: string) => {
    let pending = modelLists.get(cli);
    if (!pending) {
      pending = invoke<ModelList>("list_models", { cli }).then(
        (list) => {
          // Ask again next time: the CLI may be installed while the app runs.
          if (!list.installed) modelLists.delete(cli);
          return list;
        },
        (err) => {
          modelLists.delete(cli);
          throw err;
        },
      );
      modelLists.set(cli, pending);
    }
    return pending;
  },
};
