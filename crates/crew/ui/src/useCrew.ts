import { newlySignedOut } from "./loginNotice";
import { cliLabel } from "./options";
import type { AnswerAttach } from "./answerFiles";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent,
} from "react";
import { watchHoldsSend } from "./watchView";
import { api, errMsg, newestOnly, oneAtATime, type NewLeadInput } from "./api";
import { holdMarks, withMark } from "./bookmarkHold";
import { missStreak } from "./connGrace";
import { daemonReplaced, listHealth, mayReload } from "./listHealth";
import {
  applyStop,
  heldFor,
  rollbackSend,
  sendKept,
  sendRowId,
  withUnaccepted,
  sendWaits,
  type HeldSend,
  type QueueAct,
} from "./sendGate";
import { randomFace } from "./avatar";
import { freeBotName, loadBotDefault } from "./botDefault";
import { canCarryChat, partsOf, type ClonePick } from "./cloneParts";
import type { NewBotProblem } from "./components/NewBotModal";
import type { NewGroup } from "./components/NewGroupModal";
import { openPendingOnFocus } from "./focusChat";
import { useT } from "./LocaleContext";
import { loadLastChat, pickOpenAgent, saveLastChat } from "./lastChat";
import { loadNotify } from "./notifyPref";
import { loadNoticeKeep } from "./noticeKeepPref";
import { publishBotSignals, publishBotUnread } from "./botSignals";
import { splashDone, splashStage, splashStep } from "./splash";
import { asleepOf, wokeBots } from "./rest";
import { needsRestAsk, type RestAsk, type RestChoice } from "./restSend";
import {
  botNotices,
  byRank,
  isAppTone,
  lifeAfterHover,
  noticeLife,
  NOTICE_LIFE_MS,
  pushNotice,
  withoutAppPile,
  type BotNoticeKind,
  type BotSnap,
  type IslandNotice,
  type PlainTone,
} from "./island";
import { loadRead, markRead, mergeRead, saveRead, unreadKeys } from "./readCursors";
import { isOnline, localAgents, remoteLabel } from "./remote";
import { useRemotes } from "./useRemotes";
import { keepSame } from "./stableList";
import {
  cutSince,
  heldWaiting,
  KEEP_ROWS,
  mergeAbove,
  mergeTail,
  patchSettled,
  pollStart,
  trimBounds,
  trimTail,
  windowOf,
  type PageWindow,
} from "./messagePage";
import { pendingChoiceId } from "./questionJump";
import { expectsAnswer, GROUPS_SYNC_MS, pollPace } from "./pollPace";
import { usePageHidden } from "./usePageHidden";
import {
  adoptMovedBots,
  adoptNewGroups,
  archiveSummary,
  firstOpenAgent,
  groupCwd,
  focusedGroupId,
  groupIdOf,
  leadLeft,
  itemKey,
  layoutChanged,
  applyOrder,
  moveGroup,
  moveItem,
  newGroupId,
  normalizeGroups,
  orderedSlots,
  parseItemKey,
  pruneLayout,
  railSlots,
  setGroupFolder,
  adoptLeads,
  setGroupWorktree,
  groupWorktree,
  settleLeads,
  toPersist,
  UNGROUPED_ID,
  uniqueGroupName,
  visibleUngroupedKeys,
  withBotBack,
  withGroupAt,
  withoutBot,
  withoutGroups,
  type RailLayout,
} from "./groups";
import type {
  SpawnPick,
  AgentInfo,
  ChatMessage,
  CliKind,
  ArchivedGroup,
  ConfirmKind,
  CtxKind,
  EditResult,
  FocusTarget,
  Group,
  Kind,
  PaneTab,
  RemoteJoin,
  Routine,
  SearchHit,
  SkillUse,
  BookmarkPart,
} from "./types";
import type { Steer } from "./deliveryPref";

type Ctx = {
  open: boolean;
  x: number;
  y: number;
  id: string | null;
  kind: CtxKind;
};

/** How often the unread dots catch up with what other devices read. */
const READ_SYNC_MS = 5000;
/**
 * Rows a chat loads when it opens, and the page it keeps while the reader
 * stays at the bottom. Older ones come as they scroll up. A long chat sent
 * whole held up every switch and every poll.
 */
export const PAGE_ROWS = 200;
/** Chats kept in memory, so going back to one shows it at once. */
const CACHED_CHATS = 8;

/** How often the archived groups are read, for one put away elsewhere. */
const ARCHIVED_SYNC_MS = 3000;
/** When this window last reloaded itself for a bot list that never came (sessionStorage). */
const STUCK_RELOAD_KEY = "crew.stuckReloadAt";

/** A move that takes a group's lead out of it, held for the user's yes. */
type LeadMove = {
  kind: Kind;
  id: string;
  to: string | null;
  beforeKey?: string | null;
  /** Into a group made for it. */
  newGroup: boolean;
  /** What the move brings along (the sidebar's), done only with it. */
  then?: () => void;
};

export function useCrew() {
  const t = useT();
  const [agents, setAgents] = useState<AgentInfo[]>([]);
  const [selected, setSelected] = useState<string | null>(loadLastChat);
  const [selectedKind, setSelectedKind] = useState<Kind>("agent");
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  // Right after a switch, `messages` are still the last chat's.
  const [messagesFor, setMessagesFor] = useState<string | null>(null);
  // The first bot list is in: the splash moves on to the chat.
  const [listed, setListed] = useState(false);
  const [query, setQuery] = useState("");
  const [stick, setStick] = useState(true);
  const stickRef = useRef(stick);
  stickRef.current = stick;
  const [connected, setConnected] = useState<boolean | null>(null);
  const [connDetail, setConnDetail] = useState(() => t("conn.checking"));
  const [paneOpen, setPaneOpen] = useState(false);
  const [paneTab, setPaneTab] = useState<PaneTab>("info");
  const [confirmOpen, setConfirmOpen] = useState(false);
  const [confirmKind, setConfirmKind] = useState<ConfirmKind>("reset");
  const [confirmId, setConfirmId] = useState<string | null>(null);
  /** A group's lead the user is moving out of it, until they say so. */
  const [leadMove, setLeadMove] = useState<LeadMove | null>(null);
  const [newBotOpen, setNewBotOpen] = useState(false);
  const [newBotPlace, setNewBotPlace] = useState<string | null>(null);
  const [newGroupOpen, setNewGroupOpen] = useState(false);
  /** Bots being made from a template: their group already holds them. */
  const makingKeys = useRef(new Set<string>());
  /** The New group dialog is making bots: it does not close until they are made. */
  const newGroupBusy = useRef(false);
  const groupSettingsBusy = useRef(false);
  /** The bot the duplicate dialog is open for. */
  const [cloneId, setCloneId] = useState<string | null>(null);
  const [remoteAddOpen, setRemoteAddOpen] = useState(false);
  const { remotes, refreshRemotes } = useRemotes();
  const [groupSettingsId, setGroupSettingsId] = useState<string | null>(null);
  const [islands, setIslands] = useState<IslandNotice[]>([]);
  const [ctx, setCtx] = useState<Ctx>({
    open: false,
    x: 0,
    y: 0,
    id: null,
    kind: "agent",
  });
  const [groups, setGroups] = useState<Group[]>([]);
  /** Groups put away with their bots, shown under the rail until restored. */
  const [archived, setArchived] = useState<ArchivedGroup[]>([]);
  const [ungrouped, setUngrouped] = useState<string[]>([]);
  const [order, setOrder] = useState<string[] | undefined>();
  const [pendingRenameId, setPendingRenameId] = useState<string | null>(null);
  const [searchHits, setSearchHits] = useState<SearchHit[]>([]);
  const [highlightId, setHighlightId] = useState<string | null>(null);
  /** The picture or card the jump is to, inside that message. */
  const [highlightPart, setHighlightPart] = useState<BookmarkPart | null>(null);
  const highlightRef = useRef(highlightId);
  highlightRef.current = highlightId;
  /** Waiting cards that sit above the loaded rows, per chat. */
  const waitingRows = useRef(new Map<string, ChatMessage[]>());
  /** Rows a chat took to fill the screen at the bottom, per chat. A trim keeps at least these. */
  const filledRows = useRef(new Map<string, number>());
  const [outsideAskId, setOutsideAskId] = useState<string | null>(null);
  // Bumps when a person opens a chat, so the composer takes the caret.
  // The chat already on screen counts: the click had moved focus away.
  const [composerFocus, setComposerFocus] = useState(0);
  const [readMap, setReadMap] = useState(loadRead);
  // A group whose head was clicked. Opening any chat lets go of it.
  const [pinnedGroup, setPinnedGroup] = useState<string | null>(null);

  const selectedRef = useRef({ id: selected, kind: selectedKind });
  selectedRef.current = { id: selected, kind: selectedKind };
  const faceSave = useRef(Promise.resolve());
  const paneOpenRef = useRef(paneOpen);
  paneOpenRef.current = paneOpen;
  const newGroupOpenRef = useRef(newGroupOpen);
  newGroupOpenRef.current = newGroupOpen;
  const cloneIdRef = useRef(cloneId);
  cloneIdRef.current = cloneId;
  const remoteAddOpenRef = useRef(remoteAddOpen);
  remoteAddOpenRef.current = remoteAddOpen;
  const groupSettingsRef = useRef(groupSettingsId);
  groupSettingsRef.current = groupSettingsId;
  const confirmOpenRef = useRef(confirmOpen);
  confirmOpenRef.current = confirmOpen;
  // Bots whose remove was confirmed. A save still in flight must not toast.
  const removing = useRef(new Set<string>());
  const newBotOpenRef = useRef(newBotOpen);
  newBotOpenRef.current = newBotOpen;
  const ctxOpenRef = useRef(ctx.open);
  ctxOpenRef.current = ctx.open;
  // Bots that were asleep in the last list, to say when their limit ends.
  const sleepers = useRef(new Map<string, string>());
  const signedOut = useRef(new Set<string>());
  const [restAsk, setRestAsk] = useState<RestAsk | null>(null);
  const restResolve = useRef<((choice: RestChoice) => void) | null>(null);
  const agentsRef = useRef(agents);
  const quickBusy = useRef(false);
  agentsRef.current = agents;
  const listAgents = useRef(newestOnly(api.listAgents)).current;
  const marks = useRef(holdMarks()).current;
  const getPage = useRef(newestOnly(api.getMessagesPage)).current;
  // Per chat: where its loaded rows start in the transcript, and the rows
  // last shown, newest chat last.
  const windows = useRef(new Map<string, PageWindow>());
  const shownRows = useRef(new Map<string, ChatMessage[]>());
  const [olderRows, setOlderRows] = useState(0);
  const loadingOlder = useRef(false);
  /** Settles when the page being brought in above is in. */
  const olderRun = useRef<Promise<void> | null>(null);
  const pollMessages = useRef(oneAtATime()).current;
  const pollPing = useRef(oneAtATime()).current;
  const pollList = useRef(oneAtATime()).current;
  const pingMisses = useRef(missStreak()).current;
  const listState = useRef(listHealth()).current;
  const daemonPid = useRef<number | null>(null);
  const groupTries = useRef(0);
  const notedAt = useRef(new Map<string, number>());
  const groupsRef = useRef<RailLayout>({ groups, ungrouped, order });
  groupsRef.current = order ? { groups, ungrouped, order } : { groups, ungrouped };
  const groupsLoaded = useRef(false);
  /** Layout writes started, and those not landed yet: a read of the file
      taken across one of them is older than the window. */
  const layoutWrites = useRef({ started: 0, open: 0 });
  /** The layout as the window last read or wrote it: what its next write
      changes, and so what it leaves to the daemon. */
  const layoutBase = useRef<Group[] | null>(null);
  const focusedGroup = focusedGroupId(groups, pinnedGroup, selectedKind, selected);
  const focusedGroupRef = useRef(focusedGroup);
  focusedGroupRef.current = focusedGroup;
  // Each notice in the stack has its own clock. While the pointer is on the
  // stack every clock stands still: `end` is when it would have closed,
  // `left` how much was left when the pointer came.
  const islandClocks = useRef(
    new Map<number, { timer: number | null; end: number; left: number | null }>(),
  );
  const islandHeld = useRef(false);
  const islandsRef = useRef<IslandNotice[]>([]);
  const islandSeq = useRef(0);
  const botSnaps = useRef(new Map<string, BotSnap>());
  const actingQueued = useRef(new Set<string>());
  const [queueActs, setQueueActs] = useState<Record<string, QueueAct>>({});
  const heldSends = useRef<HeldSend[]>([]);
  const sendSeq = useRef(0);

  const currentAgent = useMemo(() => {
    if (selectedKind !== "agent" || !selected) return null;
    return agents.find((a) => a.id === selected) ?? null;
  }, [agents, selected, selectedKind]);

  const unread = useMemo(
    () => unreadKeys(readMap, agents, selectedKind, selected),
    [readMap, agents, selectedKind, selected],
  );

  // Where the reader had got to when this chat opened. Taken before the
  // effect below moves the cursor to the end.
  const [openedRead, setOpenedRead] = useState<{ key: string; ts: number } | null>(
    null,
  );
  useEffect(() => {
    if (selected) saveLastChat(selected);
  }, [selected]);

  // The cursors other devices left in the daemon. A phone that last saw a
  // chat yesterday would otherwise open it at yesterday's line, far up or at
  // the very top, though the chat was read on the laptop since.
  const readMapRef = useRef(readMap);
  readMapRef.current = readMap;
  const adoptRead = useCallback((other: unknown) => {
    setReadMap((prev) => {
      const next = mergeRead(prev, other);
      if (next === prev) return prev;
      saveRead(next);
      return next;
    });
  }, []);

  useEffect(() => {
    if (!selected) return;
    const key = itemKey(selectedKind, selected);
    // This device's place, before the effect below moves it to the end.
    const mine = readMapRef.current[key] ?? 0;
    let gone = false;
    api.readMarks().then(
      (marks) => {
        if (gone) return;
        adoptRead(marks);
        setOpenedRead({ key, ts: Math.max(mine, marks?.[key] ?? 0) });
      },
      () => {
        if (!gone) setOpenedRead({ key, ts: mine });
      },
    );
    return () => {
      gone = true;
    };
  }, [selected, selectedKind]);

  // Tell the other devices once this chat's place is taken: sent sooner, it
  // could land first and make the chat look read before it opened.
  const pushedRead = useRef<Record<string, number>>({});
  // The ref is for listeners and polls that outlive a render.
  const [bookmarksOpen, setBookmarksOpen] = useState(false);
  const bookmarksOpenRef = useRef(false);
  // Counts the bookmark presses the daemon has answered.
  const [bookmarkSaves, setBookmarkSaves] = useState(0);
  const readSyncedAt = useRef(0);
  const archivedSyncedAt = useRef(0);
  const groupsSyncedAt = useRef(0);
  useEffect(() => {
    if (!selected || openedRead?.key !== itemKey(selectedKind, selected)) return;
    const key = openedRead.key;
    const ts = readMap[key] ?? 0;
    if (ts <= (pushedRead.current[key] ?? 0)) return;
    pushedRead.current[key] = ts;
    api.markRead(key, ts).catch(() => {
      if (pushedRead.current[key] === ts) delete pushedRead.current[key];
    });
  }, [readMap, openedRead, selected, selectedKind]);

  useEffect(() => {
    if (!selected || bookmarksOpen) return;
    const ts = currentAgent?.last_ts || 0;
    if (!ts) return;
    setReadMap((prev) => {
      const next = markRead(prev, selectedKind, selected, ts);
      if (next === prev) return prev;
      saveRead(next);
      return next;
    });
  }, [selected, selectedKind, currentAgent?.last_ts, bookmarksOpen]);

  // A chat opened by any route moves the focus to its group.
  useEffect(() => setPinnedGroup(null), [selected, selectedKind]);

  // Opening the bot the island talks about, by any route, answers it.
  useEffect(() => {
    if (selectedKind === "agent" && selected) closeBotNotices(selected);
  }, [selected, selectedKind]);

  // So does coming back to the window with that bot's chat already open: a
  // notice raised while the window was away is read the moment it is seen.
  useEffect(() => {
    const seen = () => {
      const sel = selectedRef.current;
      // Seen means in front: on screen and focused, as `watching` reads it.
      if (bookmarksOpenRef.current) return;
      if (sel.kind !== "agent" || !sel.id || document.hidden || !document.hasFocus()) return;
      closeBotNotices(sel.id);
    };
    window.addEventListener("focus", seen);
    document.addEventListener("visibilitychange", seen);
    return () => {
      window.removeEventListener("focus", seen);
      document.removeEventListener("visibilitychange", seen);
    };
  }, []);

  // The faces keep a finished run's reaction going until the chat is seen.
  useEffect(() => {
    const keys = new Set(unread);
    publishBotUnread(
      agents.filter((a) => keys.has(itemKey("agent", a.id))).map((a) => a.id),
    );
  }, [unread, agents]);

  useEffect(() => {
    void api.setDockBadge(unread.length).catch(() => null);
  }, [unread.length]);

  const placeholder = !currentAgent
    ? t("composer.placeholder.generic")
    : currentAgent.remote
      ? t(
          isOnline(currentAgent)
            ? "composer.placeholder.remote"
            : "composer.placeholder.remoteOffline",
          { name: remoteLabel(currentAgent) },
        )
      : t("composer.placeholder.agent", {
          name: currentAgent.name || currentAgent.id,
        });

  const tRef = useRef(t);
  tRef.current = t;

  // The daemon ships a ready-made Korean sentence for the case where no window is
  // open; when the UI is up it renders the event in the language the user picked.
  function focusBody(hit: FocusTarget): string {
    const name = hit.name || "";
    if (hit.event === "done") return tRef.current("notify.done", { name });
    if (hit.event === "blocked") return tRef.current("notify.blocked", { name });
    if (hit.event === "routine_failed") {
      return tRef.current("notify.routineFailed", { name });
    }
    return hit.body;
  }

  // The notices under the titlebar, newest on top.
  function setStack(next: IslandNotice[]) {
    // App phrases already folded in leave on the next stack change too.
    const kept = withoutAppPile(next);
    islandsRef.current = kept;
    setIslands(kept);
  }

  function raiseIsland(
    next:
      | { kind: PlainTone; text: string }
      | { kind: BotNoticeKind; botId: string },
    life: number | null,
  ) {
    islandSeq.current += 1;
    const notice = {
      ...next,
      seq: islandSeq.current,
      stays: life === null,
      piled: false,
    } as IslandNotice;
    const { stack, dropped } = pushNotice(islandsRef.current, notice);
    for (const n of dropped) stopIslandClock(n.seq);
    setStack(stack);
    // One that stays still gives up its row after a while, into the pile.
    const ms = life ?? NOTICE_LIFE_MS;
    if (islandHeld.current) {
      islandClocks.current.set(notice.seq, { timer: null, end: 0, left: ms });
    } else startIslandClock(notice.seq, ms);
  }

  function startIslandClock(seq: number, life: number) {
    const timer = window.setTimeout(() => {
      const n = islandsRef.current.find((x) => x.seq === seq);
      if (n?.stays) pileIsland(seq);
      else closeIsland(seq);
    }, life);
    islandClocks.current.set(seq, { timer, end: Date.now() + life, left: null });
  }

  function pileIsland(seq: number) {
    stopIslandClock(seq);
    const n = islandsRef.current.find((x) => x.seq === seq);
    // An app phrase fades off its row. It does not fold into the pile.
    if (!n || isAppTone(n.kind)) {
      closeIsland(seq);
      return;
    }
    setStack(islandsRef.current.map((x) => (x.seq === seq ? { ...x, piled: true } : x)));
  }

  function clearPile() {
    setStack(islandsRef.current.filter((n) => !n.piled));
  }

  function stopIslandClock(seq: number) {
    const clock = islandClocks.current.get(seq);
    if (clock?.timer) window.clearTimeout(clock.timer);
    islandClocks.current.delete(seq);
  }

  function holdIsland() {
    if (islandHeld.current) return;
    islandHeld.current = true;
    const now = Date.now();
    for (const clock of islandClocks.current.values()) {
      if (clock.timer === null) continue;
      window.clearTimeout(clock.timer);
      clock.timer = null;
      clock.left = Math.max(0, clock.end - now);
    }
  }

  function releaseIsland() {
    if (!islandHeld.current) return;
    islandHeld.current = false;
    for (const [seq, clock] of [...islandClocks.current]) {
      if (clock.left !== null) startIslandClock(seq, lifeAfterHover(clock.left));
    }
  }

  function closeIsland(seq: number) {
    stopIslandClock(seq);
    if (!islandsRef.current.some((n) => n.seq === seq)) return;
    setStack(islandsRef.current.filter((n) => n.seq !== seq));
  }

  function closeBotNotices(botId: string) {
    for (const n of islandsRef.current) {
      if ("botId" in n && n.botId === botId) closeIsland(n.seq);
    }
  }

  /** `brief`: a word like "Copied" that only confirms what the user just did. */
  function showToast(text: string, tone: PlainTone = "ok", brief = false) {
    raiseIsland({ kind: tone, text }, noticeLife(tone, loadNoticeKeep(), brief));
  }

  function showError(err: unknown) {
    showToast(errMsg(err), "error");
  }

  // What the bots just did, for the island. Not the bot whose chat is in
  // front of the user: they see it there already.
  function noticeBots(list: AgentInfo[]) {
    // An AI's limit ended: its sleeping bots woke. One word for all of them.
    const { woke, next } = wokeBots(sleepers.current, list);
    sleepers.current = next;
    for (const w of woke) showToast(t("rest.woke", { ai: w.cli, n: String(w.n) }), "ok");
    // A CLI's sign-in ran out: one word for all its bots.
    const out = newlySignedOut(signedOut.current, list);
    signedOut.current = out.next;
    for (const cli of out.fresh) showToast(t("login.island", { ai: cliLabel(cli as CliKind, t) }), "warn");
    const { notices, snaps } = botNotices(botSnaps.current, list, Date.now());
    botSnaps.current = snaps;
    const sel = selectedRef.current;
    const watching = (id: string) =>
      !bookmarksOpenRef.current &&
      sel.kind === "agent" && sel.id === id && document.hasFocus() && !document.hidden;
    const keep = loadNoticeKeep();
    const fresh = notices.filter((n) => !watching(n.botId));
    for (const n of byRank(fresh)) raiseIsland(n, noticeLife(n.kind, keep));
    // A question answered or an approval given somewhere else lets its notice go.
    const said = new Set(fresh.map((n) => n.botId));
    for (const cur of islandsRef.current) {
      if (!("botId" in cur) || said.has(cur.botId)) continue;
      const snap = snaps.get(cur.botId);
      const over =
        !snap ||
        (cur.kind === "question" && !snap.asking) ||
        (cur.kind === "blocked" && snap.status !== "blocked") ||
        (cur.kind === "failure" && snap.status === "working");
      if (over) closeIsland(cur.seq);
    }
  }

  function hideCtx() {
    setCtx((c) => ({ ...c, open: false, id: null, kind: "agent" }));
  }

  function closePane() {
    setPaneOpen(false);
  }

  function closeConfirm() {
    setConfirmOpen(false);
    setConfirmId(null);
    setConfirmKind("reset");
  }

  function openNewBot(groupId?: string | null) {
    setNewBotPlace(groupId || null);
    setNewBotOpen(true);
  }

  function closeNewBot() {
    setNewBotPlace(null);
    setNewBotOpen(false);
  }

  function pinCwd(id: string, cwd: string) {
    void api.setCwd(id, cwd).then(() => refreshList()).catch((err) => showError(err));
  }

  function focusComposer() {
    setComposerFocus((n) => n + 1);
  }

  /** Shows a bookmark at once; a refusal takes it back and says why. */
  function setBookmark(agent: string, id: string, on: boolean, part?: BookmarkPart) {
    const show = (to: boolean) =>
      setAgents((prev) => prev.map((a) => withMark(a, id, a.id === agent ? to : null, part)));
    const press = marks.press(agent, id, on, part);
    show(on);
    api.setBookmark(agent, id, on, part).then(
      () => {
        press.kept();
        setBookmarkSaves((n) => n + 1);
      },
      (err) => {
        const back = press.refused();
        if (back !== null) show(back);
        showToast(errMsg(err), "error");
      },
    );
  }

  /** The bookmark list takes the chat's place: nothing in the chat counts as seen. */
  function openBookmarks() {
    bookmarksOpenRef.current = true;
    setBookmarksOpen(true);
    closePane();
  }

  function closeBookmarks() {
    bookmarksOpenRef.current = false;
    setBookmarksOpen(false);
  }

  /** `focus: false` leaves the keys where they are, as a click on a split half does. */
  function selectAgent(id: string, highlight: string | null = null, focus = true, part: BookmarkPart | null = null) {
    closeBookmarks();
    // The chat may already be open, so the selection effect would not run.
    setPinnedGroup(null);
    selectedRef.current = { id, kind: "agent" };
    setSelected(id);
    setSelectedKind("agent");
    setStick(!highlight);
    setHighlightId(highlight);
    setHighlightPart(part);
    closePane();
    if (focus) focusComposer();
    void refreshMessages();
  }

  /** A forwarded message's card: to the original, or a word that it is not there. */
  async function openForwardOrigin(chat: string, id: string) {
    const known = agentsRef.current.some((a) => a.id === chat);
    const page = known ? await api.getMessagesPage(chat, { tail: 1, need: id }).catch(() => null) : null;
    // A read that failed says nothing about the row: the jump looks for it itself.
    if (known && (!page || page.messages.some((m) => m.id === id))) selectAgent(chat, id);
    else showToast(t("forward.gone"), "warn");
  }

  function openPane(id: string, tab: PaneTab) {
    const a = agentsRef.current.find((x) => x.id === id);
    // A teammate's bot has no settings, routines or memory on this PC.
    if (!a || a.remote) return;
    closeBookmarks();
    selectedRef.current = { id, kind: "agent" };
    setSelected(id);
    setSelectedKind("agent");
    setPaneTab(tab);
    setPaneOpen(true);
  }

  function openInfo(id: string) {
    openPane(id, "info");
  }

  function openRoutines(id: string) {
    openPane(id, "routines");
  }

  function openConfirm(id: string, kind: ConfirmKind = "reset") {
    if (!id) return;
    setConfirmId(id);
    setConfirmKind(kind);
    setConfirmOpen(true);
  }

  function showCtx(e: MouseEvent, id: string | null, kind: CtxKind) {
    setCtx({ open: true, x: e.clientX, y: e.clientY, id, kind });
  }

  function showCreateMenu(e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    setCtx({
      open: true,
      x: Math.round(r.right - 168),
      y: Math.round(r.bottom + 4),
      id: null,
      kind: "create",
    });
  }

  function showSplitMenu(e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    setCtx({
      open: true,
      x: Math.round(r.right - 168),
      y: Math.round(r.bottom + 4),
      id: null,
      kind: "split",
    });
  }

  /** The "..." on a folder head opens the same menu as a right click, under it. */
  function showGroupMenu(e: MouseEvent, id: string) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    setCtx({
      open: true,
      x: Math.round(r.left),
      y: Math.round(r.bottom + 4),
      id,
      kind: "group",
    });
  }

  /** Resolves once the file is written; most callers do not wait. */
  function persistLayout(raw: RailLayout): Promise<void> {
    // A bot that moved out of its group no longer leads it.
    const next = settleLeads(raw);
    const groupsOnly = next.groups.filter((g) => g.id !== UNGROUPED_ID);
    const layout = applyOrder(
      groupsOnly,
      orderedSlots({
        groups: groupsOnly,
        ungrouped: next.ungrouped,
        order: next.order,
      }),
    );
    groupsLoaded.current = true;
    groupsRef.current = layout;
    setGroups(layout.groups);
    setUngrouped(layout.ungrouped);
    setOrder(layout.order);
    const writes = layoutWrites.current;
    writes.started += 1;
    writes.open += 1;
    const out = toPersist(layout);
    return api
      .setGroups(out, layoutBase.current)
      .then(() => {
        layoutBase.current = out;
      })
      .catch((err) => showError(err))
      .finally(() => {
        writes.open -= 1;
      });
  }

  function createGroup(withItem?: { kind: Kind; id: string } | null) {
    const current = groupsRef.current;
    const id = newGroupId(current.groups.map((g) => g.id));
    const name = uniqueGroupName(current.groups, t("group.new"));
    const key = withItem ? itemKey(withItem.kind, withItem.id) : null;
    if (!key) {
      persistLayout({
        groups: [
          ...current.groups,
          { id, name, collapsed: false, items: [], worktree: "on" },
        ],
        ungrouped: current.ungrouped,
        order: current.order,
      });
    } else {
      const visual = visibleUngroupedKeys(
        current.groups,
        current.ungrouped,
        localAgents(agentsRef.current),
      );
      const stripped = moveItem(current, key, null, null, visual);
      persistLayout({
        groups: [
          ...stripped.groups,
          { id, name, collapsed: false, items: [key], worktree: "on" },
        ],
        ungrouped: stripped.ungrouped.filter((k) => k !== key),
        order: stripped.order,
      });
    }
    setPendingRenameId(id);
  }

  function openNewGroup() {
    setNewGroupOpen(true);
  }

  function closeNewGroup() {
    if (newGroupBusy.current) return;
    setNewGroupOpen(false);
  }

  async function pickFolder(): Promise<string | null> {
    try {
      return await api.pickFolder();
    } catch (err) {
      showError(err);
      return null;
    }
  }

  /**
   * A group from the New group dialog, made by the daemon with its lead in
   * one request: both are there or neither is, and the group's worktree
   * choice and notes are in place for the lead's first turn. The lead's id
   * is reserved and kept from the sidebar's clean-up until the bot list has
   * it. On success the dialog closes and the lead's chat opens; otherwise
   * resolves to why, and the dialog says it.
   */
  async function createNamedGroup(made: NewGroup): Promise<string | null> {
    newGroupBusy.current = true;
    let key: string | null = null;
    try {
      const name = made.name.trim();
      if (!name) return t("error.nameRequired");
      const [id] = await api.reserveAgentIds([made.lead.name]);
      if (!id) return t("newGroup.noId");
      key = itemKey("agent", id);
      makingKeys.current.add(key);
      let group: Group;
      try {
        group = await api.createGroup({
          name,
          folder: made.path.trim() || null,
          newLead: { ...made.lead, id },
          worktree: made.worktree,
          memory: made.memory.trim() ? made.memory : null,
        });
      } catch (err) {
        return errMsg(err);
      }
      // Made. What follows only shows it: a read that fails here is caught up
      // by the next poll, and must not read as a failure that invites a
      // second group.
      setNewGroupOpen(false);
      const lead = group.lead ?? id;
      try {
        await refreshList();
        makingKeys.current.delete(key);
        key = null;
        await syncGroups();
      } catch (err) {
        console.error("createNamedGroup: show the new group", err);
      }
      selectedRef.current = { id: lead, kind: "agent" };
      setSelected(lead);
      setSelectedKind("agent");
      setStick(true);
      setMessages([]);
      closePane();
      focusComposer();
      void refreshMessages().catch((err) => console.error("createNamedGroup: open the lead", err));
      return null;
    } catch (err) {
      return errMsg(err);
    } finally {
      if (key) makingKeys.current.delete(key);
      newGroupBusy.current = false;
    }
  }

  /**
   * The layout file as others left it: groups the daemon made, bots it moved,
   * leads it changed. Skipped while a write of this window is on its way.
   */
  async function syncGroups(cancelled: () => boolean = () => false) {
    if (!groupsLoaded.current) return;
    const writes = layoutWrites.current;
    if (writes.open > 0) return;
    const started = writes.started;
    const raw = await api.listGroups();
    if (cancelled()) return;
    const added = adoptNewGroups(groupsRef.current, raw);
    // Moves only from a file no write of this window crossed: one that
    // did may be older than what the window shows.
    const settled = writes.open === 0 && writes.started === started;
    const known = new Set(localAgents(agentsRef.current).map((a) => a.id));
    const moved = settled ? adoptMovedBots(added ?? groupsRef.current, raw, known) : null;
    const led = settled ? adoptLeads(moved ?? added ?? groupsRef.current, raw, layoutBase.current) : null;
    const next = led ?? moved ?? added;
    if (!next) return;
    await persistLayout(next);
  }

  /**
   * Who leads a group from now, through the daemon (`set_group_lead`): the
   * old lead's sub bots go to the new one, which the layout save cannot do.
   * `lead` is a bot of the group, `newLead` one to make in it, neither for
   * none. Resolves to the group's new lead, or throws why it did not change.
   */
  async function changeLead(
    groupId: string,
    lead: string | null,
    newLead: NewLeadInput | null = null,
  ): Promise<string | null> {
    let key: string | null = null;
    try {
      let made = newLead;
      if (newLead) {
        const [id] = await api.reserveAgentIds([newLead.name]);
        if (!id) throw new Error(t("newGroup.noId"));
        key = itemKey("agent", id);
        makingKeys.current.add(key);
        made = { ...newLead, id };
      }
      // A sub bot made lead is a plain bot from now: its chip and clean-up
      // line go with a fresh list, not the next poll.
      const wasSub = !!lead && !!agentsRef.current.find((a) => a.id === lead)?.sub;
      const group = await api.setGroupLead(groupId, lead, made);
      // Changed. Showing it may fail and is caught up by the next poll; it
      // must not read as a failure that invites making a lead again.
      try {
        if (made || wasSub) await refreshList();
        if (key) makingKeys.current.delete(key);
        key = null;
        await syncGroups();
      } catch (err) {
        console.error("changeLead: show the new lead", err);
      }
      return group.lead ?? null;
    } finally {
      if (key) makingKeys.current.delete(key);
    }
  }

  function openGroupSettings(id: string) {
    setGroupSettingsId(id);
  }

  function closeGroupSettings() {
    if (groupSettingsBusy.current) return;
    setGroupSettingsId(null);
  }

  /** The group settings are saving: they stay open until it is done. */
  function setGroupSettingsBusy(busy: boolean) {
    groupSettingsBusy.current = busy;
  }

  async function loadGroupMemory(id: string) {
    try {
      return await api.getGroupMemory(id);
    } catch (err) {
      showError(err);
      return "";
    }
  }

  /** A new folder becomes the working folder of the bots already inside, as
      if each had just moved in. Clearing it leaves their folders alone. */
  async function saveGroupSettings(
    id: string,
    fields: { path: string; memory: string; base: string; worktree: "on" | "off" },
  ): Promise<true | false | { conflict: string }> {
    const before = groupsRef.current.groups.find((g) => g.id === id);
    if (!before) return false;
    try {
      // Untouched notes are not written, so a bot's note since then stays and
      // a folder change still goes through.
      const same = fields.memory === fields.base;
      if (!same && !(await api.setGroupMemory(id, fields.memory, fields.base))) {
        // The dialog shows the latest and keeps what this save tried to write.
        return { conflict: await api.getGroupMemory(id) };
      }
    } catch (err) {
      showError(err);
      return false;
    }
    const folder = fields.path.trim();
    let layout = groupsRef.current;
    let changed = false;
    if (folder !== (groupCwd(before) ?? "")) {
      layout = setGroupFolder(layout, id, folder);
      changed = true;
      if (folder) {
        for (const key of before.items) {
          const item = parseItemKey(key);
          if (item?.kind === "agent") pinCwd(item.id, folder);
        }
      }
    }
    if (fields.worktree !== groupWorktree(before)) {
      layout = setGroupWorktree(layout, id, fields.worktree);
      changed = true;
    }
    if (changed) persistLayout(layout);
    showToast(t("memory.saved"), "ok", true);
    return true;
  }

  function renameGroup(id: string, name: string) {
    const trimmed = name.trim();
    if (!trimmed) return;
    persistLayout({
      groups: groupsRef.current.groups.map((g) =>
        g.id === id ? { ...g, name: trimmed } : g,
      ),
      ungrouped: groupsRef.current.ungrouped,
      order: groupsRef.current.order,
    });
  }

  /**
   * Groups put away, from the daemon. One put away elsewhere (`crew group
   * archive`, another window) is gone from the rail here too, or the next save
   * would write its empty folder back.
   */
  async function refreshArchived() {
    try {
      const list = await api.listArchivedGroups();
      setArchived((prev) => keepSame(prev, list));
      const away = new Set(list.filter((g) => !g.solo).map((g) => g.id));
      const current = groupsRef.current;
      if (groupsLoaded.current && current.groups.some((g) => away.has(g.id))) {
        persistLayout(withoutGroups(current, away));
      }
    } catch (err) {
      console.error("refreshArchived", err);
    }
  }

  /** Put a group away. Its bots at work are stopped: the dialog asked first. */
  async function archiveGroup(id: string) {
    const current = groupsRef.current;
    const group = current.groups.find((g) => g.id === id);
    if (!group) return;
    const local = localAgents(agentsRef.current);
    const { working } = archiveSummary(group, local);
    const slot = railSlots(current.groups, current.ungrouped, local, current.order).indexOf(id);
    try {
      await api.archiveGroup(id, working > 0, slot >= 0 ? slot : null);
    } catch (err) {
      showError(err);
      await refreshList();
      return;
    }
    persistLayout(withoutGroups(groupsRef.current, new Set([id])));
    await refreshList();
    await refreshMessages();
    await refreshArchived();
  }

  /** Bring a group back, at the place the rail had it. */
  async function restoreArchivedGroup(id: string) {
    let back: { id: string; slot?: number | null };
    try {
      back = await api.restoreGroup(id);
    } catch (err) {
      showError(err);
      await refreshArchived();
      return;
    }
    // Its bots are in the list first, or the layout would be pruned of them.
    await refreshList();
    try {
      const raw = await api.listGroups();
      const layout = adoptNewGroups(groupsRef.current, raw) ?? groupsRef.current;
      const local = localAgents(agentsRef.current);
      const slots = railSlots(layout.groups, layout.ungrouped, local, layout.order);
      persistLayout(withGroupAt(layout, back.id, slots, back.slot));
    } catch (err) {
      showError(err);
    }
    await refreshList();
    await refreshArchived();
  }

  /** The chat of a bot that left the list is no longer the open one. */
  function closeChatOf(id: string) {
    if (selectedRef.current.id !== id || selectedRef.current.kind !== "agent") return;
    selectedRef.current = { id: null, kind: "agent" };
    setSelected(null);
    setMessages([]);
  }

  /** Put one bot away. One at work is stopped: the dialog asked first. */
  async function archiveBot(id: string) {
    const agent = agentsRef.current.find((a) => a.id === id);
    const stop = agent?.status === "working" || agent?.status === "blocked";
    const current = groupsRef.current;
    const slot = groupIdOf(current.groups, "agent", id)
      ? -1
      : railSlots(current.groups, current.ungrouped, localAgents(agentsRef.current), current.order)
          .indexOf(itemKey("agent", id));
    // The info sheet's late save must not reach a bot that is leaving.
    removing.current.add(id);
    try {
      await api.archiveBot(id, stop, slot >= 0 ? slot : null);
    } catch (err) {
      removing.current.delete(id);
      showError(err);
      await refreshList();
      return;
    }
    closeChatOf(id);
    persistLayout(withoutBot(groupsRef.current, id));
    await refreshList();
    await refreshMessages();
    await refreshArchived();
  }

  /** Bring a bot back, to the group and place it had. */
  async function restoreArchivedBot(id: string) {
    let back: { group?: string | null; slot?: number | null };
    try {
      back = await api.restoreBot(id);
    } catch (err) {
      showError(err);
      await refreshArchived();
      return;
    }
    removing.current.delete(id);
    // It is in the list first, or the layout would be pruned of it.
    await refreshList();
    try {
      const raw = await api.listGroups();
      const layout = adoptNewGroups(groupsRef.current, raw) ?? groupsRef.current;
      const local = localAgents(agentsRef.current);
      const slots = railSlots(layout.groups, layout.ungrouped, local, layout.order);
      persistLayout(withBotBack(layout, id, back.group, slots, back.slot));
    } catch (err) {
      showError(err);
    }
    await refreshList();
    await refreshArchived();
  }

  function removeGroup(id: string) {
    const current = groupsRef.current;
    const gone = current.groups.find((g) => g.id === id);
    const items = (gone?.items || []).filter((k) => parseItemKey(k));
    const slots = orderedSlots(current).flatMap((k) => (k === id ? items : [k]));
    persistLayout(
      applyOrder(
        current.groups.filter((g) => g.id !== id),
        slots,
      ),
    );
    void api.removeGroupMemory(id).catch((err) => showError(err));
  }

  function moveToGroup(
    kind: Kind,
    id: string,
    groupId: string | null,
    beforeKey?: string | null,
  ) {
    // A teammate's bot sits under its router, not in the folders.
    if (agentsRef.current.find((a) => a.id === id)?.remote) return;
    const current = groupsRef.current;
    const fromId = groupIdOf(current.groups, kind, id);
    const visual = visibleUngroupedKeys(
      current.groups,
      current.ungrouped,
      localAgents(agentsRef.current),
    );
    persistLayout(moveItem(current, itemKey(kind, id), groupId, beforeKey, visual));
    if (kind !== "agent" || !groupId || groupId === fromId) return;
    const dest = groupCwd(current.groups.find((g) => g.id === groupId));
    const prev = groupCwd(current.groups.find((g) => g.id === fromId));
    if (dest && dest !== prev) pinCwd(id, dest);
  }

  /** Every move the user makes goes through here: one that takes a group's
      lead out of it waits for a yes, and leaves that group with no lead. */
  function askMove(
    kind: Kind,
    id: string,
    groupId: string | null,
    beforeKey?: string | null,
    then?: () => void,
  ) {
    if (leadLeft(groupsRef.current.groups, kind, id, groupId)) {
      setLeadMove({ kind, id, to: groupId, beforeKey, newGroup: false, then });
      return;
    }
    moveToGroup(kind, id, groupId, beforeKey);
    then?.();
  }

  /** A new group, with the bot it is made for, asked first as `askMove`. */
  function askNewGroup(withItem?: { kind: Kind; id: string } | null) {
    if (withItem && leadLeft(groupsRef.current.groups, withItem.kind, withItem.id, null)) {
      setLeadMove({ kind: withItem.kind, id: withItem.id, to: null, newGroup: true });
      return;
    }
    createGroup(withItem);
  }

  function confirmLeadMove() {
    const move = leadMove;
    setLeadMove(null);
    if (!move) return;
    if (move.newGroup) createGroup({ kind: move.kind, id: move.id });
    else moveToGroup(move.kind, move.id, move.to, move.beforeKey);
    move.then?.();
  }

  function cancelLeadMove() {
    setLeadMove(null);
  }

  function reorderGroup(id: string, beforeId: string | null) {
    const next = moveGroup(groupsRef.current, id, beforeId);
    if (next === groupsRef.current) return;
    persistLayout(next);
  }

  function toggleGroup(id: string) {
    persistLayout({
      groups: groupsRef.current.groups.map((g) =>
        g.id === id ? { ...g, collapsed: !g.collapsed } : g,
      ),
      ungrouped: groupsRef.current.ungrouped,
      order: groupsRef.current.order,
    });
  }

  /** Make `botId` lead the group it sits in, or clear that group's lead. */
  function setLead(groupId: string, botId: string | null) {
    void changeLead(groupId, botId).catch((err) => showError(err));
  }

  function itemGroupId(kind: Kind, id: string): string | null {
    return groupIdOf(groups, kind, id);
  }

  useEffect(() => {
    const q = query.trim();
    if (q.length < 2) {
      setSearchHits([]);
      return;
    }
    // A search for an earlier query can answer after this one.
    let stale = false;
    const t = window.setTimeout(() => {
      void api
        .searchCrew(q)
        .catch(() => [])
        .then((hits) => {
          if (!stale) setSearchHits(hits);
        });
    }, 160);
    return () => {
      stale = true;
      window.clearTimeout(t);
    };
  }, [query]);

  function openSearchHit(hit: SearchHit) {
    if (hit.kind === "bot") {
      selectAgent(hit.id);
      return;
    }
    if (hit.kind === "routine") {
      const agent = hit.id.split(":")[0];
      if (agent) {
        selectAgent(agent);
        openRoutines(agent);
      }
      return;
    }
    if (hit.kind === "message" || hit.kind === "tool") {
      const parsed = parseMessageHit(hit.id);
      if (!parsed) return;
      selectAgent(parsed.id, parsed.messageId);
    }
  }

  // The open chat survives a restart. A bot that is no longer in the list
  // waits for the folder layout, then the window opens the first visible row.
  function applyOpenAgent(list: AgentInfo[]) {
    const ready = groupsLoaded.current;
    const sel = pickOpenAgent(
      selectedRef.current.id,
      loadLastChat(),
      list,
      ready
        ? firstOpenAgent(
            groupsRef.current.groups,
            groupsRef.current.ungrouped,
            localAgents(list),
            groupsRef.current.order,
          )
        : null,
      ready,
    );
    selectedRef.current = { id: sel, kind: "agent" };
    setSelected(sel);
    setSelectedKind("agent");
    if (paneOpenRef.current && !list.some((x) => x.id === sel)) {
      setPaneOpen(false);
    }
  }

  const refreshList = useCallback(async () => {
    const asked = marks.ask();
    const got = await listAgents();
    if (!got) return;
    // A list asked for before a bookmark press was saved still has the old mark.
    const list = marks.apply(got, asked);
    setListed(true);
    // Before the list state, so a face sees its status and signal together.
    publishBotSignals(list);
    noticeBots(list);
    // A bot at work is polled five times a second, mostly to the same answer.
    setAgents((prev) => keepSame(prev, list));
    if (groupsLoaded.current) {
      const pruned = pruneLayout(groupsRef.current, localAgents(list), makingKeys.current);
      if (layoutChanged(pruned, groupsRef.current)) persistLayout(pruned);
    }
    applyOpenAgent(list);
  }, []);

  // The open chat's rows as the daemon has them, one cached set per chat
  // opened lately; what is shown adds the sends it has not answered yet.
  const keep = (id: string, rows: ChatMessage[], win: PageWindow) => {
    const cache = shownRows.current;
    cache.delete(id);
    cache.set(id, rows);
    windows.current.set(id, win);
    while (cache.size > CACHED_CHATS) {
      const oldest = cache.keys().next().value;
      if (oldest === undefined) break;
      cache.delete(oldest);
      windows.current.delete(oldest);
      waitingRows.current.delete(oldest);
      filledRows.current.delete(oldest);
    }
  };
  const noteWaiting = (id: string, held: ChatMessage[]) => {
    if (held.length === 0) waitingRows.current.delete(id);
    else waitingRows.current.set(id, held);
  };
  const show = (id: string) => {
    if (selectedRef.current.id !== id) return;
    const rows = shownRows.current.get(id) ?? [];
    // A send the daemon has not answered stays on the end as a sending line
    // until its own row is in this snapshot.
    const shown = withUnaccepted(rows, heldFor(id, heldSends.current));
    setOlderRows(windows.current.get(id)?.start ?? 0);
    setMessages((prev) => keepSame(prev, shown));
    setMessagesFor(id);
    setOutsideAskId(pendingChoiceId(waitingRows.current.get(id) ?? []));
  };

  const refreshMessages = useCallback(async () => {
    const { id } = selectedRef.current;
    if (!id) {
      setMessages([]);
      setOutsideAskId(null);
      return;
    }
    const win = windows.current.get(id);
    const page = await getPage(
      id,
      win
        ? { start: pollStart(win, PAGE_ROWS), tail: PAGE_ROWS, rev: win.rev }
        : {
            tail: PAGE_ROWS,
            // The first page holds what came after the reader last looked,
            // so the chat can open on the first unread line.
            sinceTs: readMapRef.current[itemKey("agent", id)] ?? null,
          },
    );
    if (!page) return;
    const before = windows.current.get(id);
    if (before && cutSince(before, page)) {
      await retake(id, before);
      return;
    }
    // Nothing changed since the rows held were taken: none came to merge.
    // A card held above the page stays; this answer does not clear it.
    if (page.unchanged) {
      show(id);
      return;
    }
    // Merged with the rows held now: a page above may have come in meanwhile.
    const stamp = windows.current.get(id)?.start;
    const merged = mergeTail(windows.current.get(id), shownRows.current.get(id) ?? [], page);
    const patched = patchSettled(merged.rows, merged.win.start, page.start, page.waiting ?? []);
    let rowsNow = patched.rows;
    for (const miss of patched.missing) {
      const fresh = await api.getMessagesPage(id, {
        start: miss.at,
        end: miss.at + 1,
        tail: 1,
        need: miss.id,
      }).catch(() => null);
      // An older page landed while this row was read: leave it for the next poll.
      if (windows.current.get(id)?.start !== stamp) return;
      const hit = fresh?.messages.find((m) => m.id === miss.id);
      if (!hit) continue;
      const at = rowsNow.findIndex((m) => m.id === miss.id);
      if (at >= 0) rowsNow = rowsNow.map((m, i) => (i === at ? hit : m));
    }
    if (windows.current.get(id)?.start !== stamp) return;
    let winNow = merged.win;
    let dropped: ChatMessage[] = [];
    // At the bottom, and not holding a jumped-to row: keep the last page or two.
    const bounds = trimBounds(PAGE_ROWS, KEEP_ROWS, filledRows.current.get(id) ?? 0);
    if (
      stickRef.current &&
      !highlightRef.current &&
      !loadingOlder.current &&
      rowsNow.length > bounds.keep
    ) {
      const trimmed = trimTail(winNow, rowsNow, bounds.keep, bounds.floor);
      rowsNow = trimmed.rows;
      winNow = trimmed.win;
      dropped = trimmed.held;
    }
    noteWaiting(id, heldWaiting(rowsNow, page.waiting ?? [], dropped));
    keep(id, rowsNow, winNow);
    show(id);
  }, []);

  /**
   * Old rows were removed from `id`'s chat: take the end of it again, as many
   * rows as were held, in place of what is held.
   */
  async function retake(id: string, before: PageWindow) {
    const tail = Math.max(PAGE_ROWS, shownRows.current.get(id)?.length ?? 0);
    const page = await api.getMessagesPage(id, { tail });
    // Taken again meanwhile by another poll.
    if (windows.current.get(id) !== before) return;
    filledRows.current.delete(id);
    noteWaiting(id, heldWaiting(page.messages, page.waiting ?? [], []));
    keep(id, page.messages, windowOf(page));
    show(id);
    // A jump to a line that was held until now.
    if (highlightRef.current) void noteRemoved(id, highlightRef.current);
  }

  /**
   * A jump to `need` found nothing. When the row is nowhere in the chat (the
   * retention setting removed it, or it was taken back), say so and go back to
   * the newest line.
   */
  async function noteRemoved(id: string, need: string) {
    if (shownRows.current.get(id)?.some((m) => m.id === need)) return;
    const page = await api.getMessagesPage(id, { tail: 1, need }).catch(() => null);
    if (!page || page.messages.some((m) => m.id === need)) return;
    if (selectedRef.current.id !== id || highlightRef.current !== need) return;
    setHighlightId(null);
    setStick(true);
    showToast(t("retention.gone"), "warn");
  }

  /**
   * Rows above the loaded ones: the page before them, or down to the row
   * `need` (a search hit, a quote, the archive). Only that slice comes, not
   * the rows already held.
   */
  const fetchAbove = useCallback(async (need: string | null) => {
    // A jump waits for the page on its way, then asks for what is still missing.
    // A scroll does not: it asks again by itself.
    while (olderRun.current) {
      if (!need) return;
      await olderRun.current;
      // Given up, or gone to another chat, while it waited.
      if (highlightRef.current !== need) return;
    }
    const { id } = selectedRef.current;
    if (!id) return;
    const win = windows.current.get(id);
    if (!win || win.start === 0) return;
    loadingOlder.current = true;
    let done = () => {};
    olderRun.current = new Promise<void>((resolve) => (done = resolve));
    let again = false;
    try {
      const page = await api.getMessagesPage(id, {
        start: need ? win.start : Math.max(0, win.start - PAGE_ROWS),
        end: win.start,
        tail: PAGE_ROWS,
        need,
      });
      const now = windows.current.get(id);
      if (!now || now.start !== win.start) return;
      if (cutSince(now, page)) {
        await retake(id, now);
        // A scroll asks again by itself; a jump is asked again here.
        again = !!need;
        return;
      }
      const merged = mergeAbove(now, shownRows.current.get(id) ?? [], page);
      const held = (waitingRows.current.get(id) ?? []).filter(
        (m) => !merged.rows.some((row) => row.id === m.id),
      );
      noteWaiting(id, held);
      // Pulled in at the bottom: the thread was too short to scroll, so a
      // trim must not take these rows away again.
      if (!need && stickRef.current) {
        filledRows.current.set(id, Math.max(filledRows.current.get(id) ?? 0, merged.rows.length));
      }
      keep(id, merged.rows, merged.win);
      show(id);
    } catch {
      // The next scroll asks again. A jump is given up, unless the reader has
      // since gone to another chat or line: its flash would wait for this row,
      // and pull them to it whenever it happened to load.
      if (need && selectedRef.current.id === id && highlightRef.current === need) {
        highlightRef.current = null;
        setHighlightId(null);
        showToast(tRef.current("thread.messageLoadFailed"), "error");
      }
    } finally {
      loadingOlder.current = false;
      olderRun.current = null;
      done();
      if (again) await fetchAbove(need);
    }
  }, []);

  /** The reader reached the top: the page before this one. */
  const loadOlder = useCallback(() => void fetchAbove(null), [fetchAbove]);

  // The splash index.html drew follows loading: the daemon answers, the list
  // lands, the open chat's rows are in. The connection banner sends it away.
  const splashAt = splashStep({ connected, listed, selected, messagesFor });
  useEffect(() => {
    if (splashAt === "done") splashDone();
    else if (splashAt !== 0) splashStage(splashAt);
  }, [splashAt]);

  // A chat opened before shows its rows at once; the poll brings it up to date.
  useLayoutEffect(() => {
    if (!selected) return;
    if (!shownRows.current.has(selected) || messagesFor === selected) return;
    show(selected);
  }, [selected]);

  // A row to show that is not loaded yet: fetch down to it.
  useEffect(() => {
    if (!highlightId || !selected || messagesFor !== selected) return;
    if (messages.some((m) => m.id === highlightId)) return;
    const need = highlightId;
    void fetchAbove(need).then(() => noteRemoved(selected, need));
  }, [highlightId, selected, messagesFor]);

  /** Asks about a line for a sleeping bot; resolves when the user picks. */
  function askRest(agent: string, asleep: RestAsk["asleep"]): Promise<RestChoice> {
    // A second line while the question is open takes the first one back.
    restResolve.current?.("cancel");
    return new Promise<RestChoice>((resolve) => {
      restResolve.current = resolve;
      setRestAsk({ agent, asleep });
    });
  }

  function answerRest(choice: RestChoice) {
    const resolve = restResolve.current;
    restResolve.current = null;
    setRestAsk(null);
    resolve?.(choice);
  }

  /** Keep a line for a sleeping bot; it joins the chat when the bot wakes. */
  async function holdLine(agent: string, raw: string, skills?: SkillUse[]): Promise<boolean> {
    sendSeq.current += 1;
    try {
      await api.holdMessage(agent, raw, sendRowId(sendSeq.current, Date.now()), skills);
      await refreshList();
      return true;
    } catch (err) {
      showError(err);
      return false;
    }
  }

  async function cancelHeld(id: string) {
    const { id: sel } = selectedRef.current;
    if (!sel) return;
    try {
      await api.cancelHeld(sel, id);
    } catch (err) {
      // Sent in the meantime: the list below says so.
      showError(err);
    }
    await refreshList();
  }

  async function onSend(raw: string, steer: Steer = false, skills?: SkillUse[]): Promise<boolean> {
    const { id: sel } = selectedRef.current;
    if (!sel) return false;
    // Its AI is out of its plan and nothing else can take the turn: ask first.
    // The composer cleared the line already; a "no" puts it back.
    const asleep = asleepOf(agentsRef.current.find((a) => a.id === sel));
    if (needsRestAsk(asleep)) {
      const choice = await askRest(sel, asleep);
      if (choice === "cancel") return false;
      if (choice === "later") return holdLine(sel, raw, skills);
    }
    sendSeq.current += 1;
    const now = Date.now();
    const held: HeldSend = {
      id: sendRowId(sendSeq.current, now),
      agent: sel,
      text: raw,
      skills,
      at: now,
      wait: sendWaits(agentsRef.current.find((a) => a.id === sel)?.status, steer !== false),
    };
    heldSends.current = [...heldSends.current, held];
    if (selectedRef.current.id === sel) {
      setMessages((prev) => withUnaccepted(prev, [held]));
    }
    let accepted = false;
    try {
      await api.sendMessage(sel, raw, steer, held.id, skills);
      accepted = true;
    } catch (err) {
      // A failed start can still leave the line queued. That is the waiting
      // row, so the composer must not also put the draft back. Asked straight,
      // not through the poll's newest-only gate, which can answer null.
      try {
        const next = await api.getMessages(sel);
        if (sendKept(next, held.id)) accepted = true;
        else showError(err);
      } catch {
        showError(err);
      }
    }
    // Drops the sending line too. Once the daemon row with its id is in, the
    // row is that one and this finds nothing; if it never came (a failed
    // send, a fetch that failed, another chat open), no line is left behind.
    // On failure the draft goes back.
    const release = () => {
      heldSends.current = heldSends.current.filter((h) => h.id !== held.id);
      setMessages((prev) => rollbackSend(prev, held.id).messages);
    };
    if (!accepted) {
      release();
      return false;
    }
    // Still held while this fetch runs, so a poll that left before the daemon
    // row existed cannot drop the bubble. The daemon row has the same id, so
    // it takes the line's place without a remount.
    try {
      if (selectedRef.current.id === sel) await refreshMessages();
    } catch (err) {
      showError(err);
    } finally {
      release();
    }
    return true;
  }

  async function stopAgent(agentId?: string) {
    const id =
      agentId ||
      (selectedRef.current.kind === "agent" ? selectedRef.current.id : null);
    if (!id) return;
    try {
      await api.stopAgent(id);
      // Stop adds no thread row. Whatever the daemon sends next is the thread.
      setMessages((prev) => applyStop(prev));
      await refreshList();
      await refreshMessages();
    } catch (err) {
      showError(err);
    }
  }

  /** A waiting line's button shows as pressed from the click until the daemon answers. */
  function markQueued(messageId: string, act: QueueAct | null) {
    setQueueActs(({ [messageId]: _, ...rest }) => (act ? { ...rest, [messageId]: act } : rest));
  }

  async function actOnQueued(messageId: string, act: "cancel" | "send") {
    const { id } = selectedRef.current;
    // A double click would otherwise report the first press's row as gone.
    if (!id || actingQueued.current.has(messageId)) return;
    actingQueued.current.add(messageId);
    markQueued(messageId, act);
    let done = false;
    try {
      await (act === "cancel" ? api.cancelQueued : api.sendQueued)(id, messageId);
      done = true;
      await refreshMessages();
    } catch (err) {
      if (!done && errMsg(err).includes("no longer waiting")) {
        showToast(t(act === "cancel" ? "thread.cancelTooLate" : "thread.sendTooLate"), "warn");
      } else {
        showError(err);
      }
      await refreshMessages().catch(showError);
    } finally {
      actingQueued.current.delete(messageId);
      // A cancelled row is on its way out: its buttons must not come back
      // while an older poll still draws it.
      if (!done || act === "send") markQueued(messageId, null);
    }
  }

  const cancelQueued = (messageId: string) => actOnQueued(messageId, "cancel");
  const sendQueued = (messageId: string) => actOnQueued(messageId, "send");

  async function editQueued(messageId: string, raw: string, skills?: SkillUse[]): Promise<EditResult> {
    const { id } = selectedRef.current;
    if (!id) return "failed";
    markQueued(messageId, "edit");
    try {
      await api.editQueued(id, messageId, raw, skills);
    } catch (err) {
      showError(err);
      // Only one that went out leaves the edit to send anew. One still waiting
      // keeps the edit open, so it cannot go out twice.
      const rows = await api.getMessages(id).catch(() => null);
      return rows && !rows.find((m) => m.id === messageId)?.queued ? "gone" : "failed";
    } finally {
      markQueued(messageId, null);
    }
    void refreshMessages().catch(showError);
    return "saved";
  }

  async function approveAgent(allow: boolean, agentId?: string, always = false) {
    const id =
      agentId ||
      (selectedRef.current.kind === "agent" ? selectedRef.current.id : null);
    if (!id) return;
    try {
      await api.approveAgent(id, allow, always);
      await refreshList();
      await refreshMessages();
    } catch (err) {
      showError(err);
    }
  }

  async function answerChoice(
    agentId: string,
    messageId: string,
    answers: string[][],
    values: string[][],
    others: string[],
    closed: boolean,
    attachments: AnswerAttach[][] = [],
    note = "",
    spawn?: SpawnPick[],
  ) {
    try {
      await api.answerChoice({
        agent: agentId,
        messageId,
        answers,
        values,
        others,
        closed,
        attachments,
        note,
        spawn,
      });
      await refreshList();
      await refreshMessages();
    } catch (err) {
      const msg = errMsg(err);
      if (msg.includes("already resolved")) return;
      showError(err);
      throw err;
    }
  }

  // The card is drawn from the messages just read. The bot list's asking
  // mark follows, and does not hold the card back.
  async function refreshChoice() {
    try {
      await refreshMessages();
    } catch (err) {
      showError(err);
      throw err;
    }
    void refreshList().catch(showError);
  }

  /** The hold ended before this click: read the card as it is, and say nothing. */
  function answerWent(err: unknown): boolean {
    return errMsg(err).includes("the answer already went");
  }

  async function takeHeld(run: () => Promise<void>) {
    try {
      await run();
    } catch (err) {
      if (answerWent(err)) {
        await refreshChoice();
        return;
      }
      showError(err);
      throw err;
    }
    await refreshChoice();
  }

  async function undoAnswer(agentId: string, messageId: string) {
    await takeHeld(() => api.undoAnswer(agentId, messageId));
  }

  async function sendHeldNow(agentId: string, messageId: string) {
    await takeHeld(() => api.sendHeldNow(agentId, messageId));
  }

  async function snoozeChoice(agentId: string, messageId: string, until: number | null, when: string) {
    try {
      await api.snoozeChoice(agentId, messageId, until, when);
    } catch (err) {
      showError(err);
      throw err;
    }
    await refreshChoice();
  }

  async function handOffChoice(agentId: string, messageId: string, to: string, note: string) {
    try {
      await api.handOffChoice(agentId, messageId, to, note);
    } catch (err) {
      showError(err);
      throw err;
    }
    await refreshChoice();
  }

  async function renameAgent(id: string, name: string) {
    const trimmed = name.trim();
    if (!trimmed) return;
    const agent = agentsRef.current.find((a) => a.id === id);
    if (!agent || agent.remote) return;
    if (trimmed === (agent.name || agent.id)) return;
    try {
      await api.setName(id, trimmed);
      await refreshList();
    } catch (err) {
      showError(err);
    }
  }

  async function saveAgentInfo(fields: {
    name: string;
    model: string;
    effort: string;
    cwd: string;
  }) {
    const id = selectedRef.current.id;
    if (!id || selectedRef.current.kind !== "agent") return;
    // A remove already confirmed: a blur or the folder timer must not toast
    // when the save lands on a bot that is gone.
    if (removing.current.has(id)) return;
    const model = fields.model.trim();
    const name = fields.name.trim();
    const cwd = fields.cwd.trim();
    try {
      await api.setAgent({
        id,
        model: model || null,
        effort: fields.effort || null,
        unsetModel: !model,
        unsetEffort: !fields.effort,
        title: null,
        role: null,
        description: null,
        unsetTitle: false,
        unsetRole: false,
        unsetDescription: false,
        shape: null,
        color: null,
        name: name || null,
        cwd: cwd || null,
        unsetCwd: !cwd,
      });
      if (removing.current.has(id)) return;
      await refreshList();
    } catch (err) {
      if (removing.current.has(id)) return;
      showError(err);
    }
  }

  /** False when the daemon refused, e.g. mid-turn; the error is shown. */
  async function saveAgentCli(cli: CliKind, cmd?: string): Promise<boolean> {
    const id = selectedRef.current.id;
    if (!id || selectedRef.current.kind !== "agent") return false;
    try {
      await api.setAgentCli(id, cli, cmd ?? null);
      await refreshList();
      return true;
    } catch (err) {
      showError(err);
      return false;
    }
  }

  async function saveAgentFace(shape?: string | null, color?: string | null) {
    const id = selectedRef.current.id;
    if (!id || selectedRef.current.kind !== "agent") return;
    // set_agent writes the whole record, so a later color must not land before an earlier one.
    const run = faceSave.current
      .catch(() => undefined)
      .then(async () => {
      try {
        await api.setAgent({
          id,
          model: null,
          effort: null,
          unsetModel: false,
          unsetEffort: false,
          title: null,
          role: null,
          description: null,
          unsetTitle: false,
          unsetRole: false,
          unsetDescription: false,
          shape: shape || null,
          color: color || null,
          cwd: null,
          unsetCwd: false,
        });
        await refreshList();
      } catch (err) {
        showError(err);
      }
    });
    faceSave.current = run.then(
      () => undefined,
      () => undefined,
    );
    return run;
  }

  function routineTarget(): string | null {
    const { id, kind } = selectedRef.current;
    if (!id || kind !== "agent") return null;
    return id;
  }

  async function toggleRoutine(r: Routine) {
    const id = routineTarget();
    if (!id || !r) return;
    try {
      await api.setRoutineEnabled(id, r.id || r.name, r.enabled === false);
      await refreshList();
    } catch (err) {
      showError(err);
    }
  }

  async function setRoutineSkip(r: Routine, skip: boolean) {
    const id = routineTarget();
    if (!id || !r) return;
    try {
      await api.setRoutineSkipIfRunning(id, r.id || r.name, skip);
      await refreshList();
    } catch (err) {
      showError(err);
    }
  }

  async function runRoutine(r: Routine) {
    const id = routineTarget();
    if (!id || !r) return;
    try {
      await api.runRoutine(id, r.id || r.name);
      await refreshList();
    } catch (err) {
      showError(err);
    }
  }

  async function deleteRoutine(r: Routine) {
    const id = routineTarget();
    if (!id || !r) return;
    try {
      await api.removeRoutine(id, r.id || r.name);
      await refreshList();
    } catch (err) {
      showError(err);
    }
  }

  async function doConfirm(dropRoutines: boolean) {
    const id = confirmId;
    const kind = confirmKind;
    closeConfirm();
    if (!id) return;
    try {
      if (kind === "remove") {
        removing.current.add(id);
        try {
          await api.removeAgent(id);
        } catch (err) {
          // The bot is still here. Later edits in the info sheet must save.
          removing.current.delete(id);
          throw err;
        }
        closeChatOf(id);
      } else if (kind === "archive-bot") {
        await archiveBot(id);
        return;
      } else if (kind === "delete-archived-bot") {
        await api.deleteArchivedBot(id);
        await refreshArchived();
        return;
      } else if (kind === "remove-group") {
        removeGroup(id);
        await refreshList();
        await refreshMessages();
        return;
      } else if (kind === "archive-group") {
        await archiveGroup(id);
        return;
      } else if (kind === "delete-archived") {
        await api.deleteArchivedGroup(id);
        await refreshArchived();
        return;
      } else {
        await api.resetAgent(id, dropRoutines);
      }
      await refreshList();
      await refreshMessages();
    } catch (err) {
      showError(err);
    }
  }

  function openClone(id: string) {
    setCloneId(id);
  }

  function closeClone() {
    setCloneId(null);
  }

  async function cloneBot(id: string, name: string, pick: ClonePick) {
    setCloneId(null);
    const source = agentsRef.current.find((a) => a.id === id);
    const parts = partsOf(pick, !!source && canCarryChat(source));
    try {
      const newId = await api.cloneAgent(id, name, parts);
      // Read before the list refresh: when asked, the copy lands in the
      // original's group, right after it.
      const fromGroup = groupsRef.current.groups.find((g) =>
        g.items.includes(itemKey("agent", id)),
      );
      const after = fromGroup?.items[fromGroup.items.indexOf(itemKey("agent", id)) + 1];
      selectedRef.current = { id: newId, kind: "agent" };
      setSelected(newId);
      setSelectedKind("agent");
      setStick(true);
      setMessages([]);
      closePane();
      focusComposer();
      await refreshList();
      if (
        pick.group &&
        fromGroup &&
        groupsRef.current.groups.some((g) => g.id === fromGroup.id)
      ) {
        moveToGroup("agent", newId, fromGroup.id, after);
      }
      await refreshMessages();
    } catch (err) {
      showError(err);
      await refreshList();
    }
  }

  async function createBot(args: {
    name: string;
    cli: CliKind;
    model: string;
    effort: string;
    cmd: string;
    shape: string | null;
    color: string | null;
    groupId: string | null;
  }): Promise<NewBotProblem | null> {
    const name = args.name.trim();
    if (!name) return { field: "name", message: t("error.nameRequired") };
    const cmd = args.cmd.trim();
    if (args.cli === "custom" && !cmd) return { field: "cmd", message: t("error.cmdRequired") };
    const model = args.model.trim();
    const group = args.groupId
      ? groupsRef.current.groups.find((g) => g.id === args.groupId)
      : undefined;
    const placeId = group?.id ?? null;
    const cwd = groupCwd(group);
    try {
      const id = await api.addAgent({
        name,
        cli: args.cli || "grok",
        model: model || null,
        effort: args.effort || null,
        role: null,
        description: null,
        cmd: args.cli === "custom" ? cmd : null,
        cwd,
        // The daemon puts it in the group, so a window or phone that writes
        // its layout meanwhile cannot leave it out.
        group: placeId,
      });
      if (args.shape || args.color) {
        // The bot already exists. A face that fails to stick must not leave
        // the modal open over it, or the next Create mints a second bot with
        // the same name.
        try {
          await api.setAgent({
            id,
            model: null,
            effort: null,
            unsetModel: false,
            unsetEffort: false,
            title: null,
            role: null,
            description: null,
            unsetTitle: false,
            unsetRole: false,
            unsetDescription: false,
            shape: args.shape,
            color: args.color,
            cwd: null,
            unsetCwd: false,
          });
        } catch (err) {
          showError(err);
        }
      }
      closeNewBot();
      selectedRef.current = { id, kind: "agent" };
      setSelected(id);
      setSelectedKind("agent");
      setStick(true);
      setMessages([]);
      closePane();
      focusComposer();
      await refreshList();
      if (placeId && groupsRef.current.groups.some((g) => g.id === placeId)) {
        moveToGroup("agent", id, placeId);
      }
      await refreshMessages();
    } catch (err) {
      showError(err);
      await refreshList();
    }
    return null;
  }

  function openRemoteAdd() {
    setRemoteAddOpen(true);
  }

  function closeRemoteAdd() {
    setRemoteAddOpen(false);
  }

  /** A failed change is shown; the list is read again either way. */
  async function setRemote(change: {
    alias: string;
    trusted: string[] | null;
    blocked: string[] | null;
  }) {
    try {
      await api.remoteSet(change);
    } catch (err) {
      showError(err);
    }
    await refreshRemotes();
  }

  /** Leaves the router. The representative bot and its chat stay. */
  async function leaveRemote(alias: string) {
    try {
      await api.remoteLeave(alias);
      showToast(t("remote.left", { alias }));
    } catch (err) {
      showError(err);
    }
    await refreshRemotes();
    await refreshList().catch(showError);
  }

  /**
   * Signs up to a router and opens the representative bot it made. A refusal
   * is thrown back, so the dialog can put it under the field it is about.
   */
  async function joinRemote(args: RemoteJoin) {
    const custom = args.cli === "custom";
    const id = await api.remoteJoin({
      url: args.url,
      alias: args.alias,
      name: args.name,
      invite: args.invite,
      cli: args.cli,
      avatar: null,
      avatarShape: args.shape,
      avatarColor: args.color,
      role: args.role,
    });
    // The account exists now. What sign-up does not carry is set on the bot
    // after, and a failure there is shown, not thrown: the dialog must close
    // or the next Join asks for a second account.
    const model = args.model.trim();
    try {
      if (custom && args.cmd.trim()) await api.setAgentCli(id, "custom", args.cmd.trim());
      if (model || args.effort) {
        await api.setAgent({
          id,
          model: model || null,
          effort: args.effort || null,
          unsetModel: false,
          unsetEffort: false,
          title: null,
          role: null,
          description: null,
          unsetTitle: false,
          unsetRole: false,
          unsetDescription: false,
          cwd: null,
          unsetCwd: false,
        });
      }
    } catch (err) {
      showError(err);
    }
    closeRemoteAdd();
    selectedRef.current = { id, kind: "agent" };
    setSelected(id);
    setSelectedKind("agent");
    setStick(true);
    setMessages([]);
    closePane();
    focusComposer();
    await refreshList().catch(showError);
    void refreshRemotes();
    await refreshMessages().catch(showError);
  }

  /**
   * ⌘⇧N: a bot on the default AI with a random face, no form. It joins the
   * focused group, so it works in that group's folder.
   */
  async function createQuickBot() {
    if (quickBusy.current) return;
    quickBusy.current = true;
    try {
      const start = loadBotDefault();
      const face = randomFace();
      const problem = await createBot({
        name: freeBotName(t("quickBot.name"), agentsRef.current.map((a) => a.name)),
        cli: start.cli,
        model: start.model,
        effort: start.effort,
        cmd: start.cmd,
        shape: face.shape,
        color: face.color,
        groupId: focusedGroupRef.current,
      });
      // No form here, so a field problem is said out loud. It still fades.
      if (problem) showError(problem.message);
    } finally {
      quickBusy.current = false;
    }
  }

  // The folder layout, once. A read that fails is tried again with the next
  // ping; only after a few does the window go on without it, so a passing
  // failure at start does not leave an empty layout in place for good.
  const loadGroups = useRef(async () => {
    if (groupsLoaded.current) return;
    try {
      const raw = await api.listGroups();
      if (groupsLoaded.current) return;
      const next = normalizeGroups(raw);
      groupsLoaded.current = true;
      layoutBase.current = toPersist(next);
      groupsRef.current = next;
      setGroups(next.groups);
      setUngrouped(next.ungrouped);
      setOrder(next.order);
    } catch (err) {
      groupTries.current += 1;
      if (groupsLoaded.current || groupTries.current < 5) {
        console.error("listGroups", err);
        return;
      }
      groupsLoaded.current = true;
      setGroups([]);
      setUngrouped([]);
    }
    if (agentsRef.current.length) applyOpenAgent(agentsRef.current);
  }).current;

  useEffect(() => {
    void loadGroups();
  }, []);

  const pageHidden = usePageHidden();
  const expecting = expectsAnswer(
    messages[messages.length - 1],
    selectedKind === "agent" ? currentAgent : null,
  );

  useEffect(() => {
    let cancelled = false;
    // The ping owns connection state. A message fetch fails fast with a bare
    // socket error, and at 200ms it would overwrite the ping's reason — and
    // flip `connected` — several times a second.
    async function tickMessages() {
      try {
        await refreshMessages();
      } catch (err) {
        // The ping owns whether the daemon is up; this only says a fetch
        // failed, which at 200ms is far too often to put in front of anyone.
        // It still has to leave a trace — a daemon that is up and answering
        // `Error` here would otherwise freeze the thread on stale messages.
        console.error("refreshMessages", err);
      }
    }
    function lost(err: unknown) {
      if (!cancelled) {
        setConnected(false);
        setConnDetail(errMsg(err));
      }
    }
    async function refreshGroups() {
      try {
        await syncGroups(() => cancelled);
      } catch (err) {
        console.error("refreshGroups", err);
      }
    }
    /** Into crew.log, at most once a minute for each `what`. */
    function noteUi(what: string, err: unknown) {
      const now = Date.now();
      if (now - (notedAt.current.get(what) ?? 0) < 60_000) return;
      notedAt.current.set(what, now);
      console.error(what, err);
      void api.noteUiError(`${what}: ${errMsg(err)}`).catch(() => {});
    }
    /**
     * The daemon answers and still no bot list lands: the page is stuck the
     * way only a force-quit used to fix. Reload it, once in a while at most.
     */
    function reloadStuck() {
      const now = Date.now();
      let last: number | null = null;
      try {
        last = Number(sessionStorage.getItem(STUCK_RELOAD_KEY)) || null;
      } catch {
        /* no storage: still once per page */
      }
      if (!mayReload(last, now)) return;
      try {
        sessionStorage.setItem(STUCK_RELOAD_KEY, String(now));
      } catch {
        /* see above */
      }
      noteUi("stuck", `no bot list reached the window; reloading it (${listState.error() || "no error"})`);
      window.location.reload();
    }
    async function tickList() {
      const sent = Date.now();
      let pid: number | null = null;
      try {
        pid = (await api.daemonPing()) ?? null;
      } catch (err) {
        listState.unanswered();
        if (pingMisses.miss(sent, Date.now())) lost(err);
        void refreshGroups();
        return;
      }
      if (cancelled) return;
      pingMisses.ok();
      const now = Date.now();
      listState.answered(now);
      // A new daemon (an update's restart): what was read from the old one
      // is read again from this one.
      if (daemonReplaced(daemonPid.current, pid)) {
        listState.restart(now);
        archivedSyncedAt.current = 0;
        groupsSyncedAt.current = 0;
        readSyncedAt.current = 0;
      }
      if (pid !== null) daemonPid.current = pid;
      if (!groupsLoaded.current) void loadGroups();
      // The ping owns the connection, but a list that keeps failing while it
      // answers is said too: the window would otherwise sit empty, unexplained.
      if (listState.failing(now)) {
        setConnected(false);
        setConnDetail(t("conn.listFailed", { error: listState.error() }));
      } else {
        setConnected(true);
        setConnDetail(t("conn.ok"));
      }
      if (listState.stuck(now)) reloadStuck();
      // Not awaited: a list stuck on a daemon that stopped answering must not
      // hold the ping, which is what notices and brings a dead daemon back.
      void pollList(async () => {
        try {
          await refreshList();
          listState.landed();
        } catch (err) {
          listState.failed(Date.now(), errMsg(err));
          noteUi("list", err);
        }
      });
      // Not on every fast tick: it reads the layout file each time.
      if (Date.now() - groupsSyncedAt.current > GROUPS_SYNC_MS) {
        groupsSyncedAt.current = Date.now();
        void refreshGroups();
      }
      if (Date.now() - archivedSyncedAt.current > ARCHIVED_SYNC_MS) {
        archivedSyncedAt.current = Date.now();
        void refreshArchived();
      }
      if (Date.now() - readSyncedAt.current > READ_SYNC_MS) {
        readSyncedAt.current = Date.now();
        api.readMarks().then((marks) => !cancelled && adoptRead(marks), () => {});
      }
    }
    void tickList();
    void tickMessages();
    // A turn that still owns its watch is not about to say anything. An idle
    // bot with a watch is a resident CLI, and the next message goes now.
    const working =
      selectedKind === "agent" &&
      !!currentAgent &&
      !watchHoldsSend(currentAgent) &&
      (currentAgent.status === "working" ||
        currentAgent.status === "blocked");
    const hot = working || expecting;
    // Status ends the wait dots, so it must not lag the messages while hot.
    // A hidden window asks seldom, and at once when it shows again.
    const { msgMs, listMs } = pollPace(hot, pageHidden);
    // Only the interval waits its turn. The ticks above run when the status,
    // the last role, or the view changes — when the window has to catch up
    // now — and a daemon that stops answering changes none of those.
    const msgId = window.setInterval(
      () => void pollMessages(tickMessages),
      msgMs,
    );
    const listId = window.setInterval(() => void pollPing(tickList), listMs);
    return () => {
      cancelled = true;
      window.clearInterval(msgId);
      window.clearInterval(listId);
    };
  }, [
    refreshList,
    refreshMessages,
    selectedKind,
    currentAgent?.status,
    expecting,
    pageHidden,
    t,
  ]);

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.defaultPrevented || e.isComposing) return;
      if (e.key !== "Escape") return;
      if (newGroupOpenRef.current) {
        e.preventDefault();
        if (!newGroupBusy.current) setNewGroupOpen(false);
        return;
      }
      if (cloneIdRef.current) {
        e.preventDefault();
        setCloneId(null);
        return;
      }
      if (remoteAddOpenRef.current) {
        e.preventDefault();
        setRemoteAddOpen(false);
        return;
      }
      if (groupSettingsRef.current) {
        e.preventDefault();
        if (!groupSettingsBusy.current) setGroupSettingsId(null);
        return;
      }
      // Idle Escape still leaves fullscreen. Only a layer that this key
      // closes marks the event handled.
      if (
        !confirmOpenRef.current &&
        !paneOpenRef.current &&
        !newBotOpenRef.current &&
        !ctxOpenRef.current
      ) {
        return;
      }
      e.preventDefault();
      closeConfirm();
      closePane();
      closeNewBot();
      hideCtx();
    }
    function onClick() {
      hideCtx();
    }
    document.addEventListener("keydown", onKey);
    document.addEventListener("click", onClick);
    return () => {
      document.removeEventListener("keydown", onKey);
      document.removeEventListener("click", onClick);
    };
  }, []);

  useEffect(() => {
    let noticeKey = "";
    function go(hit: FocusTarget) {
      void api.takePendingFocus().catch(() => null);
      selectAgent(hit.id);
    }
    function fireNotice(hit: FocusTarget) {
      const Ctor = window.Notification;
      if (!Ctor) return;
      const show = () => {
        const n = new Ctor("Crew", {
          body: focusBody(hit),
          tag: `crew:${hit.kind}:${hit.id}`,
        });
        n.onclick = () => {
          window.focus();
          go(hit);
          n.close();
        };
      };
      if (Ctor.permission === "granted") show();
      else if (Ctor.permission !== "denied") {
        void Ctor.requestPermission().then((p) => {
          if (p === "granted") show();
        });
      }
    }
    async function tick() {
      // Only a hidden window notifies: a visible one would drop the answer.
      if (!document.hidden) return;
      const hit = await api.peekPendingFocus().catch(() => null);
      if (!hit) {
        noticeKey = "";
        return;
      }
      // A visible window already has the unread dot. Notifying here would
      // repeat the banner the daemon sent while the window was closed.
      if (!loadNotify() || !document.hidden) return;
      const key = `${hit.kind}:${hit.id}:${hit.body}`;
      if (noticeKey === key) return;
      noticeKey = key;
      fireNotice(hit);
    }
    function onWinFocus() {
      // The file records who finished while the window was away. Opening that
      // chat here is why coming back lands on a different bot. A notification
      // click calls go() itself. This only opens a pending chat when the
      // window has none yet.
      void api
        .takePendingFocus()
        .then((hit) => {
          const open = openPendingOnFocus(
            selectedRef.current.id,
            hit?.id ?? null,
          );
          if (hit && open) go(hit);
        })
        .catch(() => null);
    }
    function onVis() {
      if (!document.hidden) onWinFocus();
    }
    const iv = window.setInterval(() => void tick(), 900);
    window.addEventListener("focus", onWinFocus);
    document.addEventListener("visibilitychange", onVis);
    void tick();
    return () => {
      window.clearInterval(iv);
      window.removeEventListener("focus", onWinFocus);
      document.removeEventListener("visibilitychange", onVis);
    };
  }, []);

  return {
    agents,
    selected,
    selectedKind,
    messages,
    messagesFor,
    olderRows,
    loadOlder,
    outsideAskId,
    openedRead,
    query,
    setQuery,
    unread,
    searchHits,
    openSearchHit,
    highlightId,
    highlightPart,
    clearHighlight: () => setHighlightId(null),
    openForwardOrigin,
    highlightMessage: (id: string) => {
      setStick(false);
      setHighlightId(id);
      setHighlightPart(null);
    },
    stick,
    setStick,
    connected,
    connDetail,
    paneOpen,
    paneTab,
    setPaneTab,
    confirmOpen,
    confirmKind,
    confirmId,
    newBotOpen,
    newBotPlace,
    newGroupOpen,
    remoteAddOpen,
    remotes,
    refreshRemotes,
    groupSettingsId,
    islands,
    closeIsland,
    closeBotNotices,
    clearPile,
    holdIsland,
    releaseIsland,
    ctx,
    groups,
    ungrouped,
    order,
    pendingRenameId,
    clearPendingRename: () => setPendingRenameId(null),
    currentAgent,
    placeholder,
    composerFocus,
    selectAgent,
    setBookmark,
    bookmarksOpen,
    bookmarkSaves,
    openBookmarks,
    closeBookmarks,
    openInfo,
    openRoutines,
    closePane,
    openConfirm,
    closeConfirm,
    doConfirm,
    openNewBot,
    createQuickBot,
    closeNewBot,
    createBot,
    openNewGroup,
    closeNewGroup,
    openRemoteAdd,
    closeRemoteAdd,
    joinRemote,
    setRemote,
    leaveRemote,
    pickFolder,
    createNamedGroup,
    openGroupSettings,
    closeGroupSettings,
    loadGroupMemory,
    saveGroupSettings,
    changeLead,
    setGroupSettingsBusy,
    cloneBot,
    cloneId,
    openClone,
    closeClone,
    showCtx,
    showCreateMenu,
    showSplitMenu,
    showGroupMenu,
    hideCtx,
    createGroup: askNewGroup,
    renameGroup,
    removeGroup,
    archived,
    restoreArchivedGroup,
    restoreArchivedBot,
    moveToGroup: askMove,
    leadMoving: leadMove
      ? {
          bot: agents.find((a) => a.id === leadMove.id)?.name ?? leadMove.id,
          from: leadLeft(groups, leadMove.kind, leadMove.id, leadMove.to)?.name ?? "",
        }
      : null,
    confirmLeadMove,
    cancelLeadMove,
    reorderGroup,
    toggleGroup,
    setLead,
    focusedGroup,
    focusGroup: setPinnedGroup,
    itemGroupId,
    onSend,
    restAsk,
    answerRest,
    cancelHeld,
    stopAgent,
    cancelQueued,
    editQueued,
    queueActs,
    sendQueued,
    approveAgent,
    answerChoice,
    undoAnswer,
    sendHeldNow,
    snoozeChoice,
    handOffChoice,
    renameAgent,
    saveAgentInfo,
    saveAgentCli,
    saveAgentFace,
    toggleRoutine,
    setRoutineSkip,
    deleteRoutine,
    runRoutine,
    showError,
    showToast,
  };
}

function parseMessageHit(
  id: string,
): { kind: Kind; id: string; messageId: string } | null {
  const last = id.lastIndexOf(":");
  if (last <= 0) return null;
  const messageId = id.slice(last + 1);
  const scope = id.slice(0, last);
  if (!messageId || !scope) return null;
  if (scope.startsWith("ch:")) return null;
  return { kind: "agent", id: scope, messageId };
}
