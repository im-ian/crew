import { TitleParts } from "./TitleParts";
import { LoginLine } from "./LoginLine";
import {
  forwardRef,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
  type RefObject,
  type WheelEvent as ReactWheelEvent,
} from "react";
import { AnswerEnterContext, useAnswerEnter } from "../answerEnter";
import { ARRIVE_MS, OPEN_SLACK_MS, playArrive, useArriving } from "../arrive";
import { useLocale, useT } from "../LocaleContext";
import { fileAttrs } from "../fileMenu";
import { koAnd, koSubject } from "../koParticle";
import { useMobile } from "../mobile";
import { useSwipeThread } from "../wheelSwipe";
import { useBotLabel, useLabelGroups } from "../BotLabelContext";
import type { MessageKey, TFn } from "../i18n";
import type { ReplyTarget } from "../reply";
import { groupPictureReplies, pictureTarget, replyBody, splitReplies } from "../reply";
import { samePicture } from "../bookmarkHold";
import { pictureRows, type PictureRow } from "../pictureRows";
import { regionCopy, sentRegions } from "../regionNotes";
import { markSkills, plainSkills } from "../skillLine";
import type {
  AgentInfo,
  BookmarkPart,
  ChatMessage,
  ChoiceCard as ChoiceCardData,
  SpawnPick,
  ChoiceQuestion,
  Kind,
  SkillUse,
} from "../types";
import { resolveFace } from "../avatar";
import { botTint } from "../botTint";
import { bubbleRuns, isMediaBlock, splitBubbles } from "../bubbles";
import { chatAlbum, mediaKey, partKey, PictureAlbumProvider, pictureRefs, pictureSource, pictureSources, proseKey } from "../pictureAlbum";
import { messageDefinitions } from "../markdown";
import { displayWho, noteRef, subagentFace } from "../peek";
import {
  dividerCandidates,
  dotsAfter,
  momentStamp,
  notePeers,
  type NotePeer,
  rowTs,
  runPeer,
  threadRows,
  askedWork,
  toolArgs,
  toolNames,
  toolSummary,
  type ThreadRow,
} from "../tools";
import {
  answeredOptionView,
  optionView,
  otherBadge,
  allPicked,
  answerSummary,
  fieldOptional,
  offersSelectAll,
  toggleAll,
  toggleOption,
  blankDraft,
  dropChoiceDraft,
  keepChoiceDraft,
  compareRows,
  marksRequired,
  missingOf,
  type Need,
  freeField,
  questionDone,
  readChoiceDraft,
  shortLabels,
} from "../choiceView";
import { routineSwitchName } from "../routineNote";
import { skillNoteName } from "../skillNote";
import { queueActions, userLineAppearance, type QueueAct } from "../sendGate";
import { isSelfMentionDelivery, mentionRuns, mentionText, sameMentionAgents } from "../mentions";
import { useGoneNames, withGoneNames } from "../goneNames";
import { memoHandlers, sameFields, useKept } from "../memoProps";
import { AnswerField, drawsKind, fieldReady } from "./AnswerField";
import { OptionPick, SEARCH_OVER } from "./AnswerPicks";
import { isSpawnCard, SpawnCard } from "./SpawnCard";
import { fieldAnswer, readAnswer } from "../answerKinds";
import { cardIsClosing, CloseCardDialog, EmptyRequiredDialog, keepCloseNote } from "./CloseCardDialog";
import { AccountCard } from "./AccountCard";
import { SecretCard } from "./SecretCard";
import { RateButtons, RateMark, ReasonAsk } from "./Feedback";
import { AnswerLine } from "./AnswerLine";
import { SecretEventLine } from "./SecretEventLine";
import { MentionChip, MentionRunsView } from "./MentionChip";
import { focusField, MentionField } from "./MentionField";
import { clockLabels, messageClockParts } from "../clock";
import { sameSpeakerIds, threadFaceId } from "../threadFace";
import {
  acceptHeight,
  anchorIndex,
  anchorShift,
  extraIndexes,
  flowWindow,
  mountedIndexes,
  ROW_ESTIMATE,
  ROW_GAP,
  rowOffsets,
  scrollAfterPrepend,
  scrollForIndex,
  VIRTUAL_THRESHOLD,
} from "../virtualThread";
import { unreadDividerId } from "../readCursors";
import { CARD_LAYER, cardKey, stepFocus } from "../choiceKeys";
import { foldLine, plainAnswer } from "../foldSummary";
import { followsFrom, mayGrow, pathOf, shownQuestions } from "../choicePath";
import { isSnoozed, snoozeWords } from "../snooze";
import { PickerLayer } from "./PickerLayer";
import { SnoozeMenu } from "./SnoozeMenu";
import { MentionMenu } from "./MentionMenu";
import { mentionCandidates } from "./mentionEditor";
import { isTypingTarget } from "../shortcuts";
import {
  JUMP_RISE_MS,
  jumpFrames,
  jumpMode,
  pendingQuestionId,
  questionFocusTarget,
  questionJumpDir,
  type AskJump,
  type JumpFrame,
  type JumpMode,
} from "../questionJump";
import { AlarmClock, ArrowUp, Bookmark, BookmarkX, Check, ChevronDown, Ellipsis, Clock, ChevronLeft, ChevronRight, ChevronUp, CircleHelp, CircleX, Bot, FileText, Forward, Plus, Reply, Search, X } from "../icons";
import { parseFileRef, sameFile, useFileOpen, workDir } from "../fileRef";
import { splitFilePath } from "./FileView";
import { Avatar } from "./Avatar";
import { quoteFrom } from "./ReplyQuote";
import { RegionBadgeContext, RegionNotes } from "./RegionNotes";
import { ReplyQuotes } from "./ReplyQuotes";
import { BookmarkButton, BookmarkMark, BookmarkProvider, CardRow, ShotMarks, useBookmark, useCardBookmark } from "./Bookmarks";
import { CopyButton } from "./CopyButton";
import { ForwardButton, ForwardContext } from "./Forward";
import { ForwardCard, ForwardedTo } from "./ForwardCard";
import { forwardsOf, type Forward as Forwarded } from "../forward";
import { MdBody } from "./MdBody";
import { ChoiceCompare } from "./ChoiceCompare";
import { AnswerImages, ChoiceImages, ChoiceThumb, FileChip, questionShots } from "./ChoiceMedia";
import { AttachPhotos } from "./AttachPhotos";
import {
  carriedFiles,
  FILE_DROP,
  PICTURE_NAME,
  uploadAnswerFiles,
  freePreview,
  type AnswerAttach,
  type AnswerFile,
  type FileRefusal,
} from "../answerFiles";
import { MediaPreview, type Shot } from "./MediaPreview";
import { MAX_PHOTOS, optionsHaveImages } from "../askImages";
import { fileSrc } from "../transport";
import { api } from "../api";
import { isWeb, openInTab } from "../web";
import { useStepHeight } from "../choiceHeight";
import { WhoButton, WhoLabel } from "./WhoButton";
import { RouteTag, RoutedLine } from "./RoutedLine";
import { SubRun } from "./SubRun";
import { STICK_PX, placeScroll, readPlace, rebuiltTop, stickMove, type StickMove, type Place } from "../stick";

/** How near the top of the loaded rows a scroll asks for older ones. */
const LOAD_OLDER_PX = 800;
/** How far below the thread's top edge a jumped question sits, clear of the fade. */
const ASK_INSET = 16;

function rowKey(row: ThreadRow): string {
  if (row.kind === "msg") return row.msg.id;
  return row.msgs[0].id;
}

function rowHas(row: ThreadRow, id: string): boolean {
  if (row.kind === "msg") return row.msg.id === id;
  return row.msgs.some((m) => m.id === id);
}

function indexOfRow(list: readonly ThreadRow[], id: string | null | undefined): number {
  if (!id) return -1;
  return list.findIndex((row) => rowHas(row, id));
}

const NO_ROWS: ThreadRow[] = [];

/** One empty list, so a hint is not parsed again on every render. */
const NO_AGENTS: AgentInfo[] = [];

/** A waiting user line is pulled under the reply. It is not part of the scrolled history. */
function isPinned(row: ThreadRow): boolean {
  return row.kind === "msg" && !!row.msg.queued;
}

export const ChatThread = memoHandlers(ChatThreadView);

function MsgSlot({
  id,
  start,
  typing = false,
  className,
  children,
}: {
  id: string;
  start: number | null;
  typing?: boolean;
  className?: string;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (start === null || !el) return;
    return playArrive(el, start);
  }, [id, start]);
  return (
    <div
      className={"msg-slot" + (className ? " " + className : "")}
      data-typing-slot={typing ? "" : undefined}
      ref={ref}
    >
      <div className="msg-grow">{children}</div>
    </div>
  );
}

/** The card or the picture `part` points at inside a message's row. */
function partElement(row: Element, part: BookmarkPart | null): Element | null {
  if (!part) return null;
  if (part.kind === "card") return row.querySelector(".card-row");
  // A "+N" cell stands for every picture it folds.
  return (
    [...row.querySelectorAll<HTMLElement>("[data-shot]")].find((cell) =>
      (JSON.parse(cell.dataset.shot!) as string[]).some((path) => samePicture(path, part.path)),
    ) ?? null
  );
}

const SCROLL_KEYS = new Set(["ArrowUp", "ArrowDown", "PageUp", "PageDown", "Home", "End", " "]);

/**
 * One mounted row in a virtual thread. The start height is chosen once per
 * mount: a row that scrolls back into view does not play the entrance again,
 * and a strict-mode remount a moment later still does.
 */
function VirtualRow({
  id,
  top,
  pick,
  onHeight,
  children,
}: {
  id: string;
  top: number;
  pick: RefObject<(id: string) => number | null>;
  onHeight: RefObject<(id: string, height: number) => void>;
  children: (start: number | null) => ReactNode;
}) {
  const held = useRef<{ id: string; start: number | null } | null>(null);
  if (!held.current || held.current.id !== id) {
    held.current = { id, start: pick.current(id) };
  }
  const box = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const report = () => onHeight.current(id, el.offsetHeight);
    report();
    const ro = new ResizeObserver(report);
    ro.observe(el);
    return () => ro.disconnect();
  }, [id, onHeight]);
  return (
    <div ref={box} className="thread-row" style={{ top }}>
      {children(held.current.start)}
    </div>
  );
}

type Props = {
  messages: ChatMessage[];
  agents: AgentInfo[];
  selected: string | null;
  selectedKind: Kind;
  currentAgent: AgentInfo | null;
  stick: boolean;
  onStick: (stick: boolean) => void;
  streaming?: boolean;
  onSelectAgent?: (id: string) => void;
  onApprove?: (allow: boolean, agentId?: string, always?: boolean) => void;
  /** Take back the user's own message while it waits for the bot. */
  onCancelQueued?: (messageId: string) => void;
  /** Presses on waiting lines that the daemon has not answered. */
  queueActs?: Record<string, QueueAct>;
  /** Change it in the composer; it keeps its place in line. */
  onEditQueued?: (
    messageId: string,
    text: string,
    replies: ReplyTarget[],
    skills?: SkillUse[],
    forwards?: Forwarded[],
  ) => void;
  /** Send this waiting line without typing another one in front of it. */
  onSendQueued?: (messageId: string) => void;
  /** Waiting line the empty composer is pointing at. */
  queuePick?: string | null;
  /** The card answer waiting in the line that an Enter in the empty composer sends now. */
  enterSends?: string | null;
  onAnswerChoice?: (
    agentId: string,
    messageId: string,
    answers: string[][],
    values: string[][],
    others: string[],
    closed: boolean,
    attachments?: AnswerAttach[][],
    note?: string,
    spawn?: SpawnPick[],
  ) => void | Promise<void>;
  /** Take a held answer back. The card opens again from the messages this reads. */
  onUndoAnswer?: (agentId: string, messageId: string) => void | Promise<void>;
  /** Send a held answer now, without waiting out the hold. */
  onSendHeldNow?: (agentId: string, messageId: string) => void | Promise<void>;
  onSnooze?: (agentId: string, messageId: string, until: number | null, when: string) => void | Promise<void>;
  onHandOff?: (agentId: string, messageId: string, to: string, note: string) => void | Promise<void>;
  highlightId?: string | null;
  /** The picture or card of `highlightId` the jump is to; absent for its words. */
  highlightPart?: BookmarkPart | null;
  onHighlightDone?: () => void;
  /** Where the reader had got to when this chat opened, and whether its lines are in. */
  openedRead?: { key: string; ts: number } | null;
  ready?: boolean;
  jumpSeq?: number;
  onReply?: (target: ReplyTarget) => void;
  onJump?: (id: string) => void;
  /** First id of the run open in the side panel, if any. */
  peekFocus?: string | null;
  onPeek?: (peerId: string, focus?: string[]) => void;
  showTools?: boolean;
  /** A routine run opens the routines pane instead of quoting its prompt. */
  onOpenRoutines?: () => void;
  /** A line about a bot's skill opens the skills window on it. */
  onOpenSkill?: (name: string) => void;
  /** The bot's face follows the composer caret: it is idle. */
  lookAtCaret?: boolean;
  /** Rows of this chat older than the ones loaded; `onLoadOlder` brings some in. */
  olderRows?: number;
  onLoadOlder?: () => void;
  /** A waiting card above the loaded rows. The jump loads it. */
  outsideAskId?: string | null;
  /** The chat is split in two. Turning it on or off rebuilds the box around the thread. */
  split?: boolean;
  /** Forwards a message of this chat: the app asks which bot gets it. */
  onForward?: (forwards: Forwarded[]) => void;
  /** Bookmarks a message of this chat or a part of it, or takes the bookmark off. */
  onBookmark?: (id: string, on: boolean, part?: BookmarkPart) => void;
};

function ChatThreadView({
  messages,
  agents,
  selected,
  selectedKind,
  currentAgent,
  stick,
  onStick,
  streaming = false,
  onSelectAgent,
  onApprove,
  onCancelQueued,
  queueActs,
  onEditQueued,
  onSendQueued,
  queuePick,
  enterSends = null,
  onAnswerChoice,
  onUndoAnswer,
  onSendHeldNow,
  onSnooze,
  onHandOff,
  highlightId = null,
  highlightPart = null,
  onHighlightDone,
  openedRead = null,
  ready = true,
  jumpSeq = 0,
  onReply,
  onJump,
  peekFocus = null,
  onPeek,
  showTools = false,
  onOpenRoutines,
  onOpenSkill,
  lookAtCaret = false,
  olderRows = 0,
  onLoadOlder,
  outsideAskId = null,
  split = false,
  onBookmark,
  onForward,
}: Props) {
  const { locale } = useLocale();
  const ref = useRef<HTMLDivElement>(null);
  const threadRef = useSwipeThread(ref);
  // Opening on the first unread line holds the thread there. Reaching the
  // bottom, or any scroll that ends there, lets it follow new lines again.
  const [resume, setResume] = useState<{
    key: string;
    id: string | null;
    hold: boolean;
  } | null>(null);
  const holdRef = useRef(false);
  holdRef.current = !!resume?.hold;
  const { away, sync: syncStick, jump: jumpBottom, pin, restore, held, reseat, last } = useStick(ref, (at) => {
    if (at && holdRef.current && settledRef.current) {
      holdRef.current = false;
      setResume((r) => (r && r.hold ? { ...r, hold: false } : r));
    }
    onStick(at);
  });
  const settledRef = useRef(false);
  // The reader has taken the scroll over: stop putting the divider back.
  const movedRef = useRef(false);
  // Rows and their clock lines are remade when lines change, not on each
  // preview a working bot writes: which lines are a teammate's needs only ids.
  const faces = useKept(agents, sameMentionAgents);
  const visible = useMemo(() => visibleMessages(messages, showTools, selected), [messages, showTools, selected]);
  const album = useMemo(
    () => chatAlbum(visible, { agents, current: currentAgent, sideNotes: !!onPeek }),
    [visible, agents, currentAgent, onPeek],
  );
  const all = useMemo(() => threadRows(visible, faces), [visible, faces]);
  // A bot that has only talked with other bots has no conversation here: the
  // thread stays empty, and its side chat opens beside it (`sideOnlyPeer`).
  const direct = all.some((row) => row.kind === "msg" || row.kind === "files" || row.kind === "subs");
  const rows = direct ? all : NO_ROWS;
  // Work another bot asked for runs in the exchange with it; its run in the
  // thread says so, with the newest line, on the last run with that bot.
  const asked = askedWork(messages, currentAgent?.status === "working");
  // Rows still waiting in the bot's line: a card's answer there can change.
  const waitingRows = useMemo(() => new Set(messages.filter((m) => m.queued).map((m) => m.id)), [messages]);
  const askedRun = asked
    ? [...rows].reverse().find(
        (row) =>
          row.kind === "notes" &&
          row.msgs.some((m) => runPeer(m, agents) === asked.peer),
      )
    : undefined;
  // Keyed by row id, not by index: a filter or an inserted row would slide a
  // parallel array and stamp the wrong stretch. A clock line names its day, so
  // it is remade when the day turns.
  const day = new Date().toDateString();
  const clocks = useMemo(() => {
    const stamps = rows.map(momentStamp);
    const labels = clockLabels(stamps, locale);
    const map = new Map<string, { ts: number; label: string }>();
    rows.forEach((row, i) => {
      if (labels[i]) map.set(rowKey(row), { ts: stamps[i], label: labels[i] });
    });
    return map;
  }, [rows, locale, day]);
  const openAgent =
    onSelectAgent &&
    ((id: string) => {
      if (selectedKind === "agent" && selected === id) return;
      onSelectAgent(id);
    });
  const lastVisible = dotsAfter(visible);
  function workingPlaceholders(): AgentInfo[] {
    if (!streaming || !currentAgent) return [];
    // Work another bot asked for has its own wait balloon under that run.
    if (askedRun) return [];
    // Working keeps its own row under the lines so far. Dots on the last
    // balloon sit on text that already reads as finished, and the face
    // leaves with them. A bot that is only blocked still puts the dots on
    // the line it is waiting on.
    if (currentAgent.status === "working") return [currentAgent];
    if (
      lastVisible?.role === "assistant" &&
      lastVisible.from === currentAgent.id &&
      !runPeer(lastVisible, agents)
    ) {
      return [];
    }
    return [currentAgent];
  }

  // A new bot asks before any row exists, so the dots have to stand alone.
  // A side-only thread already has rows, and those dots stay in the side chat.
  const placeholders =
    direct || (streaming && messages.length === 0)
      ? workingPlaceholders()
      : [];
  const empty = !direct && placeholders.length === 0;
  const typingId = placeholders[0] ? "working-" + placeholders[0].id : null;
  const typingFrom = new Set(placeholders.map((agent) => agent.id));
  // Read at the press, so a new line does not redraw every balloon's buttons.
  const latestForward = useRef({ messages, onForward });
  latestForward.current = { messages, onForward };
  const forwardChat = onForward && selectedKind === "agent" ? selected : null;
  // The last reply of a turn still running can grow, even when the wait dots
  // have a row of their own under it.
  const unfinished = streaming && lastVisible?.role === "assistant" ? lastVisible.id : null;
  const forwarding = useMemo(
    () =>
      forwardChat
        ? {
            unfinished,
            forward: (id: string) => {
              const { messages, onForward } = latestForward.current;
              const message = messages.find((m) => m.id === id);
              const list = message ? forwardsOf(message, forwardChat) : [];
              if (list.length) onForward?.(list);
            },
          }
        : null,
    [forwardChat, unfinished],
  );
  // Work another bot asked for shows the bot on its wait balloon under that
  // run, which draws its own face; that is the one place for it then, so
  // the latest answer above does not show the bot a second time.
  const faceSpot = typingId ?? (askedRun ? "asked-" + rowKey(askedRun) : null);
  const faceId =
    selectedKind === "agent" && selected
      ? threadFaceId(visible.filter((m) => !isRouteOnly(m)), selected, faceSpot)
      : null;
  // Another bot's lines in a row show its name once on a phone.
  const cont = useMemo(
    () =>
      sameSpeakerIds(
        rows.map((row) =>
          row.kind === "msg" && row.msg.role === "assistant" ? row.msg : null,
        ),
      ),
    [rows],
  );
  // Only what is written after the chat opens plays the entrance. The thread
  // is not remounted per chat, so the moment is kept per chat key.
  const chatKey = `${selectedKind}:${selected ?? ""}`;
  const openedAt = useRef({ key: chatKey, at: Date.now() });
  if (openedAt.current.key !== chatKey) {
    openedAt.current = { key: chatKey, at: Date.now() };
  }
  const resumeId = resume?.key === chatKey ? resume.id : null;
  const resumeHold = resume?.key === chatKey && resume.hold && !!resumeId;
  // Once per chat, when its own lines are in.
  useLayoutEffect(() => {
    if (!ready || !selected) return;
    if (openedRead?.key !== chatKey) return;
    const seen = resume?.key === chatKey;
    // Only the first pass of a chat puts the scroll back in the reader's hands.
    if (!seen) {
      settledRef.current = false;
      movedRef.current = false;
    } else if (resume?.id) {
      return;
    }
    const id = unreadDividerId(dividerCandidates(rows), openedRead.ts, olderRows);
    // Still above the page: wait for the rows, and do not mark a later line.
    if (seen && !id) return;
    // A scroll the reader already made is not pulled back when the line arrives.
    setResume({ key: chatKey, id, hold: !!id && !movedRef.current });
  }, [ready, chatKey, openedRead, rows.length, olderRows]);
  const writtenAt = new Map(rows.map((row) => [rowKey(row), rowTs(row)]));
  const arrive = useArriving(
    [
      ...rows.map(rowKey),
      ...placeholders.map((agent) => "working-" + agent.id),
    ],
    () => {
      // Still on screen during this render, so this is the height the reader
      // sees, including a typing row that has only partly opened.
      const live = ref.current?.querySelector("[data-typing-slot]");
      return live instanceof HTMLElement ? live.getBoundingClientRect().height : 0;
    },
    (id) => {
      const ts = writtenAt.get(id);
      // No stamp: nothing says it is old, so it moves as before.
      if (!ts) return true;
      return ts >= openedAt.current.at - OPEN_SLACK_MS;
    },
  );

  const [scrollTop, setScrollTop] = useState(0);
  const [viewport, setViewport] = useState(0);
  const [unpinned, setUnpinned] = useState(false);
  const [askDir, setAskDir] = useState<AskJump | null>(null);
  const [askJump, setAskJump] = useState<string | null>(null);
  const [heightRev, setHeightRev] = useState(0);
  const [gap, setGap] = useState(ROW_GAP);
  const heightsRef = useRef(new Map<string, number>());
  const heightRaf = useRef(0);
  const prevOffsets = useRef<number[] | null>(null);
  const prevKeys = useRef<string[] | null>(null);
  const virtualRef = useRef(false);
  const born = useRef(new Map<string, number>());
  const opened = useRef(new Map<string, number>());
  const unpinnedRef = useRef(false);
  const resizedRef = useRef<() => void>(() => {});
  const stickRef = useRef(stick);
  const offsetsRef = useRef<number[]>([]);
  const flowLenRef = useRef(0);
  const rangeRef = useRef({ start: 0, end: 0 });
  const viewportRef = useRef(0);
  const followRef = useRef(true);
  const pickRef = useRef<(id: string) => number | null>(() => null);
  const onHeightRef = useRef<(id: string, height: number) => void>(() => {});
  stickRef.current = stick;
  unpinnedRef.current = unpinned;

  for (const id of arrive.keys()) {
    if (!born.current.has(id)) born.current.set(id, performance.now());
  }

  // Past the threshold, waiting lines stay mounted at the bottom (the flex
  // order that pins them) and the rest of the history is a measured window.
  // A chat with older rows still to load is long, and it keeps its place by
  // the measured window when they come in.
  const virtual = rows.length > VIRTUAL_THRESHOLD || olderRows > 0;
  virtualRef.current = virtual;
  const flow = virtual ? rows.filter((row) => !isPinned(row)) : rows;
  const pinned = virtual ? rows.filter(isPinned) : [];
  const offsets = virtual
    ? rowOffsets(
        flow.length,
        (i) => heightsRef.current.get(rowKey(flow[i])) ?? ROW_ESTIMATE,
        gap,
      )
    : [];
  offsetsRef.current = offsets;
  flowLenRef.current = flow.length;
  const followBottom = stick && !unpinned && !highlightId && !resumeHold;
  const focusId = highlightId ?? (resumeHold ? resumeId : null);
  const focusIndex = virtual ? indexOfRow(flow, focusId) : -1;
  const flowTotal = offsets[flow.length] ?? 0;
  const win = virtual
    ? flowWindow({
        count: flow.length,
        scrollTop,
        viewport,
        offsets,
        stick: followBottom,
      })
    : { start: 0, end: rows.length, virtual: false };
  rangeRef.current = { start: win.start, end: win.end };
  viewportRef.current = viewport;
  followRef.current = followBottom;
  const pendingAskId = pendingQuestionId(rows) ?? outsideAskId;
  const wanted: number[] = [];
  if (virtual) {
    if (focusIndex >= 0) wanted.push(focusIndex);
    const picked = indexOfRow(flow, queuePick);
    if (picked >= 0) wanted.push(picked);
    const asking = indexOfRow(flow, askJump);
    if (asking >= 0) wanted.push(asking);
  }
  const mounted = virtual
    ? mountedIndexes(
        win.start,
        win.end,
        extraIndexes(flow.length, win.start, win.end, wanted),
      )
    : [];
  const offsetsKey = `${heightRev}:${flow.length}:${flowTotal}:${gap}`;

  // A row plays its entrance the first time it mounts. Scrolling back to it
  // later must not play it again. A remount in the same instant (strict mode)
  // still does.
  pickRef.current = (id: string) => {
    const fresh = arrive.get(id);
    if (fresh === undefined) return null;
    const now = performance.now();
    const bornAt = born.current.get(id) ?? now;
    const seen = opened.current.get(id);
    if (seen !== undefined && now - seen > 50) return null;
    opened.current.set(id, now);
    if (now - bornAt > ARRIVE_MS) return null;
    return fresh;
  };
  onHeightRef.current = (id: string, height: number) => {
    const first = !heightsRef.current.has(id);
    if (!acceptHeight(heightsRef.current.get(id), height)) return;
    heightsRef.current.set(id, height);
    // A new row's first height, taken in its layout effect, is used in the
    // same commit. Left to the next frame, the row was painted once at the
    // estimate and the chat below it jumped when the real height came: each
    // line that arrived in a long chat shook the thread for a frame.
    if (first) {
      setHeightRev((n) => n + 1);
      return;
    }
    if (heightRaf.current) return;
    heightRaf.current = requestAnimationFrame(() => {
      heightRaf.current = 0;
      setHeightRev((n) => n + 1);
    });
  };

  useEffect(
    () => () => {
      if (heightRaf.current) cancelAnimationFrame(heightRaf.current);
    },
    [],
  );

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const apply = () => {
      const next = el.clientHeight;
      setViewport((v) => (Math.abs(v - next) < 1 ? v : next));
      const n = parseFloat(getComputedStyle(el).getPropertyValue("--space-14"));
      if (Number.isFinite(n) && n > 0) setGap((g) => (g === n ? g : n));
    };
    apply();
    const ro = new ResizeObserver(apply);
    ro.observe(el);
    return () => ro.disconnect();
  }, [selected, selectedKind]);

  useEffect(() => {
    unpinnedRef.current = false;
    setUnpinned(false);
  }, [selected, selectedKind]);

  useEffect(() => {
    const el = ref.current;
    if (el && stick && !highlightId && !resumeHold) el.scrollTop = el.scrollHeight;
    syncStick();
    syncAsk();
  }, [
    messages,
    stick,
    selected,
    selectedKind,
    streaming,
    highlightId,
    showTools,
    heightRev,
    resumeHold,
    viewport,
  ]);

  // The scroll that mounts a virtual row measures the card before it exists.
  // Measure again after that commit. A row that grows later (an image) has
  // no scroll event, so the observer covers that.
  useLayoutEffect(() => {
    syncAsk();
  }, [scrollTop, viewport, heightRev, pendingAskId]);

  // Following the end, a row that grows or a thread that narrows pulls the
  // thread back down before paint, so a reflow never leaves it short.
  useResized(ref, resizedRef, [selected, selectedKind]);

  // Splitting or joining the chat rebuilds the box around the thread, and
  // WebKit drops its scroll to the top. Put it back before paint, before the
  // scroll event that drop fires can read it as the reader moving up. A reader
  // part way up goes back to the line they were on, not the pixel: the lines
  // wrap differently at the new width.
  const splitRef = useRef(split);
  useLayoutEffect(() => {
    if (splitRef.current === split) return;
    splitRef.current = split;
    restore(stickRef.current && !unpinnedRef.current && !highlightId && !holdRef.current);
  }, [split]);

  // The question row may mount only after this jump asks for it. Line the
  // card up once it is on the page, then let the reader scroll again.
  useLayoutEffect(() => {
    if (!askJump) return;
    const root = ref.current;
    const card = root ? pendingCard(root, askJump) : null;
    if (!root || !card) {
      setAskJump(null);
      return;
    }
    const delta =
      card.getBoundingClientRect().top - root.getBoundingClientRect().top - ASK_INSET;
    if (Math.abs(delta) > 1) root.scrollTop += delta;
    setScrollTop(root.scrollTop);
    setAskJump(null);
    syncStick();
    syncAsk();
  }, [askJump]);

  // The entrance grows the row after this commit. Follow it to the bottom
  // unless the reader has already moved up.
  useLayoutEffect(() => {
    if (!stick || highlightId || resumeHold || arrive.size === 0) return;
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const el = ref.current;
    if (!el) return;
    const until = performance.now() + ARRIVE_MS;
    let locked = el.scrollTop;
    let raf = 0;
    const tick = (now: number) => {
      const node = ref.current;
      if (!node || now >= until) return;
      if (node.scrollTop < locked - 1) return;
      node.scrollTop = node.scrollHeight;
      locked = node.scrollTop;
      raf = requestAnimationFrame(tick);
    };
    el.scrollTop = el.scrollHeight;
    locked = el.scrollTop;
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [arrive, stick, highlightId, resumeHold]);

  // A measured row above the viewport would shove what the reader is looking
  // at. Move scrollTop by the same amount before paint. Stuck to the bottom,
  // follow the new height instead.
  useLayoutEffect(() => {
    if (!virtual) {
      prevOffsets.current = null;
      return;
    }
    const el = ref.current;
    const before = prevOffsets.current;
    if (el && followBottom) {
      const next = el.scrollHeight;
      if (Math.abs(el.scrollTop - next) > 1) el.scrollTop = next;
    } else if (
      el &&
      before &&
      before.length === offsets.length &&
      prevKeys.current?.[anchorIndex(before, el.scrollTop, flow.length)] ===
        rowKey(flow[anchorIndex(before, el.scrollTop, flow.length)])
    ) {
      // A jumped-to row holds its place while the rows above it are measured;
      // at the very top, the first row would, and the hit slid off screen.
      // Just after a change of width it is the line put back that holds: the
      // row over it, when the top is in the gap between them, is taller now.
      const kept = focusIndex >= 0 ? focusIndex : indexOfRow(flow, held());
      const anchor = kept >= 0 ? kept : anchorIndex(before, el.scrollTop, flow.length);
      const shift = anchorShift(before, offsets, anchor);
      if (shift) el.scrollTop += shift;
    } else if (el && before && prevKeys.current && !highlightId) {
      // Rows came in or went from above: the row at the top of the screen
      // stays where it was. A jump places its row itself. A thread that got
      // shorter was pulled up by the browser first, so go by where it was.
      const shrank = (offsets[flow.length] ?? 0) < (before[before.length - 1] ?? 0);
      const next = scrollAfterPrepend(
        before,
        prevKeys.current,
        offsets,
        flow.map(rowKey),
        shrank ? Math.max(el.scrollTop, last() ?? 0) : el.scrollTop,
      );
      if (next !== null) {
        el.scrollTop = next;
        setScrollTop(next);
      }
    }
    prevOffsets.current = offsets;
    prevKeys.current = flow.map(rowKey);
  }, [virtual, offsetsKey, followBottom, flow.length]);

  useReseat(chatKey, messages, reseat, virtualRef);

  const olderRef = useRef(olderRows);
  olderRef.current = olderRows;
  const loadOlderRef = useRef(onLoadOlder);
  loadOlderRef.current = onLoadOlder;

  // Still near the top after a load, or too little shown to scroll at all:
  // no scroll event will ask, as rows that are all hidden tool calls add
  // nothing to scroll past. Keep loading until there is room.
  useEffect(() => {
    const el = ref.current;
    if (!el || !ready || olderRows <= 0 || highlightId) return;
    const short = el.scrollHeight - el.clientHeight < LOAD_OLDER_PX;
    const atTop = unpinnedRef.current && el.scrollTop < LOAD_OLDER_PX;
    if (short || atTop) loadOlderRef.current?.();
  }, [ready, olderRows, rows.length, chatKey, highlightId]);

  useEffect(() => {
    if (!jumpSeq) return;
    jumpBottom();
  }, [jumpSeq]);

  // Put the window on the hit before paint, so the rows around it mount.
  // `focusReady` flips when the row appears; a later token must not scroll
  // the reader back.
  const focusReady = focusIndex >= 0;
  useLayoutEffect(() => {
    if (!virtual || !focusId || focusIndex < 0) return;
    const el = ref.current;
    if (!el) return;
    const top = scrollForIndex(
      offsets,
      focusIndex,
      el.clientHeight,
      offsets[flow.length] ?? 0,
    );
    if (Math.abs(el.scrollTop - top) > 1) el.scrollTop = top;
    setScrollTop(top);
    if (el.clientHeight > 0) setViewport(el.clientHeight);
  }, [focusId, focusReady, virtual]);

  // Bring the hit on screen once its row is drawn: it may not be loaded or
  // mounted when the id arrives, so every render looks until it is. Lines
  // coming in bring it back to the middle, unless the reader has moved.
  // A move to another part of the same message is a new jump.
  const jumpKey = highlightId && JSON.stringify([highlightId, highlightPart]);
  const jumped = useRef<{ key: string; messages: ChatMessage[] } | null>(null);
  const leftJump = useRef<string | null>(null);
  const [drawnId, setDrawnId] = useState<string | null>(null);
  useEffect(() => {
    if (!highlightId || !jumpKey) {
      jumped.current = null;
      leftJump.current = null;
      if (drawnId) setDrawnId(null);
      return;
    }
    if (leftJump.current === jumpKey) return;
    leftJump.current = null;
    if (jumped.current?.key === jumpKey && jumped.current.messages === messages) return;
    const el = ref.current?.querySelector(
      `[data-msg-id="${CSS.escape(highlightId)}"]`,
    ) as HTMLElement | null | undefined;
    if (!el) return;
    jumped.current = { key: jumpKey, messages };
    (partElement(el, highlightPart) ?? el).scrollIntoView({ block: "center", behavior: "smooth" });
    if (drawnId !== highlightId) setDrawnId(highlightId);
  });

  // Open on the divider: the first line the reader has not seen at the top.
  // Once there, a scroll that reaches the bottom is the reader's own.
  useLayoutEffect(() => {
    if (!resumeHold || highlightId || movedRef.current) return;
    const root = ref.current;
    const el = root?.querySelector("[data-resume-divider]");
    if (!root || !(el instanceof HTMLElement)) return;
    const top =
      el.getBoundingClientRect().top - root.getBoundingClientRect().top + root.scrollTop;
    root.scrollTop = Math.max(0, top - 8);
    // A thread that still ends in view has nothing below to hold for.
    settledRef.current = true;
    syncStick();
  }, [resumeHold, resumeId, highlightId, virtual, heightRev]);

  // Expiry is its own effect on its own clock. Sharing the one above meant a
  // streaming thread re-armed the timer on every tick, so a flashed note never
  // stopped flashing and the scroll kept snapping back.
  const doneRef = useRef(onHighlightDone);
  doneRef.current = onHighlightDone;
  // The part's own flash. Set on the element: no line redraws for it.
  useEffect(() => {
    if (!highlightPart || drawnId !== highlightId || !highlightId) return;
    const row = ref.current?.querySelector(`[data-msg-id="${CSS.escape(highlightId)}"]`);
    const el = row && partElement(row, highlightPart);
    el?.classList.add("flash");
    return () => el?.classList.remove("flash");
  }, [highlightId, highlightPart, drawnId]);

  // Timed from when the row is drawn, not from the ask: an older page can take
  // longer than the flash. A row that is loaded but never drawn here (it sits
  // in a side chat) ends the same way.
  const drawn = !!highlightId && drawnId === highlightId;
  const loaded = !!highlightId && messages.some((m) => m.id === highlightId);
  useEffect(() => {
    if (!highlightId || (!drawn && !loaded)) return;
    const t = window.setTimeout(() => doneRef.current?.(), 1600);
    return () => window.clearTimeout(t);
  }, [highlightId, highlightPart, drawn, loaded]);

  useEffect(() => {
    if (!queuePick) return;
    const root = ref.current;
    if (!root) return;
    const el = root.querySelector(
      `[data-msg-id="${CSS.escape(queuePick)}"]`,
    ) as HTMLElement | null;
    el?.scrollIntoView({ block: "nearest" });
  }, [queuePick]);

  function startOf(row: ThreadRow): number | null {
    const start = arrive.get(rowKey(row));
    return start === undefined ? null : start;
  }

  function oneRow(row: ThreadRow, start: number | null) {
    const id = rowKey(row);
    let node: ReactNode;
    if (row.kind === "tools") {
      node = <ToolGroup items={row.msgs} highlightId={highlightId} />;
    } else if (row.kind === "files") {
      node = <FileGroup msgs={row.msgs} flashId={highlightId} />;
    } else if (row.kind === "subs") {
      node = <SubRun items={row.msgs} agent={currentAgent ?? null} highlightId={highlightId} />;
    } else if (row.kind === "notes") {
      node = (
        <NoteGroup
          items={row.msgs}
          live={row === askedRun ? asked?.line : undefined}
          livePeer={row === askedRun ? asked?.peer : undefined}
          self={row === askedRun ? currentAgent : null}
          agents={agents}
          selectedKind={selectedKind}
          onSelectAgent={openAgent}
          onReply={onReply}
          onJump={onJump}
          peekFocus={peekFocus}
          onPeek={onPeek}
          highlightId={highlightId}
        />
      );
    } else {
      const m = row.msg;
      // Dots sit under the reply that is arriving, from the first
      // tokens until the turn ends. A working row of its own carries
      // them instead, so the finished lines do not grow a second tail.
      const caret =
        streaming &&
        m.role === "assistant" &&
        m.id === lastVisible?.id &&
        !typingFrom.has(m.from);
      // A jump to a picture or a card flashes that alone.
      const flash = highlightId === m.id && !highlightPart;
      const revise = queueActions(m);
      node = m.secret_event ? (
        <SecretEventLine event={m.secret_event} />
      ) : m.answer && !m.queued ? (
        (() => {
          const cardMsg = messages.find((x) => x.choice?.answer_row === m.id);
          return (
            <AnswerLine
              message={m}
              card={cardMsg?.choice ?? null}
              // The card as it was answered, read only: no callbacks, so
              // nothing on it can be picked, typed, undone or handed on.
              cardView={
                cardMsg?.choice ? (
                  <ChoiceCard
                    card={cardMsg.choice}
                    agents={agents}
                    asker={cardMsg.from || null}
                    showAllOptions
                  />
                ) : null
              }
            />
          );
        })()
      ) :
        m.role === "system" && m.from !== "user" ? (
          <SystemOrIncoming
            message={m}
            agents={agents}
            selectedKind={selectedKind}
            onSelectAgent={openAgent}
            onReply={onReply}
            onJump={onJump}
            peekFocus={peekFocus}
            onPeek={onPeek}
            flash={flash}
            onOpenRoutines={onOpenRoutines}
            onOpenSkill={onOpenSkill}
            chatAgent={currentAgent?.id ?? null}
          />
        ) : (
          <Bubble
            message={m}
            agents={agents}
            selected={selected}
            selectedKind={selectedKind}
            currentAgent={currentAgent}
            caret={caret}
            onSelectAgent={openAgent}
            onApprove={
              onApprove
                ? (allow, always) => onApprove(allow, m.from, always)
                : undefined
            }
            onAnswerChoice={
              onAnswerChoice
                ? (answers, values, others, closed, attachments, note, spawn) =>
                    onAnswerChoice(m.from, m.id, answers, values, others, closed, attachments, note, spawn)
                : undefined
            }
            onUndoAnswer={onUndoAnswer ? () => onUndoAnswer(m.from, m.id) : undefined}
            onSendHeldNow={onSendHeldNow ? () => onSendHeldNow(m.from, m.id) : undefined}
            onSnooze={onSnooze ? (until, when) => onSnooze(m.from, m.id, until, when) : undefined}
            onHandOff={onHandOff ? (to, note) => onHandOff(m.from, m.id, to, note) : undefined}
            answerWaiting={!!m.choice?.answer_row && waitingRows.has(m.choice.answer_row)}
            onCancel={
              revise.cancel && onCancelQueued
                ? () => onCancelQueued(m.id)
                : undefined
            }
            onEdit={
              revise.edit && onEditQueued && !m.answer
                ? (text, replies) => onEditQueued(m.id, text, replies, m.skills, splitReplies(m.text || "").forwards)
                : undefined
            }
            onSend={
              revise.cancel && onSendQueued
                ? () => onSendQueued(m.id)
                : undefined
            }
            picked={queuePick === m.id}
            queueAct={queueActs?.[m.id]}
            onReply={onReply}
            onJump={onJump}
            flash={flash}
            faceId={faceId}
            cont={cont.has(m.id)}
            lookAtCaret={lookAtCaret}
          />
        );
    }
    const time = clocks.get(id);
    const pin = row.kind === "msg" && row.msg.queued;
    return (
      <MsgSlot
        key={id}
        id={id}
        className={pin ? "pin-bottom" : undefined}
        start={start}
      >
        {time ? <ThreadTime ts={time.ts} label={time.label} /> : null}
        {resumeId && rowHas(row, resumeId) ? <NewFromHere /> : null}
        {node}
      </MsgSlot>
    );
  }

  function takeOver() {
    movedRef.current = true;
  }

  /** The reader is scrolling: a jump on its way is given up, one that arrived lets go. */
  function leaveJump() {
    takeOver();
    if (!jumpKey) return;
    leftJump.current = jumpKey;
    if (jumped.current?.key !== jumpKey) doneRef.current?.();
  }

  function pendingCard(root: HTMLElement, id: string): HTMLElement | null {
    const card = root.querySelector(
      `[data-msg-id="${CSS.escape(id)}"] .choice-card.is-pending`,
    );
    return card instanceof HTMLElement ? card : null;
  }

  function syncAsk() {
    const root = ref.current;
    const id = pendingAskId;
    let next: AskJump | null = null;
    if (root && id && root.clientHeight >= 8) {
      const card = pendingCard(root, id);
      if (card) {
        const view = root.getBoundingClientRect();
        const box = card.getBoundingClientRect();
        next = questionJumpDir({
          viewHeight: view.height,
          cardOffsetTop: box.top - view.top,
          rowTop: 0,
          rowBottom: 0,
        });
      } else if (virtual) {
        const index = indexOfRow(flow, id);
        if (index >= 0) {
          const top = (offsets[index] ?? 0) - root.scrollTop;
          const bottom = (offsets[index + 1] ?? offsets[index] ?? 0) - root.scrollTop;
          next = questionJumpDir({
            viewHeight: root.clientHeight,
            cardOffsetTop: null,
            rowTop: top,
            rowBottom: bottom,
          });
        } else if (outsideAskId === id) {
          next = "up";
        }
      } else if (outsideAskId === id) {
        next = "up";
      }
    }
    setAskDir((cur) => (cur === next ? cur : next));
  }
  resizedRef.current = () => {
    if (stickRef.current && !unpinnedRef.current && !highlightId && !holdRef.current) pin();
    else syncStick();
    syncAsk();
  };

  function jumpToQuestion() {
    const id = pendingAskId;
    const root = ref.current;
    if (!id || !root) return;
    movedRef.current = true;
    if (holdRef.current) {
      holdRef.current = false;
      setResume((r) => (r && r.hold ? { ...r, hold: false } : r));
    }
    unpinnedRef.current = true;
    setUnpinned(true);
    onStick(false);
    const index = virtual ? indexOfRow(flow, id) : -1;
    if (index < 0 && !rows.some((row) => rowHas(row, id))) {
      onJump?.(id);
      return;
    }
    if (virtual && index >= 0) {
      const top = Math.max(0, (offsets[index] ?? 0) - ASK_INSET);
      root.scrollTop = top;
      setScrollTop(top);
    }
    setAskJump(id);
  }

  function onThreadScroll() {
    const move = syncStick();
    syncAsk();
    if (move === "bottom" && unpinnedRef.current) {
      unpinnedRef.current = false;
      setUnpinned(false);
    } else if (move === "up" && !unpinnedRef.current) {
      unpinnedRef.current = true;
      setUnpinned(true);
    }
    const el = ref.current;
    // Near the top of what is loaded: the rows before it.
    // Not while a jump holds a row in place: rows coming in above would push it off.
    if (el && olderRef.current > 0 && !highlightId && el.scrollTop < LOAD_OLDER_PX) loadOlderRef.current?.();
    if (!el || !virtualRef.current) return;
    const nextTop = el.scrollTop;
    const nextView = el.clientHeight;
    const gapPx = el.scrollHeight - nextTop - nextView;
    const atBottom = gapPx < STICK_PX;
    const follow = atBottom && stickRef.current && !highlightId && !holdRef.current;
    const next = flowWindow({
      count: flowLenRef.current,
      scrollTop: nextTop,
      viewport: nextView,
      offsets: offsetsRef.current,
      stick: follow,
    });
    const changed =
      next.start !== rangeRef.current.start ||
      next.end !== rangeRef.current.end ||
      Math.abs(nextView - viewportRef.current) > 1 ||
      follow !== followRef.current;
    if (!changed) return;
    rangeRef.current = { start: next.start, end: next.end };
    viewportRef.current = nextView;
    followRef.current = follow;
    setScrollTop(nextTop);
    setViewport(nextView);
  }

  return (
    <PictureAlbumProvider album={album}>
    <AnswerEnterContext.Provider value={enterSends}>
    <ForwardContext.Provider value={forwarding}>
    <BookmarkProvider agent={currentAgent} onSet={onBookmark}>
    <div className="thread-wrap">
      <div
        className="thread"
        ref={threadRef}
        onScroll={onThreadScroll}
        onWheel={leaveJump}
        // The scrollbar is the thread itself; a press on a line is not a scroll.
        onPointerDown={(e) => (e.target === e.currentTarget ? leaveJump : takeOver)()}
        onTouchMove={leaveJump}
        onKeyDown={(e) => (SCROLL_KEYS.has(e.key) ? leaveJump : takeOver)()}
      >
        {virtual ? (
          flow.length > 0 ? (
            <div className="thread-window" style={{ height: flowTotal }}>
              {mounted.map((i) => {
                const row = flow[i];
                const id = rowKey(row);
                return (
                  <VirtualRow
                    key={id}
                    id={id}
                    top={offsets[i] ?? 0}
                    pick={pickRef}
                    onHeight={onHeightRef}
                  >
                    {(start) => oneRow(row, start)}
                  </VirtualRow>
                );
              })}
            </div>
          ) : null
        ) : (
          rows.map((row) => oneRow(row, startOf(row)))
        )}
        {pinned.map((row) => oneRow(row, startOf(row)))}
        {empty ? <EmptyChat agent={currentAgent} lookAtCaret={lookAtCaret} /> : null}
        {placeholders.map((agent) => {
          const id = "working-" + agent.id;
          const start = arrive.get(id);
          return (
            <MsgSlot
              key={id}
              id={id}
              start={start === undefined ? null : start}
              typing
            >
              <Incoming
                message={{
                  id,
                  role: "assistant",
                  from: agent.id,
                  text: "",
                  ts: 0,
                }}
                agent={agent}
                who={agent.name || agent.id}
                agents={agents}
                caret
                openName={false}
                showName={false}
                showFace
                lookAtCaret={lookAtCaret}
                onSelectAgent={openAgent}
              />
            </MsgSlot>
          );
        })}

      </div>
      <JumpDock
        chatKey={chatKey}
        away={away}
        askDir={askDir}
        onBottom={jumpBottom}
        onQuestion={jumpToQuestion}
      />
    </div>
    </BookmarkProvider>
    </ForwardContext.Provider>
    </AnswerEnterContext.Provider>
    </PictureAlbumProvider>
  );
}

/**
 * Whether a thread is at its bottom, for the thread and the side chat alike.
 * The side chat once kept its own copy without the button, and new notes
 * piled up out of sight there with nothing to say so. It also undoes a
 * sideways slide: see .thread in styles.css.
 */
export function useStick(
  ref: RefObject<HTMLDivElement | null>,
  onStick: (stick: boolean) => void,
) {
  const [away, setAway] = useState(false);
  // Where the last check found the thread, to tell a move up from a reflow.
  const lastTop = useRef<number | null>(null);
  // The line the reader is on, part way up, and whether it was put back after
  // a change of width, with no move since.
  const place = useRef<Place | null>(null);
  const putBack = useRef(false);

  function sync(): StickMove {
    const el = ref.current;
    if (!el) return null;
    if (el.scrollLeft !== 0) el.scrollLeft = 0;
    // A narrower or wider thread wraps its lines differently, so the same
    // pixel is another message. That is nobody's move: put the line back.
    const turned = !!place.current && el.clientWidth > 0 && el.clientWidth !== place.current.width;
    if (turned) seat(el);
    const top = el.scrollTop;
    const gap = el.scrollHeight - top - el.clientHeight;
    const overflow = el.scrollHeight - el.clientHeight > 8;
    const move = turned ? null : stickMove(lastTop.current, top, gap);
    // Only a move picks another line: a row still being measured can lie over
    // the one that was put back.
    const moved = !place.current || lastTop.current === null || Math.abs(top - lastTop.current) > 1;
    if (!turned && gap < STICK_PX) place.current = null;
    else if (!turned && moved) {
      place.current = readPlace(el);
      putBack.current = false;
    }
    lastTop.current = top;
    if (move === "bottom") onStick(true);
    else if (move === "up") onStick(false);
    setAway(overflow && gap >= STICK_PX);
    return move;
  }

  function jump() {
    const el = ref.current;
    if (!el) return;
    el.scrollTop = el.scrollHeight;
    lastTop.current = el.scrollTop;
    place.current = null;
    putBack.current = false;
    onStick(true);
    setAway(false);
  }

  /**
   * Back to the end after the thread changed size. A reader who has moved
   * up since the last check is left there, and that move is reported.
   */
  function pin() {
    const el = ref.current;
    if (!el) return;
    const top = el.scrollTop;
    const gap = el.scrollHeight - top - el.clientHeight;
    if (stickMove(lastTop.current, top, gap) !== "up" && gap > 1) {
      el.scrollTop = el.scrollHeight;
    }
    sync();
  }

  /** Put the line the reader was on back. False when there is none to put. */
  function seat(el: HTMLDivElement): boolean {
    const at = place.current;
    const top = at && placeScroll(el, at);
    if (at) at.width = el.clientWidth;
    if (top === null) return false;
    if (Math.abs(el.scrollTop - top) > 1) el.scrollTop = top;
    lastTop.current = el.scrollTop;
    putBack.current = true;
    return true;
  }

  /** Back to where the thread was after the box around it was rebuilt. */
  function restore(follow: boolean) {
    const el = ref.current;
    if (!el) return;
    if (follow || !seat(el)) {
      const top = rebuiltTop(follow, lastTop.current, el.scrollHeight);
      if (top !== null && Math.abs(el.scrollTop - top) > 1) el.scrollTop = top;
      if (follow) place.current = null;
    }
    sync();
  }

  /**
   * Rows left the thread. A reader part way up stays on their line; when it
   * went too, on the oldest one left.
   */
  function reseat() {
    const el = ref.current;
    if (!el || !place.current) return;
    if (!seat(el)) {
      el.scrollTop = 0;
      place.current = null;
    }
    sync();
  }

  /** Where the last check found the thread. */
  const last = () => lastTop.current;

  /** The line a change of width put back, until the thread moves again. */
  const held = () => (putBack.current ? place.current?.id ?? null : null);

  return { away, sync, jump, pin, restore, held, reseat, last };
}

/**
 * A short thread is in normal flow, and WebKit does not anchor its scroll: when
 * some of its rows leave (the retention setting), put the reader's line back.
 * A windowed thread (`windowed`) keeps its own place. Rows that all changed are
 * another chat, with no line to keep.
 */
export function useReseat(
  key: string,
  rows: readonly { id: string }[],
  reseat: () => void,
  windowed?: RefObject<boolean>,
) {
  const before = useRef({ key, rows });
  useLayoutEffect(() => {
    const was = before.current;
    before.current = { key, rows };
    if (was.key !== key || was.rows === rows || windowed?.current) return;
    const now = new Set(rows.map((m) => m.id));
    const stayed = was.rows.filter((m) => now.has(m.id)).length;
    if (stayed > 0 && stayed < was.rows.length) reseat();
  }, [rows, key]);
}

/**
 * Calls `onResize` when the thread or a row in it changes size: a picture
 * that loads, a code block that wraps, a narrower window. None of these
 * has to move the scroll, so no scroll event may say so.
 */
export function useResized(
  ref: RefObject<HTMLDivElement | null>,
  onResize: RefObject<() => void>,
  deps: readonly unknown[],
) {
  useEffect(() => {
    const root = ref.current;
    if (!root) return;
    const poke = () => onResize.current();
    const ro = new ResizeObserver(poke);
    const arm = () => {
      ro.disconnect();
      ro.observe(root);
      for (const child of root.children) ro.observe(child);
    };
    arm();
    const mo = new MutationObserver(arm);
    mo.observe(root, { childList: true });
    root.addEventListener("load", poke, true);
    return () => {
      mo.disconnect();
      ro.disconnect();
      root.removeEventListener("load", poke, true);
    };
  }, deps);
}

const JUMP_HIDDEN: JumpFrame = {
  at: 0,
  downOn: false,
  askOn: false,
  down: "alone",
  ask: "alone",
};

/**
 * Both jump buttons stay mounted while either one is on screen, so a
 * newcomer can fade up into a seat the other button has already slid to.
 * The thread is not remounted per chat, so a chat change starts from nothing.
 */
function JumpDock({
  chatKey,
  away,
  askDir,
  onBottom,
  onQuestion,
}: {
  chatKey: string;
  away: boolean;
  askDir: AskJump | null;
  onBottom: () => void;
  onQuestion: () => void;
}) {
  const asking = askDir != null;
  const barRef = useRef<HTMLDivElement>(null);
  const downRef = useRef<HTMLButtonElement>(null);
  const askRef = useRef<HTMLButtonElement>(null);
  const settledRef = useRef<JumpMode>("none");
  const liveRef = useRef(false);
  const seenChat = useRef(chatKey);
  const dirRef = useRef<AskJump>(askDir ?? "down");
  const [present, setPresent] = useState(false);
  const [live, setLive] = useState(false);
  const [frame, setFrame] = useState<JumpFrame>(JUMP_HIDDEN);
  if (askDir) dirRef.current = askDir;
  if (seenChat.current !== chatKey) {
    seenChat.current = chatKey;
    settledRef.current = "none";
    liveRef.current = false;
    if (present || live) {
      setPresent(false);
      setLive(false);
      setFrame(JUMP_HIDDEN);
    }
  }

  useLayoutEffect(() => {
    const bar = barRef.current;
    if (!bar) return;
    const down = downRef.current?.offsetWidth ?? 0;
    const ask = askRef.current?.offsetWidth ?? 0;
    if (down) bar.style.setProperty("--down-w", `${down}px`);
    if (ask) bar.style.setProperty("--ask-w", `${ask}px`);
  });

  useLayoutEffect(() => {
    let cancel = false;
    const timers: number[] = [];
    const rafs: number[] = [];
    const later = (fn: () => void) => {
      const id = requestAnimationFrame(() => {
        if (!cancel) fn();
      });
      rafs.push(id);
    };
    const to = jumpMode(away, asking);
    const from = settledRef.current;
    // Nothing showing, and nothing wanted: don't mount the dock.
    // A reversal before the slide finishes still has the old mode here,
    // so that case falls through and paints that mode's final seats.
    if (from === "none" && to === "none") {
      setPresent(false);
      setLive(false);
      liveRef.current = false;
      return () => {
        cancel = true;
      };
    }
    const reduce = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    const frames = jumpFrames(from, to, reduce);
    setPresent(true);

    const measure = () => {
      const bar = barRef.current;
      if (!bar) return;
      const down = downRef.current?.offsetWidth ?? 0;
      const ask = askRef.current?.offsetWidth ?? 0;
      if (down) bar.style.setProperty("--down-w", `${down}px`);
      if (ask) bar.style.setProperty("--ask-w", `${ask}px`);
    };
    const apply = (next: JumpFrame) => {
      if (cancel) return;
      measure();
      setFrame(next);
    };
    const finish = () => {
      if (cancel) return;
      settledRef.current = to;
      if (to !== "none") return;
      timers.push(
        window.setTimeout(() => {
          if (cancel) return;
          setPresent(false);
          setLive(false);
          liveRef.current = false;
        }, reduce ? 0 : JUMP_RISE_MS),
      );
    };
    const run = () => {
      if (cancel) return;
      if (!barRef.current) {
        later(run);
        return;
      }
      measure();
      if (reduce) {
        setLive(false);
        liveRef.current = false;
        apply(frames[0]);
        finish();
        return;
      }
      if (from === "none") {
        setLive(false);
        liveRef.current = false;
        apply({ ...frames[0], downOn: false, askOn: false });
        later(() => {
          setLive(true);
          liveRef.current = true;
          later(() => {
            apply(frames[0]);
            finish();
          });
        });
        return;
      }
      if (!liveRef.current) {
        setLive(true);
        liveRef.current = true;
      }
      frames.forEach((next, i) => {
        const go = () => {
          apply(next);
          if (i === frames.length - 1) finish();
        };
        if (next.at === 0) go();
        else timers.push(window.setTimeout(go, next.at));
      });
    };
    run();
    return () => {
      cancel = true;
      rafs.forEach((id) => cancelAnimationFrame(id));
      timers.forEach((id) => clearTimeout(id));
    };
  }, [away, asking, chatKey]);

  if (!present) return null;
  const pair = frame.down === "pair" || frame.ask === "pair";
  return (
    <div
      ref={barRef}
      className={"jump-bar" + (pair ? " is-pair" : "") + (live ? " live" : "")}
    >
      <JumpBottom ref={downRef} on={frame.downOn} onClick={onBottom} />
      <JumpQuestion
        ref={askRef}
        dir={dirRef.current}
        on={frame.askOn}
        onClick={onQuestion}
      />
    </div>
  );
}

const JumpQuestion = forwardRef<
  HTMLButtonElement,
  { onClick: () => void; dir: AskJump; on: boolean }
>(function JumpQuestion({ onClick, dir, on }, ref) {
  const t = useT();
  const label = t("thread.jumpQuestion");
  return (
    <button
      ref={ref}
      type="button"
      className={on ? "jump-question is-on" : "jump-question"}
      title={label}
      aria-label={label}
      aria-hidden={on ? undefined : true}
      tabIndex={on ? undefined : -1}
      onClick={onClick}
    >
      <CircleHelp size={15} />
      <span>{label}</span>
      {dir === "up" ? <ChevronUp size={15} /> : <ChevronDown size={15} />}
    </button>
  );
});

export const JumpBottom = forwardRef<
  HTMLButtonElement,
  { onClick: () => void; on?: boolean }
>(function JumpBottom({ onClick, on }, ref) {
  const t = useT();
  const docked = on !== undefined;
  const label = t("thread.jumpBottom");
  return (
    <button
      ref={ref}
      type="button"
      className={docked && on ? "jump-bottom is-on" : "jump-bottom"}
      title={label}
      aria-label={label}
      aria-hidden={docked && !on ? true : undefined}
      tabIndex={docked && !on ? -1 : undefined}
      onClick={onClick}
    >
      <ChevronDown size={18} />
    </button>
  );
});

function EmptyChat({
  agent,
  lookAtCaret = false,
}: {
  agent: AgentInfo | null;
  lookAtCaret?: boolean;
}) {
  const t = useT();
  if (agent) {
    return (
      <div className="empty-chat">
        <Avatar
          id={agent.id}
          name={agent.name || agent.id}
          src={agent.avatar}
          shape={agent.avatar_shape}
          color={agent.avatar_color}
          status={agent.status}
          lookAtCaret={lookAtCaret}
        />
        <strong>{agent.name || agent.id}</strong>
        <span>{t("thread.startChat")}</span>
      </div>
    );
  }
  return <div className="empty-chat">{t("thread.pickChat")}</div>;
}

function SystemOrIncoming({
  message: m,
  agents,
  selectedKind,
  onSelectAgent,
  onReply,
  onJump,
  peekFocus = null,
  onPeek,
  flash = false,
  showChip = true,
  onOpenRoutines,
  onOpenSkill,
  chatAgent = null,
}: {
  /** The bot whose chat this is. */
  chatAgent?: string | null;
  message: ChatMessage;
  agents: AgentInfo[];
  selectedKind: Kind;
  onSelectAgent?: (id: string) => void;
  onReply?: (target: ReplyTarget) => void;
  onJump?: (id: string) => void;
  peekFocus?: string | null;
  onPeek?: (peerId: string, focus?: string[]) => void;
  flash?: boolean;
  /** A lone note's run already names it, so a second chip would repeat it. */
  showChip?: boolean;
  onOpenRoutines?: () => void;
  onOpenSkill?: (name: string) => void;
}) {
  const t = useT();
  if (m.from === "user") {
    return (
      <Bubble
        message={{ ...m, role: "user" }}
        agents={agents}
        selected={null}
        selectedKind={selectedKind}
        currentAgent={null}
        onSelectAgent={onSelectAgent}
        onReply={onReply}
        onJump={onJump}
        flash={flash}
      />
    );
  }
  if (m.kind === "file") return <FileGroup msgs={[m]} flashId={flash ? m.id : null} />;
  const from = String(m.from || "");
  if (from === "crew") {
    // A note the daemon wrote about the conversation itself, not a bot speaking.
    const text = displayText(m);
    if (m.kind === "login" || m.kind === "login_done") {
      return (
        <LoginLine agent={chatAgent} text={text} done={m.kind === "login_done"} flash={flash} id={m.id} />
      );
    }
    // Switching a routine in the sheet leaves this sentence. It opens that sheet.
    if (routineSwitchName(text) && onOpenRoutines) {
      return (
        <button
          type="button"
          className={"sys-note" + (flash ? " flash" : "")}
          data-msg-id={m.id}
          title={t("thread.routineOpen")}
          onClick={() => onOpenRoutines()}
        >
          {text}
        </button>
      );
    }
    const skill = skillNoteName(text);
    if (skill && onOpenSkill) {
      return (
        <button
          type="button"
          className={"sys-note" + (flash ? " flash" : "")}
          data-msg-id={m.id}
          title={t("thread.skillOpen")}
          onClick={() => onOpenSkill(skill)}
        >
          {text}
        </button>
      );
    }
    return (
      <div className={"sys-note" + (flash ? " flash" : "")} data-msg-id={m.id}>
        {text}
      </div>
    );
  }
  const note = noteRef(m, agents);
  if (note) {
    return (
      <TransferNote
        kind={note.kind}
        progress={note.progress}
        otherId={note.otherId}
        message={{ ...m, text: displayText(m) }}
        agents={agents}
        onSelectAgent={onSelectAgent}
        onReply={onReply}
        onJump={onJump}
        peeking={peekFocus === m.id}
        onPeek={onPeek}
        flash={flash}
        showChip={showChip}
      />
    );
  }
  return (
    <div
      className={"sys" + (m.queued ? " queued" : "") + (flash ? " flash" : "")}
      data-msg-id={m.id}
    >
      <button
        type="button"
        className="sys-routine"
        title={t("thread.routineOpen")}
        onClick={() => onOpenRoutines?.()}
      >
        {t("thread.routineFrom", { from: m.from || "" })}
      </button>
      {m.queued ? <QueueWait /> : null}
    </div>
  );
}

function TransferNote({
  kind,
  progress = false,
  otherId,
  message: m,
  agents,
  onSelectAgent,
  onReply,
  onJump,
  peeking = false,
  onPeek,
  flash = false,
  showChip = true,
}: {
  kind: "sent" | "received" | "handoff";
  /** A handoff that is a progress report, not the result. */
  progress?: boolean;
  otherId: string;
  message: ChatMessage;
  agents: AgentInfo[];
  onSelectAgent?: (id: string) => void;
  onReply?: (target: ReplyTarget) => void;
  onJump?: (id: string) => void;
  peeking?: boolean;
  onPeek?: (peerId: string, focus?: string[]) => void;
  flash?: boolean;
  showChip?: boolean;
}) {
  const agent = agents.find((a) => a.id === otherId) ?? null;
  const t = useT();
  const labelOf = useBotLabel();
  const who = displayWho(otherId, agent, t, labelOf);
  const open =
    onSelectAgent && agent ? () => onSelectAgent(agent.id) : undefined;
  // Starts open when there is no chip of its own. A later note adds the chip
  // without resetting this, so the body the reader had open stays open.
  const [openBody, setOpenBody] = useState(!showChip);
  const label =
    kind === "sent"
      ? t("thread.sent")
      : kind === "handoff"
        ? t(progress ? "thread.progress" : "thread.handoff")
        : t("thread.received");
  const { replies, body } = splitReplies(m.text || "");
  // A bot, deleted or not, opens beside the thread; a room still unfolds here.
  const side =
    onPeek && !otherId.startsWith("#") ? () => onPeek(otherId, [m.id]) : null;
  // A search hit has to be readable without a click. A note with no chip of
  // its own is already open: the run header is that chip.
  const show = !showChip || (!side && openBody) || flash;
  const actions = (
    <MsgActions
      copy={body.trim()}
      ts={m.ts}
      onReply={
        onReply && body.trim()
          ? () => onReply(makeReply({ ...m, from: otherId }, agents, t))
          : undefined
      }
    />
  );
  return (
    <div
      className={"xfer" + (m.queued ? " queued" : "") + (flash ? " flash" : "")}
      data-msg-id={m.id}
      data-reply-from={otherId}
      data-reply-who={who}
    >
      {showChip ? (
        <div className="xfer-chip">
          {m.text ? (
            <button
              type="button"
              className={"xfer-label is-toggle" + (peeking ? " is-peeking" : "")}
              aria-expanded={side ? peeking : show}
              onClick={side ?? (() => setOpenBody(!openBody))}
            >
              <ChevronDown className="note-caret" size={12} />
              {label}
            </button>
          ) : (
            <span className="xfer-label">{label}</span>
          )}
          <WhoButton
            agent={agent ?? subagentFace(otherId, t)}
            who={who}
            fallbackId={otherId}
            onClick={open}
            noTrack
          />
          {actions}
        </div>
      ) : (
        actions
      )}
      {show ? (
        <>
          <ReplyQuotes replies={replies} agents={agents} whoOf={quoteWho} onJump={onJump} alone />
          {body ? (
            <XferBody
              text={body}
              agents={agents}
              onMention={onSelectAgent}
              baseDir={workDir(agent)}
            />
          ) : null}
          {side ? (
            <button type="button" className="xfer-peek" onClick={side}>
              {t("thread.viewFull")}
            </button>
          ) : null}
        </>
      ) : null}
      {m.queued ? <QueueWait /> : null}
    </div>
  );
}

function XferBody({
  text,
  agents,
  onMention,
  baseDir,
}: {
  text: string;
  agents: AgentInfo[];
  onMention?: (id: string) => void;
  baseDir?: string;
}) {
  return (
    <div className="xfer-body">
      <MdBody
        className="xfer-text md"
        text={text}
        agents={agents}
        onMention={onMention}
        baseDir={baseDir}
      />
    </div>
  );
}

/** Keep the dots bubble mounted long enough for its height to close. */
function useDotsLeave(caret: boolean): {
  show: boolean;
  leaving: boolean;
  finish: () => void;
} {
  const track = useRef({ caret: false, leave: false });
  const [, bump] = useState(0);
  if (caret) {
    track.current = { caret: true, leave: false };
  } else if (track.current.caret) {
    const reduce = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    track.current = { caret: false, leave: !reduce };
  }
  const finish = () => {
    if (!track.current.leave) return;
    track.current = { caret: false, leave: false };
    bump((n) => n + 1);
  };
  useEffect(() => {
    if (caret || !track.current.leave) return;
    const t = window.setTimeout(finish, ARRIVE_MS + 40);
    return () => window.clearTimeout(t);
  }, [caret]);
  return {
    show: caret || track.current.leave,
    leaving: track.current.leave && !caret,
    finish,
  };
}

/**
 * A name line's words. On a phone the bot's face column is gone, so a small
 * face goes before the name instead.
 */
export function WhoLine({ agent, who }: { agent: AgentInfo | null; who: string }) {
  if (!agent) return <>{who}</>;
  return (
    <>
      <Avatar
        as="span"
        className="who-face"
        id={agent.id}
        name={agent.name || agent.id}
        src={agent.avatar}
        shape={agent.avatar_shape}
        color={agent.avatar_color}
        noTrack
      />
      <span className="who-line">{who}</span>
    </>
  );
}

function IncomingView({
  message: m,
  agent,
  who,
  agents,
  caret = false,
  openName = true,
  showFace = true,
  showName = true,
  cont = false,
  lookAtCaret = false,
  onSelectAgent,
  onApprove,
  onAnswerChoice,
  onUndoAnswer,
  onSendHeldNow,
  onSnooze,
  onHandOff,
  answerWaiting = false,
  onReply,
  onJump,
  flash = false,
}: {
  message: ChatMessage;
  agent: AgentInfo | null;
  who: string;
  agents: AgentInfo[];
  caret?: boolean;
  openName?: boolean;
  /** The bot's face. A 1:1 room draws it on the latest line only. */
  showFace?: boolean;
  /** The name beside a message. A 1:1 room leaves it off. */
  showName?: boolean;
  /** Follows a line from the same bot: a phone shows its name line once, on the first. */
  cont?: boolean;
  lookAtCaret?: boolean;
  onSelectAgent?: (id: string) => void;
  onApprove?: (allow: boolean, always?: boolean) => void;
  onAnswerChoice?: (
    answers: string[][],
    values: string[][],
    others: string[],
    closed: boolean,
    attachments?: AnswerAttach[][],
    note?: string,
    spawn?: SpawnPick[],
  ) => void | Promise<void>;
  onUndoAnswer?: () => void | Promise<void>;
  onSendHeldNow?: () => void | Promise<void>;
  onSnooze?: (until: number | null, when: string) => void | Promise<void>;
  onHandOff?: (to: string, note: string) => void | Promise<void>;
  answerWaiting?: boolean;
  onReply?: (target: ReplyTarget) => void;
  onJump?: (id: string) => void;
  flash?: boolean;
}) {
  const color = agent
    ? botTint(resolveFace(agent.id, agent.avatar_shape, agent.avatar_color).color)
    : undefined;
  const open =
    openName && onSelectAgent && agent
      ? () => onSelectAgent(agent.id)
      : undefined;
  const t = useT();
  const phone = useMobile();
  const queued = !!m.queued;
  const pendingAsk = m.approval === "pending";
  const { replies, body } = splitReplies(m.text || "");
  const defs = useMemo(() => messageDefinitions(body), [body]);
  // The wait dots get a bubble of their own under the text, not a tail on it.
  // Closing that bubble keeps it mounted for the shrink, so the thread does
  // not jump when the turn ends.
  const dots = useDotsLeave(caret);
  const raw = dots.show ? [...splitBubbles(body), ""] : splitBubbles(body);
  // While its CLI folds the conversation, the wait dots say so.
  const compacting = caret && !!agent?.compacting;
  const parts = raw.filter((part) => !isMediaBlock(part));
  const runs = bubbleRuns(raw);
  // Which picture group's thumb was pressed; null is the words'.
  const [rateSpot, setRateSpot] = useState<number | null>(null);
  // The quote opens the first balloon, so it reads as part of this answer.
  // When a picture opens the reply, the quote stands above it.
  const quoteInside = !!replies.length && parts.length > 0 && !isMediaBlock(raw[0]) && !pendingAsk;
  // 👍 👎 go on a finished bot reply, on its last balloon with words.
  let rateAt = -1;
  const rateable = m.role === "assistant" && !!agent && !caret && !queued && !m.choice;
  if (rateable) {
    for (let i = parts.length - 1; i >= 0; i--) {
      if (parts[i].trim()) {
        rateAt = i;
        break;
      }
    }
  }
  // The mark and its question show once: beside the thumb pressed, else on
  // the words, else on the last pictures.
  const markRun = !rateable
    ? undefined
    : (runs.find((run) => run.media && run.at === rateSpot) ??
      (rateAt < 0 ? runs.filter((run) => run.media).pop() : undefined));
  // Where a question went is a line of the chat, like "대화했어요", not a part
  // of the balloon it came with: it stands outside the row, on the chat's axis.
  const routed = m.choice?.routed ? m.choice : null;
  const line = routed ? <RoutedLine card={routed} agents={agents} /> : null;
  if (routed && !dots.show && isRouteOnly(m)) return <div className="route-row" data-msg-id={m.id}>{line}</div>;
  const row = (
    <div
      className={
        "row them incoming" +
        (queued ? " queued" : "") +
        (flash ? " flash" : "") +
        (showFace && !showName ? " face-end" : "") +
        (cont ? " cont" : "") +
        // A phone keeps a face only where the bot is working now.
        (showFace && dots.show ? " face-now" : "")
      }
      data-msg-id={m.id}
      data-reply-from={m.from || ""}
      data-reply-who={who}
    >
      {agent && showFace ? (
        <Avatar
          as={open ? "button" : "div"}
          className="msg-avatar"
          id={agent.id}
          name={agent.name || agent.id}
          src={agent.avatar}
          shape={agent.avatar_shape}
          color={agent.avatar_color}
          status={agent.status}
          title={who}
          onClick={open}
          lookAtCaret={lookAtCaret}
        />
      ) : agent ? (
        <div className="msg-avatar" aria-hidden="true" />
      ) : null}
      <div className="channel-msg">
        {!showName ? null : open ? (
          <button
            type="button"
            className="channel-who"
            style={color ? { color } : undefined}
            onClick={open}
          >
            <WhoLine agent={phone ? agent : null} who={who} />
          </button>
        ) : (
          <div
            className="channel-who"
            style={color ? { color } : undefined}
          >
            <WhoLine agent={phone ? agent : null} who={who} />
          </div>
        )}
        {!quoteInside ? (
          <ReplyQuotes replies={replies} agents={agents} whoOf={quoteWho} onJump={onJump} alone marksAgent={agent?.id} />
        ) : null}
        {runs.map((run) =>
          run.media ? (
            <MediaRow
              key={m.id + "-media-" + run.at}
              id={m.id}
              ts={m.ts}
              parts={run.parts}
              defs={defs}
              baseDir={workDir(agent)}
              onReply={onReply}
              rate={
                rateable && agent ? (
                  <RateButtons agent={agent.id} id={m.id} text={body} onPress={() => setRateSpot(run.at)} />
                ) : undefined
              }
              mark={
                markRun === run && agent ? (
                  <>
                    <RateMark agent={agent.id} id={m.id} text={body} />
                    <ReasonAsk agent={agent.id} id={m.id} />
                  </>
                ) : null
              }
            >
              {run.parts.map((part, j) => (
                <MdBody
                  key={m.id + "-media-" + (run.at + j)}
                  className="md"
                  text={part}
                  defs={defs}
                  agents={agents}
                  onMention={onSelectAgent}
                  baseDir={workDir(agent)}
                  albumKey={mediaKey(m.id, run.at + j)}
                  marksAgent={agent?.id}
                />
              ))}
            </MediaRow>
          ) : pendingAsk ? null : (
            <div className="bubble-stack" key={m.id + "-words-" + run.at}>
          {run.parts.map((part, j) => {
            // `i` counts words across the reply; the corners go by this stack.
            const i = run.at + j;
            const last = i === parts.length - 1;
            const stack =
              run.parts.length > 1
                ? j === 0
                  ? " stack-first"
                  : j === run.parts.length - 1
                    ? " stack-last"
                    : " stack-mid"
                : "";
            const closing = dots.leaving && last;
            const copy = part.trim();
            // The wait dots' own balloon, the one a compact puts words in.
            const folding = compacting && last && dots.show && !copy;
            const bubble = (
              <MdBody
                className={
                  "bubble md incoming" +
                  stack +
                  ((caret || closing) && last ? " streaming" : "") +
                  (folding ? " compacting" : "") +
                  (queued ? " queued" : "")
                }
                text={folding ? t("thread.compacting") : part}
                defs={defs}
                agents={agents}
                onMention={onSelectAgent}
                baseDir={workDir(agent)}
                albumKey={partKey(m.id, i)}
                marksAgent={agent?.id}
                lead={
                  quoteInside && i === 0 ? (
                    <ReplyQuotes replies={replies} agents={agents} whoOf={quoteWho} onJump={onJump} marksAgent={agent?.id} />
                  ) : undefined
                }
              />
            );
            return (
              <div
                key={m.id + "-" + i}
                className={
                  "bubble-row" +
                  (copy ? " has-actions" : "") +
                  (closing ? " dots-leave" : "")
                }
                onAnimationEnd={
                  closing
                    ? (e) => {
                        if (
                          e.animationName !== "dots-leave" ||
                          e.target !== e.currentTarget
                        ) {
                          return;
                        }
                        dots.finish();
                      }
                    : undefined
                }
              >
                {closing ? <div className="dots-clip">{bubble}</div> : bubble}
                {i === 0 && copy ? <BookmarkMark id={m.id} /> : null}
                {copy ? (
                  <MsgActions
                    id={m.id}
                    copy={copy}
                    ts={m.ts}
                    onReply={
                      onReply
                        ? () => onReply(makeReply({ ...m, text: copy }, agents, t))
                        : undefined
                    }
                    rate={
                      i === rateAt && agent ? (
                        <RateButtons agent={agent.id} id={m.id} text={body} onPress={() => setRateSpot(null)} />
                      ) : undefined
                    }
                  />
                ) : null}
                {i === rateAt && !markRun && agent ? (
                  <>
                    <RateMark agent={agent.id} id={m.id} text={body} />
                    <ReasonAsk agent={agent.id} id={m.id} />
                  </>
                ) : null}
              </div>
            );
          })}
            </div>
          ),
        )}
        {queued ? <QueueWait /> : null}
        <ForwardedTo id={m.id} />
        {(m.choice && !routed) || m.secret || m.approval ? (
          <CardRow id={m.id} time={<MsgTime ts={m.ts} />}>
          {m.choice && !routed ? (
            <ChoiceCard
              key={m.choice.id}
              card={m.choice}
              agents={agents}
              asker={agent?.id ?? null}
              onAnswer={onAnswerChoice}
              onUndo={onUndoAnswer}
              onSendNow={onSendHeldNow}
              onSnooze={onSnooze}
              onHandOff={onHandOff}
              answerWaiting={answerWaiting}
              onOpenAgent={onSelectAgent}
              foldable
            />
          ) : null}
          {m.secret ? (
            <SecretCard
              key={m.secret.id}
              card={m.secret}
              agentId={m.from}
              messageId={m.id}
              asker={agent?.name ?? m.from}
            />
          ) : null}
          <ApprovalCard
            state={m.approval}
            detail={pendingAsk ? body.trim() : ""}
            onApprove={onApprove}
          />
          </CardRow>
        ) : null}
      </div>
    </div>
  );
  return (
    <>
      {row}
      {line ? <div className="route-row">{line}</div> : null}
    </>
  );
}

/** A message that holds only where its question went: no balloon, so no face. */
function isRouteOnly(m: ChatMessage): boolean {
  return !!m.choice?.routed && !stripCrewMarkers(m.text || "").trim() && !m.secret && !m.approval && !m.queued;
}

/** What a balloon draws of its bot: not the preview or time that change while it works. */
function sameSpeaker(a: AgentInfo | null, b: AgentInfo | null): boolean {
  if (!a || !b) return a === b;
  return (
    sameMentionAgents([a], [b]) &&
    a.status === b.status &&
    a.work_dir === b.work_dir &&
    a.cwd === b.cwd &&
    !!a.compacting === !!b.compacting
  );
}

const Incoming = memoHandlers(IncomingView, {
  message: sameFields,
  agent: sameSpeaker,
  // A question card lists the bots it can be handed to, with their state.
  agents: (a, b, props) => (props.message.choice ? a === b : sameMentionAgents(a, b)),
});

function NoteGroup({
  items,
  agents,
  selectedKind,
  onSelectAgent,
  onReply,
  onJump,
  peekFocus = null,
  onPeek,
  highlightId = null,
  live,
  livePeer,
  self = null,
}: {
  items: ChatMessage[];
  /** Set while this bot works on what `livePeer` asked: the newest line it said, or "". */
  live?: string;
  livePeer?: string;
  /** The bot doing that work, whose face the wait balloon sits beside. */
  self?: AgentInfo | null;
  agents: AgentInfo[];
  selectedKind: Kind;
  onSelectAgent?: (id: string) => void;
  onReply?: (target: ReplyTarget) => void;
  onJump?: (id: string) => void;
  peekFocus?: string | null;
  onPeek?: (peerId: string, focus?: string[]) => void;
  highlightId?: string | null;
}) {
  const t = useT();
  const labelOf = useBotLabel();
  const { locale } = useLocale();
  const [open, setOpen] = useState(false);
  const [unfolded, setUnfolded] = useState(false);
  const mobile = useMobile();
  const hit = items.some((m) => m.id === highlightId);
  const groups = notePeers(items, agents);
  const queued = items.some((m) => m.queued);
  // A room has no side chat, so its chip still opens the notes in the thread.
  const foldsHere = groups.some((g) => !onPeek || g.peerId.startsWith("#"));
  // A search hit inside a folded run has to be on screen to be highlighted.
  const show = (foldsHere && open) || hit;
  if (groups.length === 0) return null;

  // The row reads as one sentence with a chip per bot in it: "[설계자] [개발자]와
  // 대화했어요", "Talked with [설계자] and [개발자]". The chips stand apart by
  // space, so no comma sits between them. Each chip opens that bot's side
  // chat; going to the bot itself is the sidebar's job. How many messages a
  // chip holds is in its tooltip. Four bots or more fold to the first two (one
  // on a phone) and "외 N명", which unfolds the rest; a chip whose side chat
  // is open never hides.
  const [lead, tail] = t("thread.talkedWith").split("{names}").map((s) => s.trimEnd());
  const keep = mobile ? 1 : 2;
  const folded =
    groups.length >= 4 &&
    !unfolded &&
    !groups.slice(keep).some((g) => g.msgs[0].id === peekFocus);
  const shown = folded ? groups.slice(0, keep) : groups;
  const hidden = groups.length - shown.length;
  const moreLabel = t("thread.talkedOthersCount", { n: hidden });
  const moreTail = (locale === "ko" ? koAnd(moreLabel) : "") + tail;
  function chip({ peerId, msgs }: NotePeer, index: number) {
    const agent = agents.find((a) => a.id === peerId) ?? null;
    const side =
      onPeek && !peerId.startsWith("#")
        ? () => onPeek(peerId, msgs.map((m) => m.id))
        : null;
    const peeking = peekFocus === msgs[0].id;
    const who = displayWho(peerId, agent, t, labelOf);
    const count = t("thread.noteRun", { n: msgs.length });
    const last = !folded && index === shown.length - 1;
    // English says "and" before the last name; Korean ends on its particle.
    const before = index === 0 ? lead : last && locale === "en" ? t("thread.talkedAnd") : "";
    const after = last ? (locale === "ko" ? koAnd(who) : "") + tail : "";
    return (
      <span key={peerId} className="note-run-item">
        {before ? <span className="note-run-word is-before">{before}</span> : null}
        <button
          type="button"
          className={"note-run-head" + (peeking ? " is-peeking" : "")}
          aria-expanded={side ? peeking : show}
          aria-label={who + ", " + count}
          title={who + " · " + count}
          onClick={side ?? (() => setOpen((v) => !v))}
        >
          <WhoLabel
            agent={agent ?? subagentFace(peerId, t)}
            who={who}
            fallbackId={peerId}
          />
        </button>
        {after ? <span className="note-run-word">{after}</span> : null}
      </span>
    );
  }
  const more = folded ? (
    <span key="more" className="note-run-item">
      <span className="note-run-word is-before">{t("thread.talkedOthers")}</span>
      <button
        type="button"
        className="note-run-head is-more"
        aria-label={t("thread.talkedOthersShow", { n: hidden })}
        title={t("thread.talkedOthersShow", { n: hidden })}
        onClick={() => setUnfolded(true)}
      >
        {moreLabel}
      </button>
      {moreTail ? <span className="note-run-word">{moreTail}</span> : null}
    </span>
  ) : null;

  const liveGroup = livePeer
    ? groups.find((g) => g.peerId === livePeer)
    : undefined;
  const liveSide =
    liveGroup && onPeek && !liveGroup.peerId.startsWith("#")
      ? () => onPeek(liveGroup.peerId, liveGroup.msgs.map((m) => m.id))
      : null;
  const liveAgent = liveGroup
    ? (agents.find((a) => a.id === liveGroup.peerId) ?? null)
    : null;
  const liveWho = liveGroup ? displayWho(liveGroup.peerId, liveAgent, t, labelOf) : "";
  // The list and the first chip stay mounted when a second bot joins, so focus
  // and an open note survive it. A room has no side chat, so its chip unfolds
  // the whole run here.
  // While the bot works on it, its wait balloon says whose request it is, in
  // grey with the wait dots after the words, and opens the exchange.
  const asking =
    live !== undefined && liveGroup ? (
      <div className="row them incoming asked-row">
        {self ? (
          <Avatar
            className="msg-avatar"
            id={self.id}
            name={self.name || self.id}
            src={self.avatar}
            shape={self.avatar_shape}
            color={self.avatar_color}
            status={self.status}
            title={self.name || self.id}
          />
        ) : null}
        <div className="channel-msg">
          <button
            type="button"
            className="bubble incoming asked"
            onClick={liveSide ?? undefined}
            disabled={!liveSide}
            title={live || undefined}
          >
            <AskedWorkWords peerId={liveGroup.peerId} who={liveWho} agent={liveAgent} />
          </button>
        </div>
      </div>
    ) : null;
  return (
    <>
    <div className={"note-run" + (queued ? " queued" : "")}>
      <div className="note-run-list">
        {shown.map(chip)}
        {more}
      </div>
      {!show && queued ? <QueueWait /> : null}
      {show
        ? items.map((m) =>
            m.role === "assistant" ? (
              <Bubble
                key={m.id}
                message={m}
                agents={agents}
                selected={null}
                selectedKind={selectedKind}
                currentAgent={null}
                onSelectAgent={onSelectAgent}
                onReply={onReply}
                onJump={onJump}
                flash={highlightId === m.id}
              />
            ) : (
              <SystemOrIncoming
                key={m.id}
                message={m}
                agents={agents}
                selectedKind={selectedKind}
                onSelectAgent={onSelectAgent}
                onReply={onReply}
                onJump={onJump}
                peekFocus={peekFocus}
                onPeek={onPeek}
                flash={highlightId === m.id}
                showChip={items.length > 1}
              />
            ),
          )
        : null}
    </div>
    {asking}
    </>
  );
}

/**
 * "{who}의 요청으로 작업하고 있어요" / "Working on {who}'s request".
 * The name is a mention chip when that bot is still on the roster, and the
 * same words as today when it is not. The chip is not a button: the balloon
 * already is, and a button cannot hold one. The particle stays on the name,
 * and the wait dots stay on the last word.
 */
function AskedWorkWords({
  peerId,
  who,
  agent,
}: {
  peerId: string;
  who: string;
  agent: AgentInfo | null;
}) {
  const t = useT();
  const [before, after = ""] = t("thread.askedWork", { who: "\u0000" }).split("\u0000");
  const space = after.search(/\s/);
  const glue = space < 0 ? after : after.slice(0, space);
  const rest = space < 0 ? "" : after.slice(space);
  const name = (
    <span className="asked-who">
      <BotChipsLine
        text={"\u0000" + peerId + "\u0000"}
        bots={{ [peerId]: agent ?? undefined }}
        names={{ [peerId]: who }}
      />
      {glue}
    </span>
  );
  if (!rest.trim()) {
    return (
      <>
        {before}
        <span className="asked-end">
          {name}
          <span className="wait-dots" aria-hidden="true" />
        </span>
      </>
    );
  }
  return (
    <>
      {before}
      {name}
      <WaitWords text={rest} />
    </>
  );
}

/** Words with the wait dots after them, the dots on the last word's line. */
function WaitWords({ text }: { text: string }) {
  const cut = text.lastIndexOf(" ") + 1;
  return (
    <>
      {text.slice(0, cut)}
      <span className="asked-end">
        {text.slice(cut)}
        <span className="wait-dots" aria-hidden="true" />
      </span>
    </>
  );
}

function ToolGroup({
  items,
  highlightId = null,
}: {
  items: ChatMessage[];
  highlightId?: string | null;
}) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const hit = items.some((m) => m.id === highlightId);
  // A search hit inside a folded run has to be on screen to be highlighted.
  const show = open || hit;
  const { names, more } = toolNames(items);
  return (
    <div className="tool-run">
      <button
        type="button"
        className="tool-run-head"
        aria-expanded={show}
        onClick={() => setOpen(!open)}
      >
        <ChevronDown className="note-caret" size={12} />
        {t("thread.toolUsed", { n: items.length })}
        <span aria-hidden="true">·</span>
        <span className="tool-run-names">
          {names.join(" · ")}
          {more ? ` +${more}` : ""}
        </span>
      </button>
      {show ? (
        <div className="tool-run-list">
          {items.map((m) => (
            <ToolRow key={m.id} message={m} flash={highlightId === m.id} />
          ))}
        </div>
      ) : null}
    </div>
  );
}

function ToolRow({
  message,
  flash = false,
}: {
  message: ChatMessage;
  flash?: boolean;
}) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const name = message.from || "tool";
  const detail = displayText(message).trim();
  const args = toolArgs(detail);
  const summary = toolSummary(detail);
  return (
    <div
      className={"tool-row" + (flash ? " flash" : "")}
      data-msg-id={message.id}
    >
      <button
        type="button"
        className="tool-row-head"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
      >
        <ChevronDown className="note-caret" size={12} />
        <span className="tool-row-name">{name}</span>
        <span className="tool-row-summary">{open ? "" : summary}</span>
      </button>
      {open ? (
        <dl className="tool-args">
          {args.length ? (
            args.map((a, i) => (
              <div className="tool-arg" key={a.key || i}>
                {a.key ? <dt>{a.key}</dt> : null}
                <dd>{a.value}</dd>
              </div>
            ))
          ) : (
            <div className="tool-arg">
              <dd className="is-empty">{t("thread.toolEmpty")}</dd>
            </div>
          )}
        </dl>
      ) : null}
    </div>
  );
}

function ApprovalCard({
  state,
  who,
  detail,
  onApprove,
}: {
  state?: ChatMessage["approval"];
  who?: string;
  detail?: string;
  onApprove?: (allow: boolean, always?: boolean) => void;
}) {
  const t = useT();
  if (!state) return null;
  if (state === "allowed") {
    return <div className="approval-status">{t("thread.allowed")}</div>;
  }
  if (state === "denied") {
    return <div className="approval-status is-denied">{t("thread.denied")}</div>;
  }
  if (!onApprove) return null;
  const work = (detail || "").trim();
  return (
    <div className="approval-card">
      <div className="approval-kicker">
        {who ? t("thread.approveAskWho", { who }) : t("thread.approveAsk")}
      </div>
      {work ? <div className="approval-detail">{work}</div> : null}
      <div className="approval-actions">
        <button type="button" className="approval-allow" onClick={() => onApprove(true, false)}>
          {t("thread.allowOnce")}
        </button>
        <button type="button" className="approval-deny" onClick={() => onApprove(false, false)}>
          {t("thread.deny")}
        </button>
      </div>
    </div>
  );
}

/** Card edges shown behind the question in front. */
const STACK_BEHIND = 2;
/** Trackpad travel for one turn, and the rest before the next one. */
const SWIPE_FAR = 60;
const SWIPE_REST_MS = 550;

// A typed answer: Enter moves on like the other boxes, Shift+Enter breaks
// the line, and the box grows with what is written.


/**
 * After a question's or a field's label: "(선택)" where it may stay empty,
 * and a red * where it may not, only on a card that has both.
 */
function RequiredMark({ optional, mixed }: { optional: boolean; mixed: boolean }) {
  const t = useT();
  if (optional) return <span className="choice-opt">{t("thread.choiceOptional")}</span>;
  if (!mixed) return null;
  return (
    <span className="choice-req" title={t("thread.choiceRequired")}>
      <span aria-hidden="true">*</span>
      <span className="sr-only">{t("thread.choiceRequired")}</span>
    </span>
  );
}

/** The asker's recommendation on an option: a small amber pill after its label. */
function RecommendedPill({ alone = false }: { alone?: boolean }) {
  const t = useT();
  // The gap is a space, not a margin: a pill that wraps to its own line then
  // starts at the label's left edge, in line with the words above it.
  return (
    <>
      {alone ? null : " "}
      <span className={"choice-rec" + (alone ? " is-alone" : "")}>{t("thread.choiceRecommended")}</span>
    </>
  );
}

/**
 * A question's hint. On a phone it shows two lines and 더 보기 opens the rest
 * (the clamp is the stylesheet's; a short hint shows no button).
 */
function ClampedHint({ text }: { text: string }) {
  const t = useT();
  const box = useRef<HTMLDivElement>(null);
  const [more, setMore] = useState(false);
  const [long, setLong] = useState(false);
  useLayoutEffect(() => {
    const el = box.current;
    if (!el || more) return;
    // The first paragraph cut by the clamp, or more paragraphs behind it.
    const first = el.querySelector<HTMLElement>(".choice-hint.md > :first-child");
    setLong(!!first && (first.scrollHeight > first.clientHeight + 1 || !!first.nextElementSibling));
  }, [text, more]);
  return (
    <div className={"choice-hint-wrap" + (more ? " is-open" : "")}>
      <div ref={box} className="choice-hint-clamp">
        <MdBody className="choice-hint md" text={text} agents={NO_AGENTS} />
      </div>
      {long || more ? (
        <button type="button" className="choice-hint-more" aria-expanded={more} onClick={() => setMore((v) => !v)}>
          {t(more ? "thread.choiceHintLess" : "thread.choiceHintMore")}
        </button>
      ) : null}
    </div>
  );
}

/** A sent answer the daemon holds: a ring that empties, and 수정 (it takes the answer back). */
function AnswerHold({
  until,
  total = 10_000,
  onUndo,
  onSendNow,
  takeFocus = false,
}: {
  until: number;
  /** The whole wait, which the ring empties over. */
  total?: number;
  onUndo?: () => void | Promise<void>;
  onSendNow?: () => void | Promise<void>;
  /** The answer went by keys: they move to 바로 보내기, so Enter again sends it now. */
  takeFocus?: boolean;
}) {
  const t = useT();
  const left = () => Math.max(0, until - Date.now());
  const [ms, setMs] = useState(left);
  const [busy, setBusy] = useState(false);
  const nowRef = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (takeFocus) nowRef.current?.focus({ preventScroll: true });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const run = (fn: () => void | Promise<void>) => {
    setBusy(true);
    // Stay off until the card leaves this hold. A failure that leaves the
    // hold up turns the button back on, so it can be tried again.
    try {
      void Promise.resolve(fn()).catch(() => setBusy(false));
    } catch {
      setBusy(false);
    }
  };
  // Counts the times the window came back. The ring's clock can stop while the
  // page is hidden or the machine sleeps; the wait's does not.
  const [back, setBack] = useState(0);
  useEffect(() => {
    let timer = 0;
    const tick = () => {
      window.clearTimeout(timer);
      const now = left();
      setMs(now);
      // Again when the number on screen next changes.
      if (now > 0) timer = window.setTimeout(tick, now % 1000 || 1000);
    };
    const resync = () => {
      if (document.hidden) return;
      tick();
      setBack((n) => n + 1);
    };
    tick();
    window.addEventListener("focus", resync);
    document.addEventListener("visibilitychange", resync);
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener("focus", resync);
      document.removeEventListener("visibilitychange", resync);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [until]);
  // Where the ring starts, read once for each ring: a running animation given a
  // new delay would count the time already gone twice.
  const ring = useMemo(
    () => ({ animationDuration: `${total}ms`, animationDelay: `${Math.min(0, left() - total)}ms` }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [until, total, back],
  );
  const secs = Math.ceil(ms / 1000);
  return (
    <div className="choice-status">
      <span key={`${until}-${back}`} className="choice-hold-ring" style={ring} aria-hidden="true" />
      <span className="choice-status-text">{t("thread.answerHeld", { n: secs })}</span>
      {onUndo ? (
        <button
          type="button"
          className="choice-status-btn is-plain"
          disabled={busy || ms <= 0}
          onClick={() => run(onUndo)}
        >
          {t("thread.answerUndo")}
        </button>
      ) : null}
      {onSendNow ? (
        <button
          type="button"
          ref={nowRef}
          className="choice-status-btn is-primary"
          disabled={busy || ms <= 0}
          onClick={() => run(onSendNow)}
        >
          {t("thread.answerSendNow")}
        </button>
      ) : null}
    </div>
  );
}

/**
 * A sentence with bots in it, each drawn as its mention chip (face and name)
 * that opens the bot's chat. `text` marks each bot as \u0000key\u0000.
 */
function BotChipsLine({
  text,
  bots,
  names,
  onOpen,
}: {
  text: string;
  bots: Record<string, AgentInfo | undefined>;
  names: Record<string, string>;
  onOpen?: (id: string) => void;
}) {
  return (
    <>
      {text.split("\u0000").map((part, i) => {
        if (i % 2 === 0) return part ? <span key={i}>{part}</span> : null;
        const bot = bots[part];
        return bot ? <MentionChip key={i} agent={bot} onClick={onOpen} /> : <span key={i}>{names[part] || ""}</span>;
      })}
    </>
  );
}

// Which answered cards the user unfolded or folded again, by card id. Memory
// only: after a restart every answered card starts folded.
const foldedCards = new Map<string, boolean>();

/**
 * The line under a folded card while its answer waits: outside the fold, so
 * it and its button can be read and pressed. It slides shut once the answer
 * goes, keeping what it said until it is gone.
 */
function FoldTail({ show, children }: { show: boolean; children: ReactNode }) {
  const said = useRef(children);
  if (show) said.current = children;
  const [step, setStep] = useState<"on" | "leaving" | "gone">(show ? "on" : "gone");
  useEffect(() => {
    if (show) return setStep("on");
    // From the next frame: the chat draws the sent answer's line in this one,
    // and a slide begun with it would be half over when it is first seen.
    let done = 0;
    const next = window.requestAnimationFrame(() => {
      setStep((was) => (was === "gone" ? was : "leaving"));
      done = window.setTimeout(() => setStep("gone"), 240);
    });
    return () => {
      window.cancelAnimationFrame(next);
      window.clearTimeout(done);
    };
  }, [show]);
  if (step === "gone" && !show) return null;
  return (
    <div className={"choice-fold-tail" + (!show && step === "leaving" ? " is-leaving" : "")} inert={show ? undefined : true}>
      <div>{said.current}</div>
    </div>
  );
}

/**
 * A question card. Crew's own "which account" card is drawn as an account
 * picker; every other card as questions and options.
 */
export function ChoiceCard(props: Parameters<typeof QuestionCard>[0]) {
  const { card } = props;
  // Asked for another bot's work and sent to it: a line here, not a card.
  if (card.routed) return <RoutedLine card={card} agents={props.agents} />;
  // The user's copy of a teammate's question: whose it is, and the answer goes to it.
  if (card.for_bot) {
    return (
      <div className="route-copy">
        <RouteTag card={card} agents={props.agents} />
        <QuestionCard {...props} asker={card.for_bot.bot} />
      </div>
    );
  }
  if (card.account && card.questions?.[0]) {
    return (
      <AccountCard
        card={card}
        account={card.account}
        agents={props.agents}
        asker={props.asker}
        onAnswer={props.onAnswer}
        onUndo={props.onUndo}
      />
    );
  }
  if (isSpawnCard(card)) {
    return (
      <SpawnCard
        card={card}
        agents={props.agents}
        asker={props.asker}
        onAnswer={props.onAnswer}
        onOpenAgent={props.onOpenAgent}
      />
    );
  }
  return <QuestionCard {...props} />;
}

function QuestionCard({
  card,
  agents,
  asker,
  onAnswer,
  onUndo,
  onSendNow,
  onSnooze,
  onHandOff,
  answerWaiting = false,
  onOpenAgent,
  showAllOptions = false,
  foldable = false,
}: {
  card: ChoiceCardData;
  agents: AgentInfo[];
  /** The bot that asked. Its answer can name any other bot. */
  asker: string | null;
  onAnswer?: (
    answers: string[][],
    values: string[][],
    others: string[],
    closed: boolean,
    attachments?: AnswerAttach[][],
    /** With `closed`: words the user left for the bot. */
    note?: string,
    spawn?: SpawnPick[],
  ) => void | Promise<void>;
  /** Takes back an answer the daemon still holds. */
  onUndo?: () => void | Promise<void>;
  /** Sends an answer the daemon still holds, now. */
  onSendNow?: () => void | Promise<void>;
  /** Puts the card off until a time (`when` in words), or back now with null. */
  onSnooze?: (until: number | null, when: string) => void | Promise<void>;
  /** Hands the card to the bot `to`, with a note; an empty `to` takes it back. */
  onHandOff?: (to: string, note: string) => void | Promise<void>;
  /** The answer went as a message that still waits in the bot's line. */
  answerWaiting?: boolean;
  /** Opens a bot's chat, from its chip on the card. */
  onOpenAgent?: (id: string) => void;
  /**
   * Answered, show every option with the picked ones marked (the answer
   * line's modal). In the chat an answered card keeps only what was picked.
   */
  showAllOptions?: boolean;
  /** In the chat: once answered and on its way, the card folds to one line. */
  foldable?: boolean;
}) {
  const t = useT();
  const enterSends = useAnswerEnter(card.answer_row);
  const { locale } = useLocale();
  const labelGroups = useLabelGroups();
  const gone = useGoneNames();
  const named = useMemo(() => withGoneNames(agents, gone), [agents, gone]);
  const questions = card.questions || [];
  const pending = card.state === "pending";
  const hasFields = questions.some((q) => (q.fields || []).length > 0);
  const cardTitle = (card.title || "").trim();
  // A closed card says so on its last line: who closed it, and the words
  // they left or the reason the bot gave.
  const closedSaid = t(
    card.closed_by_bot
      ? "thread.choiceClosedByBot"
      : card.closed_by_user
        ? "thread.choiceClosedByUser"
        : "thread.choiceClosedLine",
  );
  // A period already parts the line from what follows.
  const closedSep = closedSaid.endsWith(".") ? " " : " · ";
  const closedLine =
    card.state === "closed" ? (
      <p className="choice-closed-line">
        <span className="choice-closed-ico" aria-hidden="true">
          {card.closed_by_bot ? <Bot size={15} /> : <CircleX size={15} />}
        </span>
        <span className="choice-closed-text">
          <b>{closedSaid}</b>
          {card.closed_by_bot?.reason ? (
            <>{closedSep}{card.closed_by_bot.reason}</>
          ) : card.close_note ? (
            <>{closedSep}<span className="choice-closed-said">{card.close_note}</span></>
          ) : null}
        </span>
      </p>
    ) : null;
  const [askClose, setAskClose] = useState(() => cardIsClosing(card.id));
  // An answered card in the chat folds to one line once its answer is on its
  // way (not while held), also while it waits in the bot's line. Folded
  // by default; each card keeps its own choice while the app runs.
  const [folded, setFolded] = useState(() => foldedCards.get(card.id) ?? true);
  const cardAbout = (card.about || "").trim();
  // A card left half answered picks up where it was when the chat opens again.
  const [start] = useState(
    () => (pending && readChoiceDraft(card.id)) || blankDraft(questions),
  );
  const [picks, setPicks] = useState<string[][]>(start.picks);
  const [values, setValues] = useState<string[][]>(start.values);
  const [others, setOthers] = useState<string[]>(start.others);
  // A single pick's typed answer, kept but not chosen while an option is.
  const [othersOff, setOthersOff] = useState<boolean[]>(() => start.othersOff || questions.map(() => false));
  // What goes out: a kept-but-not-chosen typed answer stays home.
  const chosenOthers = others.map((v, i) => (othersOff[i] ? "" : v));
  // Kept with the draft, so leaving the chat and coming back keeps them.
  const [files, setFiles] = useState<AnswerFile[][]>(() => questions.map((_, i) => (start.files?.[i] as AnswerFile[]) || []));
  const [sent, setSent] = useState(false);
  // Changing an answer that still waits in the bot's line: the card opens
  // again with what was sent.
  const [editing, setEditing] = useState(false);
  const [cap, setCap] = useState<number | null>(null);
  // Undone, the card is open again.
  useEffect(() => {
    if (card.state === "pending") setSent(false);
  }, [card.state]);
  // The question whose badges just came on together, for the staggered pop.
  const [cascade, setCascade] = useState<number | null>(null);
  useEffect(() => {
    if (cascade === null) return;
    const done = window.setTimeout(() => setCascade(null), 600);
    return () => window.clearTimeout(done);
  }, [cascade]);
  const open = (pending || editing) && !sent;
  // Handed to another bot: its answer goes straight to the asker, so the
  // options rest until it answers, sends the card back, or the user takes it.
  const handed = pending && !editing && !sent && !!card.handed_to;
  // Several questions are a stack: one in front, the rest as card edges
  // behind it, and a summary of every answer last. The card holds the size
  // of its largest step, so nothing moves as it turns. Answered, the card
  // lists them all again.
  const stacked = open && questions.length > 1;
  // `step` is the question in front, by its place in the card; the summary
  // is one past the last.
  const [step, setStep] = useState(() => Math.min(start.step, questions.length));
  const [turn, setTurn] = useState<"next" | "prev" | null>(null);
  const onSummary = step === questions.length;
  const swipe = useRef({ swept: 0, until: 0 });
  // A follow-up (`when`) is asked only after an earlier pick that leads to
  // it, as the daemon reads the card: only the questions on that path are
  // stepped through, counted, summed up and sent.
  const livePicks = pending || editing ? picks : questions.map((q) => q.selected || []);
  const shown = shownQuestions(questions, livePicks);
  const path = pathOf(shown);
  const pathKey = path.join(",");
  // While an answer that leads on is still open, more may come.
  const more = open && mayGrow(questions, picks, chosenOthers);
  const pos = onSummary ? path.length : path.indexOf(step);
  const total = path.length + 1;
  const stepAt = (k: number) => (k >= path.length ? questions.length : path[k]);

  useEffect(() => {
    if (pending) keepChoiceDraft(card.id, questions, { picks, values, others, othersOff, files, step });
    else dropChoiceDraft(card.id);
  }, [card.id, pending, questions, picks, values, others, othersOff, files, step]);

  function go(next: number) {
    if (next === step || next < 0 || next > questions.length) return;
    if (next < questions.length && !shown[next]) return;
    setTurn(next > step ? "next" : "prev");
    setStep(next);
  }
  // One step on or back along the path.
  function move(by: number) {
    const k = pos + by;
    if (k < 0 || k > path.length) return;
    go(stepAt(k));
  }
  // A question in front that went off the path gives way to the one before it.
  useEffect(() => {
    if (onSummary || shown[step] !== false) return;
    setStep([...path].reverse().find((i) => i < step) ?? path[0] ?? 0);
  }, [pathKey, step]);
  // Dots of questions an answer just brought on pop in.
  const seenPath = useRef(path);
  const [fresh, setFresh] = useState<number[]>([]);
  useEffect(() => {
    const was = seenPath.current;
    seenPath.current = path;
    const added = path.filter((i) => !was.includes(i));
    setFresh((prev) => (added.length || prev.length ? added : prev));
    if (!added.length) return;
    const done = window.setTimeout(() => setFresh([]), 400);
    return () => window.clearTimeout(done);
  }, [pathKey]);

  // A two-finger swipe on a trackpad turns one step per gesture. Fingers
  // moving left bring the next one, as it comes in from the right.
  function onStackWheel(e: ReactWheelEvent) {
    // A sheet or a picker opened from the card: its swipe is its own.
    if (!e.currentTarget.contains(e.target as Node)) return;
    if (Math.abs(e.deltaX) <= Math.abs(e.deltaY)) return;
    const s = swipe.current;
    if (Date.now() < s.until) return;
    s.swept += e.deltaX;
    if (Math.abs(s.swept) < SWIPE_FAR) return;
    move(s.swept > 0 ? 1 : -1);
    s.swept = 0;
    s.until = Date.now() + SWIPE_REST_MS;
  }

  // A typed field left as it opened answers with its default (a slider's spot).
  const withDefaults = (rows: string[][]) =>
    questions.map((q, qi) => (q.fields || []).map((f, fi) => fieldAnswer(f, (rows[qi] || [])[fi] ?? f.value ?? "")));
  // A half-typed address or a number out of range holds the card until it is right.
  const fieldsReady = questions.every((q, qi) => (q.fields || []).every((f, fi) => fieldReady(f, (values[qi] || [])[fi] || "")));

  function done(qi: number, nextPicks = picks, nextValues = values, nextOthers = chosenOthers) {
    if ((files[qi] || []).length) return true;
    return questionDone(questions[qi], nextPicks[qi], withDefaults(nextValues)[qi], nextOthers[qi]);
  }

  // Enter in a text box: on to the next card, or send a single question.
  function enter() {
    if (stacked) move(1);
    else {
      keyedSend.current = true;
      submit();
    }
  }

  // Keys on the card itself (outside a text box): a badge's letter or its
  // number picks, / types, Enter goes on or sends, Tab turns the stack.
  // After a turn by keys, they stay on the question in front.
  const keyTurn = useRef(false);
  useEffect(() => {
    if (!keyTurn.current) return;
    keyTurn.current = false;
    const el = cardRef.current;
    if (el) (questionFocusTarget(el) ?? el).focus({ preventScroll: true });
  }, [step]);
  const frontQ = stacked ? step : 0;
  // An answer sent with Enter: the held line's 바로 보내기 takes the keys next.
  const keyedSend = useRef(false);
  useEffect(() => {
    if (card.delivery !== "held") keyedSend.current = false;
  }, [card.delivery]);
  // A text box on the card has the keys: its letters type, so the hint goes.
  const [typing, setTyping] = useState(false);
  const typingProps = {
    onFocusCapture: (e: { target: EventTarget }) =>
      setTyping(!!cardRef.current?.contains(e.target as Node) && isTypingTarget(e.target)),
    onBlurCapture: () => setTyping(false),
  };
  /** A sheet or a picker opened from this card is up. */
  const layerOpen = () => !!cardRef.current?.querySelector("[aria-haspopup][aria-expanded='true']");
  /** A paste or a drop in that sheet or picker, or on the card while it is up. */
  const notForCard = (e: { currentTarget: Element; target: EventTarget }) =>
    !e.currentTarget.contains(e.target as Node) || layerOpen();
  function stepInto(back: boolean) {
    const layers = document.querySelectorAll<HTMLElement>(CARD_LAYER);
    const top = layers[layers.length - 1];
    return !!top && stepFocus(top, null, back);
  }
  // A click on a row there leaves WebKit's focus on the page itself, whose
  // keys do not come to the card: Tab goes in from there too.
  const takesKeys = open && !!onAnswer && !handed;
  useEffect(() => {
    if (!takesKeys) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Tab" || e.target !== document.body || e.defaultPrevented) return;
      if (e.metaKey || e.ctrlKey || e.altKey || !layerOpen()) return;
      if (stepInto(e.shiftKey)) e.preventDefault();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [takesKeys]);
  function onCardKey(e: ReactKeyboardEvent<HTMLDivElement>) {
    if (!takesKeys || e.defaultPrevented || e.nativeEvent.isComposing) return;
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    const target = e.target as HTMLElement;
    // A sheet, a picker or a big picture opened from the card is drawn on the
    // page's body, but React still hands its keys on to here. They are not the
    // card's; Tab goes on inside the sheet or the picker.
    if (!cardRef.current?.contains(target)) {
      const layer = target.closest<HTMLElement>(CARD_LAYER);
      if (layer && e.key === "Tab" && stepFocus(layer, target, e.shiftKey)) e.preventDefault();
      return;
    }
    // One is open and the focus stayed on the card, as after a click on a
    // button in WebKit: the card behind takes no keys, and Tab goes in.
    if (layerOpen()) {
      if (e.key === "Tab" && stepInto(e.shiftKey)) e.preventDefault();
      return;
    }
    if (isTypingTarget(target)) {
      // Out of the box, back to the card; the next Esc leaves the card.
      if (e.key === "Escape") {
        e.preventDefault();
        cardRef.current?.focus({ preventScroll: true });
      }
      return;
    }
    const q = questions[frontQ];
    const options = onSummary && stacked ? [] : q?.options || [];
    const short = !q?.multi && shortLabels(options);
    const got = cardKey(e, {
      badges: options.map((o, i) => optionView(o, i, short).badge),
      otherBadge: options.length ? otherBadge(options) : null,
      summary: stacked && onSummary,
      stacked,
      step: pos,
      total,
    });
    if (!got) return;
    // Enter keeps its own use on the card's buttons (이전, 보내기, a dot…).
    if ("enter" in got && target !== cardRef.current && !target.closest(".choice-option:not(.choice-other)")) return;
    e.preventDefault();
    if ("pick" in got) {
      const o = options[got.pick];
      if (o) choose(frontQ, o.id, !!q?.multi, true);
    } else if ("other" in got) {
      const typed = ".choice-other-input[contenteditable='true'], .choice-free [contenteditable='true'], .choice-free textarea";
      const box = [...(cardRef.current?.querySelectorAll<HTMLElement>(typed) || [])].find(
        (el) => !el.closest("[inert]"),
      );
      box?.focus();
    } else if ("turn" in got) {
      keyTurn.current = true;
      move(got.turn);
    } else if (stacked && !onSummary) {
      keyTurn.current = true;
      move(1);
    } else if (fieldsReady) {
      keyedSend.current = true;
      submit();
    }
  }
  const keyBadges = (() => {
    const options = stacked && onSummary ? [] : questions[frontQ]?.options || [];
    const short = !questions[frontQ]?.multi && shortLabels(options);
    return options.map((o, i) => optionView(o, i, short).badge);
  })();
  const keysHint = open && onAnswer && !handed ? (
    <div className="choice-keys" aria-hidden="true">
      <div className="choice-keys-row">
        {keyBadges.length ? (
          <span>
            {/* Letter badges (A, B…) are keys too; a short label as its badge is not. */}
            {!questions[frontQ]?.multi && keyBadges.every((b) => /^[A-Za-z]$/.test(b)) ? (
              <>
                <kbd>{keyBadges[0]}</kbd>–<kbd>{keyBadges[keyBadges.length - 1]}</kbd> {t("thread.keysOr")}{" "}
              </>
            ) : null}
            <kbd>1</kbd>–<kbd>{Math.min(keyBadges.length, 9)}</kbd> {t("thread.keysPick")}
          </span>
        ) : null}
        <span>
          <kbd>Enter</kbd> {t(stacked && !onSummary ? "thread.keysNext" : "thread.keysSend")}
        </span>
        {stacked ? (
          <span>
            <kbd>Tab</kbd> <kbd>⇧Tab</kbd> {t("thread.keysMove")}
          </span>
        ) : null}
        <span>
          <kbd>Esc</kbd> {t("thread.keysLeave")}
        </span>
      </div>
    </div>
  ) : null;

  // Files the user attaches to each question's answer: uploaded at once,
  // sent with it. A picture shows as a thumbnail, anything else as a chip.
  // A question with a secret field takes none.
  const [fileNotes, setFileNotes] = useState<string[]>(() => questions.map(() => ""));
  const fileInput = useRef<HTMLInputElement>(null);
  const fileFor = useRef(0);
  const cardRef = useRef<HTMLDivElement>(null);
  const stepsRef = useRef<HTMLDivElement>(null);
  useStepHeight(stepsRef, step);
  const openFile = useFileOpen();
  function takesFiles(q: ChoiceQuestion | undefined) {
    if (!q || (q.fields || []).some((f) => f.secret)) return false;
    return (q.options || []).length > 0 || (q.fields || []).length > 0;
  }
  function refusal(name: string, why: FileRefusal) {
    if (why === "tooLarge") return t("thread.choiceFileTooLarge", { name });
    if (why === "tooMany") return t("thread.choiceFileTooMany", { name });
    return t("composer.uploadFailed", { name, error: why.error });
  }
  function addFileRows(qi: number, got: AnswerFile[], refused: { name: string; why: FileRefusal }[]) {
    if (got.length) setFiles((prev) => prev.map((row, i) => (i === qi ? [...row, ...got] : row)));
    setFileNotes((prev) => prev.map((n, i) => (i === qi ? refused.map((r) => refusal(r.name, r.why)).join("\n") : n)));
  }
  async function addFiles(qi: number, picked: File[]) {
    if (!open || !onAnswer || !picked.length || !takesFiles(questions[qi])) return;
    const { files: got, refused } = await uploadAnswerFiles(picked, (files[qi] || []).length);
    addFileRows(qi, got, refused);
  }
  // Dropped from Finder, the window hands over paths: they are attached
  // where they sit, as the composer does; the daemon copies them on send.
  function addFilePaths(qi: number, paths: string[]) {
    if (!open || !onAnswer || !takesFiles(questions[qi])) return;
    const room = Math.max(0, MAX_PHOTOS - (files[qi] || []).length);
    const got = paths.slice(0, room).map((path, i) => {
      const name = path.split("/").pop() || path;
      const image = PICTURE_NAME.test(name);
      return { id: `${Date.now()}-${i}-${path}`, name, path, image, preview: image ? fileSrc(path) : undefined };
    });
    const refused = paths.slice(room).map((p) => ({ name: p.split("/").pop() || p, why: "tooMany" as const }));
    addFileRows(qi, got, refused);
  }
  // An answer to a question that went off the path, after an earlier pick
  // changed, is let go: it is not sent, and does not come back with the pick.
  useEffect(() => {
    if (!open) return;
    const blank = blankDraft(questions);
    const off = (i: number) => !shown[i];
    const stray = questions.some(
      (_, i) =>
        off(i) &&
        ((picks[i] || []).length > 0 ||
          (others[i] || "").trim() !== "" ||
          (values[i] || []).some((v, fi) => v !== (blank.values[i][fi] ?? "")) ||
          (files[i] || []).length > 0),
    );
    if (!stray) return;
    setPicks((prev) => prev.map((row, i) => (off(i) ? [] : row)));
    setOthers((prev) => questions.map((_, i) => (off(i) ? "" : prev[i] || "")));
    setValues((prev) => questions.map((_, i) => (off(i) ? blank.values[i] : prev[i] || blank.values[i])));
    setFiles((prev) => prev.map((row, i) => (off(i) ? [] : row)));
  }, [open, pathKey, picks, others, values, files]);
  function removeFile(qi: number, id: string) {
    freePreview((files[qi] || []).find((p) => p.id === id)?.preview);
    setFiles((prev) => prev.map((row, i) => (i === qi ? row.filter((p) => p.id !== id) : row)));
  }
  function pickFiles(qi: number) {
    fileFor.current = qi;
    fileInput.current?.click();
  }
  function showFile(path: string) {
    if (openFile) openFile.open({ path });
    else if (isWeb()) openInTab(fileSrc(path));
    else void api.openPath(path);
  }
  useEffect(() => {
    const el = cardRef.current;
    if (!el) return;
    const onDrop = (e: Event) => {
      const target = (e.target as HTMLElement | null)?.closest<HTMLElement>("[data-file-drop]");
      const qi = Number(target?.dataset.fileDrop);
      const paths = (e as CustomEvent<string[]>).detail;
      if (Number.isInteger(qi) && Array.isArray(paths) && !layerOpen()) addFilePaths(qi, paths);
    };
    el.addEventListener(FILE_DROP, onDrop);
    return () => el.removeEventListener(FILE_DROP, onDrop);
  });
  // A small round + in the field's lower right, shown while it has focus.
  // Pressing it keeps the focus, so it does not vanish under the finger.
  const attachButton = (qi: number) => (
    <button
      type="button"
      className="choice-attach"
      title={t("thread.choiceAttach")}
      aria-label={t("thread.choiceAttach")}
      onPointerDown={(e) => e.preventDefault()}
      onMouseDown={(e) => e.preventDefault()}
      onClick={(e) => {
        e.preventDefault();
        e.stopPropagation();
        pickFiles(qi);
      }}
    >
      <Plus size={11} />
    </button>
  );
  const fileInputEl = (
    <input
      ref={fileInput}
      type="file"
      // Any file: a phone offers its photo library, camera and Files.
      multiple
      hidden
      onChange={(e) => {
        const picked = Array.from(e.target.files || []);
        e.target.value = "";
        void addFiles(fileFor.current, picked);
      }}
    />
  );

  // A question's pictures, big: its own, then its options', from `start`.
  const [viewer, setViewer] = useState<{ qi: number; start: number; shots: Shot[]; ids: (string | null)[] } | null>(null);
  function openShots(qi: number, start: number | { option: string }) {
    const q = questions[qi];
    if (!q) return;
    const short = shortLabels(q.options || []);
    const { shots, ids } = questionShots(q, (i) => {
      const view = optionView(q.options[i], i, short);
      return { title: [view.badge, view.title].filter(Boolean).join(" · "), sub: view.sub || "" };
    });
    const at = typeof start === "number" ? start : ids.indexOf(start.option);
    if (!shots.length || at < 0) return;
    setViewer({ qi, start: at, shots, ids });
  }
  const viewerEl = viewer ? (
    <MediaPreview
      shots={viewer.shots}
      start={viewer.start}
      onClose={() => setViewer(null)}
      pick={{
        label: questions[viewer.qi]?.multi ? t("thread.choiceSelect") : t("thread.choicePickThis"),
        onLabel: t("thread.choiceSelected"),
        // One pick still closes the view. Several toggle, and the words follow the picture.
        pressed: questions[viewer.qi]?.multi
          ? (i) => {
              const id = viewer.ids[i];
              return !!id && (picks[viewer.qi] || []).includes(id);
            }
          : undefined,
        can: (i) => open && !!onAnswer && viewer.ids[i] != null,
        onPick: (i) => {
          const id = viewer.ids[i];
          const q = questions[viewer.qi];
          if (!id || !q) return;
          choose(viewer.qi, id, !!q.multi);
        },
      }}
    />
  ) : null;

  function toggle(qi: number, id: string, multi: boolean) {
    if (!open || !onAnswer) return;
    setCascade(null);
    const next = picks.map((row, i) => {
      if (i !== qi) return row;
      return toggleOption(questions[qi]?.options || [], row, id, multi);
    });
    setPicks(next);
    // One answer per single pick: an option takes the place of what was
    // typed, which stays in its row (not sent) for when the user goes back
    // to it. Picking only selects; the answer goes out on the submit button.
    if (!multi) setOthersOff((prev) => questions.map((_, i) => (i === qi ? true : !!prev[i])));
  }

  // Takes one pick off (a chip's ×), a single pick too, which a tap on
  // another option only replaces. A function update, so several in a row
  // (the sheet's 모두 지우기) each see the one before.
  function unpick(qi: number, id: string) {
    if (!open || !onAnswer) return;
    setCascade(null);
    setPicks((prev) => prev.map((row, i) => (i === qi ? row.filter((x) => x !== id) : row)));
  }

  // A single pick with nothing else to fill goes at once: alone on a card it
  // sends the answer, in a stack it turns to the next question. A wrong tap
  // is mended by the held answer's 수정 or by changing a sent answer.
  const instant = !stacked && !editing && questions.length === 1 && !hasFields && !questions[0]?.multi;
  // Something is picked or attached yet nothing went (a failed send, 수정,
  // a restored draft, a file alone): the send button is back.
  const stuck = instant && (picks.some((r) => r.length) || files.some((r) => r.length));
  const [advance, setAdvance] = useState(false);
  const turnRest = useRef(0);
  useEffect(() => {
    if (!advance) return;
    setAdvance(false);
    move(1);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [advance, picks]);
  function choose(qi: number, id: string, multi: boolean, byKey = false) {
    if (!open || !onAnswer) return;
    // Just turned to the next question: a double tap must not answer it too.
    if (!byKey && stacked && Date.now() < turnRest.current) return;
    toggle(qi, id, multi);
    if (multi || (questions[qi]?.fields || []).length) return;
    // A letter typed by mistake only selects; Enter sends it.
    if (instant && !handed) {
      if (byKey) return;
      void send(picks.map((row, i) => (i === qi ? [id] : row)), values, questions.map(() => ""), false);
    } else if (stacked && !onSummary && !handed) {
      turnRest.current = Date.now() + SWIPE_REST_MS;
      setAdvance(true);
    }
  }

  // "Select all" on a multi question: every option, or none once all are on.
  // The badges that come on pop one after another, top down.
  function pickMany(qi: number, next: string[]) {
    if (!open || !onAnswer) return;
    setPicks(picks.map((r, i) => (i === qi ? next : r)));
    setCascade(next.length ? qi : null);
  }

  function pickAll(qi: number) {
    pickMany(qi, toggleAll(questions[qi]?.options || [], picks[qi] || []));
  }

  function setOther(qi: number, next: string) {
    if (!open || !onAnswer) return;
    setOthers((prev) => questions.map((_, i) => (i === qi ? next : prev[i] || "")));
    // Typing is the answer on a single pick, so the option it replaces lets go.
    if (!questions[qi]?.multi && next.trim()) chooseOther(qi);
  }

  // Back to the typed answer on a single pick: it is the answer again.
  function chooseOther(qi: number) {
    if (!open || !onAnswer || questions[qi]?.multi) return;
    setOthersOff((prev) => questions.map((_, i) => (i === qi ? false : !!prev[i])));
    setPicks((prev) => prev.map((row, i) => (i === qi ? [] : row)));
  }

  function setField(qi: number, fi: number, next: string) {
    if (!open || !onAnswer) return;
    setValues((prev) =>
      questions.map((q, i) => {
        const row = prev[i] || (q.fields || []).map((f) => f.value || "");
        if (i !== qi) return row;
        return (q.fields || []).map((f, j) =>
          j === fi ? next : row[j] || f.value || "",
        );
      }),
    );
  }

  // What is still to be filled, question by question, on the path.
  const filledNow = withDefaults(values);
  const missing = (qi: number): Need[] =>
    open ? missingOf(questions[qi], picks[qi], filledNow[qi], chosenOthers[qi], (files[qi] || []).length) : [];
  // Counted in questions: one with two empty fields is one.
  const left = path.filter((qi) => missing(qi).length > 0).length;
  // Required marks only when the card mixes them with optional ones.
  const mixed = marksRequired(questions);
  // A send with something required left empty asks first. Going on sends
  // the gaps as no answer. Cancelling marks them and goes to the first.
  const [tried, setTried] = useState(false);
  const [askEmpty, setAskEmpty] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const needs = (qi: number): Need[] => (tried ? missing(qi) : []);
  useEffect(() => {
    const el = cardRef.current;
    if (!attempt || !el) return;
    const marked = [...el.querySelectorAll<HTMLElement>("[data-need]")].filter((n) => !n.closest("[inert]"));
    for (const n of marked) {
      n.classList.remove("is-shake");
      void n.offsetWidth;
      n.classList.add("is-shake");
    }
    marked[0]
      ?.querySelector<HTMLElement>(
        "input:not([type='hidden']):not(:disabled), textarea, [contenteditable='true'], button:not(:disabled)",
      )
      ?.focus();
  }, [attempt]);

  function submit() {
    if (!open || !onAnswer || !fieldsReady) return;
    if (path.some((qi) => missing(qi).length > 0)) {
      setAskEmpty(true);
      return;
    }
    void send(picks, values, chosenOthers, false);
  }

  async function send(
    answers: string[][],
    fieldValues: string[][],
    typed: string[],
    closed: boolean,
    note = "",
  ) {
    if (!onAnswer) return;
    if (!closed) setCap(cardRef.current?.offsetHeight || null);
    setSent(true);
    // A question off the path goes back empty; the daemon drops it anyway.
    const onPath = shownQuestions(questions, answers);
    const on = (i: number) => onPath[i];
    const filled = closed ? fieldValues : withDefaults(fieldValues);
    try {
      await onAnswer(
        questions.map((_, i) => (on(i) ? answers[i] || [] : [])),
        questions.map((q, i) => (on(i) ? filled[i] || [] : (q.fields || []).map(() => ""))),
        questions.map((_, i) => (on(i) ? typed[i] || "" : "")),
        closed,
        closed ? [] : files.map((row, i) => (on(i) ? row.map((p) => ({ path: p.path, name: p.name })) : [])),
        note,
      );
      setEditing(false);
    } catch {
      setSent(false);
      // The close did not go: the words are not lost.
      if (closed) {
        keepCloseNote(card.id, note);
        setAskClose(true);
      }
    }
  }

  // Opens the sent answer again to change it, while it still waits in line.
  function startEdit() {
    setPicks(questions.map((q) => q.selected || []));
    setOthers(questions.map((q) => q.other || ""));
    setOthersOff(questions.map(() => false));
    setValues(questions.map((q) => (q.fields || []).map((f) => f.value || "")));
    setStep(0);
    setTurn(null);
    setSent(false);
    setEditing(true);
  }
  function keepAnswer() {
    setCap(cardRef.current?.offsetHeight || null);
    setEditing(false);
  }
  const askerName = agents.find((a) => a.id === asker)?.name || "";
  // "Read" shows only after the user saw the card open or its answer on its
  // way, not on every old card.
  const sawOnWay = useRef(false);
  const sawHeld = useRef(false);
  const waiting = !open && card.delivery === "queued" && answerWaiting;
  // One that waited said so on its line: it stays folded when it goes.
  if (card.delivery === "held" || waiting) sawHeld.current = true;
  if (card.state === "pending" || card.delivery === "held" || card.delivery === "queued") sawOnWay.current = true;
  // Sent with no wait: nothing has said so yet, so the card stays open with
  // that line for a moment before it folds.
  const sentAtOnce = card.delivery === "read" && sawOnWay.current && !sawHeld.current;
  const [saidSent, setSaidSent] = useState(false);
  useEffect(() => {
    if (!sentAtOnce) return;
    const fold = window.setTimeout(() => setSaidSent(true), 2500);
    return () => window.clearTimeout(fold);
  }, [sentAtOnce]);
  const canFold =
    foldable &&
    !open &&
    card.state === "answered" &&
    card.delivery !== "held" &&
    !(sentAtOnce && !saidSent);
  // A card just answered or left as it was is drawn open once, then slides.
  const [slides, setSlides] = useState(canFold);
  useLayoutEffect(() => {
    if (canFold) void cardRef.current?.offsetHeight;
    setSlides(canFold);
  }, [canFold]);
  const isFolded = canFold && folded && slides;
  // Sent, a card draws its answers in another shape: a stack lists every
  // question again, one question only its pick. It keeps its height until the
  // answer is in, and then folds from there without growing first.
  const capped = cap !== null && !open && (canFold || card.state === "pending" || editing);
  useEffect(() => {
    if (cap === null) return;
    if (!capped) return setCap(null);
    if (!canFold) return;
    const done = window.setTimeout(() => setCap(null), 240);
    return () => window.clearTimeout(done);
  }, [cap, capped, canFold]);
  const botOf = (id: string) => agents.find((a) => a.id === id);
  const nameOf = (id: string) => botOf(id)?.name || id;
  const faceOf = (id: string) => {
    const a = botOf(id);
    return (
      <Avatar
        noTrack
        className="choice-status-face"
        id={id}
        name={a?.name || id}
        src={a?.avatar}
        shape={a?.avatar_shape}
        color={a?.avatar_color}
      />
    );
  };
  // Takes a handed card back; 내가 답하기 then brings the keys to it.
  function takeBack(mine: boolean) {
    if (!onHandOff) return;
    void Promise.resolve(onHandOff("", ""))
      .then(() => {
        if (mine) cardRef.current?.focus({ preventScroll: true });
      })
      .catch(() => undefined);
  }
  let status: ReactNode = null;
  if (handed && card.handed_to) {
    const name = nameOf(card.handed_to);
    status = (
      <div className="choice-status is-handed">
        {faceOf(card.handed_to)}
        <span className="choice-status-text">
          {t("hand.handed", { name })}
          <small>{t("hand.handedSub", { name, asker: askerName })}</small>
        </span>
        {onHandOff ? (
          <>
            <button type="button" className="choice-status-btn is-plain" onClick={() => takeBack(false)}>
              {t("hand.cancel")}
            </button>
            <button type="button" className="choice-status-btn" onClick={() => takeBack(true)}>
              {t("hand.mine")}
            </button>
          </>
        ) : null}
      </div>
    );
  } else if (editing && open) {
    status = (
      <div className="choice-status">
        <span className="choice-status-text">{t("thread.answerEditing")}</span>
        <button type="button" className="choice-status-btn is-plain" onClick={keepAnswer}>
          {t("thread.answerKeep")}
        </button>
      </div>
    );
  } else if (!open && card.delivery === "held" && card.held_until) {
    status = <AnswerHold until={card.held_until} total={card.hold_ms} onUndo={onUndo} onSendNow={onSendNow} takeFocus={keyedSend.current} />;
  } else if (waiting) {
    status = (
      <div className="choice-status">
        <span className="choice-status-text">
          {t("thread.answerWaiting")}
          <small>{t("thread.answerWaitingSub")}</small>
          {enterSends ? <small>{t("thread.answerWaitingEnter")}</small> : null}
        </span>
        {onAnswer ? (
          <button type="button" className="choice-status-btn" onClick={startEdit}>
            {t("thread.answerEdit")}
          </button>
        ) : null}
      </div>
    );
  } else if (!open && sawOnWay.current && (card.delivery === "read" || card.delivery === "queued")) {
    status = (
      <div className="choice-status is-quiet">
        <span className="choice-status-ico">
          <Check size={14} />
        </span>
        <span className="choice-status-text">{t("thread.answerRead", { name: askerName })}</span>
      </div>
    );
  } else if (open && pending && card.declined) {
    status = (
      <div className="choice-status is-quiet">
        <span className="choice-status-ico is-muted">
          <Forward size={14} />
        </span>
        <span className="choice-status-text">
          {t("hand.declined", { who: locale === "ko" ? koSubject(nameOf(card.declined.by)) : nameOf(card.declined.by) })}
          {card.declined.reason ? <small>{card.declined.reason}</small> : null}
        </span>
      </div>
    );
  }
  // A bot the card was handed to answered it; beside the answer's own way.
  const byLine =
    !open && card.state === "answered" && card.answered_by ? (
      <div className="choice-status is-quiet">
        <span className="choice-status-text">
          <BotChipsLine
            text={t("hand.answered", { name: "\u0000name\u0000", asker: "\u0000asker\u0000" })}
            bots={{ name: agents.find((a) => a.id === card.answered_by), asker: agents.find((a) => a.id === asker) }}
            names={{ name: nameOf(card.answered_by), asker: askerName }}
            onOpen={onOpenAgent}
          />
        </span>
      </div>
    ) : null;

  // 나중에: put off until a time; the card folds to one line until then.
  const [snoozeOpen, setSnoozeOpen] = useState(false);
  const snoozeAnchor = useRef<HTMLButtonElement>(null);
  const [snoozedWhen, setSnoozedWhen] = useState("");
  const snoozed = isSnoozed(card);
  // A card Crew asked itself runs only while what asked it waits: no putting it off.
  const canSnooze = !!onSnooze && !card.crew_only;
  const snoozeMenu = snoozeOpen && canSnooze ? (
    <SnoozeMenu
      anchor={snoozeAnchor}
      onClose={() => setSnoozeOpen(false)}
      onPick={(until, when) => {
        setSnoozeOpen(false);
        setSnoozedWhen(when);
        void Promise.resolve(onSnooze(until, when)).catch(() => undefined);
      }}
    />
  ) : null;
  // ⋯: the two things beside answering, in one menu.
  const [moreOpen, setMoreOpen] = useState(false);
  const bookmark = useCardBookmark();
  const moreButton = (
    <button
      type="button"
      ref={snoozeAnchor}
      className="choice-later choice-more"
      title={t("thread.choiceMore")}
      aria-label={t("thread.choiceMore")}
      aria-haspopup="menu"
      aria-expanded={moreOpen}
      onClick={() => setMoreOpen((v) => !v)}
    >
      <Ellipsis size={16} />
    </button>
  );

  // 다른 봇에게: pick a bot (its group first), add a note, hand it over.
  const [handStep, setHandStep] = useState<"off" | "pick" | "note">("off");
  const [handQuery, setHandQuery] = useState("");
  const [handActive, setHandActive] = useState(0);
  const [handTo, setHandTo] = useState<AgentInfo | null>(null);
  const [handNote, setHandNote] = useState("");
  useEffect(() => {
    if (!open || handed) setHandStep("off");
  }, [open, handed]);
  const handList =
    handStep === "pick"
      ? mentionCandidates(
          agents.filter((a) => !a.remote),
          labelGroups,
          handQuery.trim(),
          asker,
        )
      : { bots: [], near: 0, nests: [] };
  function pickHand(a: AgentInfo) {
    setHandTo(a);
    setHandNote("");
    setHandStep("note");
  }
  function handOff() {
    if (!onHandOff || !handTo) return;
    setHandStep("off");
    void Promise.resolve(onHandOff(handTo.id, handNote.trim())).catch(() => undefined);
  }
  function handKeys(e: ReactKeyboardEvent<HTMLInputElement>) {
    if (e.nativeEvent.isComposing) return;
    const n = handList.bots.length;
    if ((e.key === "ArrowDown" || e.key === "ArrowUp") && n) {
      e.preventDefault();
      setHandActive((a) => (a + (e.key === "ArrowDown" ? 1 : n - 1)) % n);
    } else if (e.key === "Enter" && n) {
      e.preventDefault();
      pickHand(handList.bots[Math.min(handActive, n - 1)]);
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      setHandStep("off");
    }
  }
  function startHand() {
    setHandQuery("");
    setHandActive(0);
    setHandStep("pick");
  }
  const canHand = !!onHandOff && !card.crew_only;
  const moreMenu =
    moreOpen && open && onAnswer && !handed ? (
      <PickerLayer anchor={snoozeAnchor} title={t("thread.choiceMore")} onClose={() => setMoreOpen(false)}>
        <div className="snooze-rows" role="menu">
          {bookmark ? (
            <button
              type="button"
              role="menuitem"
              className="snooze-row"
              onClick={() => {
                setMoreOpen(false);
                bookmark.toggle();
              }}
            >
              {bookmark.on ? <BookmarkX size={15} /> : <Bookmark size={15} />}
              <span>{t(bookmark.on ? "bookmark.remove" : "bookmark.add")}</span>
            </button>
          ) : null}
          {canHand ? (
            <button
              type="button"
              role="menuitem"
              className="snooze-row"
              onClick={() => {
                setMoreOpen(false);
                startHand();
              }}
            >
              <Forward size={15} />
              <span>{t("thread.choiceHandOff")}</span>
            </button>
          ) : null}
          {canSnooze ? (
            <button
              type="button"
              role="menuitem"
              className="snooze-row"
              onClick={() => {
                setMoreOpen(false);
                setSnoozeOpen(true);
              }}
            >
              <Clock size={15} />
              <span>{t("thread.choiceAskLater")}</span>
            </button>
          ) : null}
        </div>
      </PickerLayer>
    ) : null;
  const [toBefore, toAfter] = t("hand.to", { name: "\u0000" }).split("\u0000");
  const handPanel =
    handStep === "off" || !onHandOff ? null : handStep === "note" && handTo ? (
      <div className="choice-hand">
        <div className="choice-hand-to">
          <span className="choice-hand-arrow">
            <Forward size={14} />
          </span>
          {faceOf(handTo.id)}
          <span>
            {toBefore}
            <b>{handTo.name || handTo.id}</b>
            {toAfter}
          </span>
        </div>
        <input
          className="textin choice-hand-note"
          autoFocus
          value={handNote}
          placeholder={t("hand.notePh")}
          aria-label={t("hand.notePh")}
          onChange={(e) => setHandNote(e.target.value)}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing) return;
            if (e.key === "Enter") {
              e.preventDefault();
              handOff();
            } else if (e.key === "Escape") {
              e.preventDefault();
              e.stopPropagation();
              setHandStep("off");
            }
          }}
        />
        <div className="choice-hand-acts">
          <button type="button" className="choice-status-btn is-plain" onClick={() => setHandStep("pick")}>
            {t("hand.other")}
          </button>
          <button type="button" className="choice-status-btn is-primary" onClick={handOff}>
            {t("hand.go")}
          </button>
        </div>
      </div>
    ) : (
      <div className="choice-hand">
        <div className="answer-pickbox">
          <span className="choice-hand-search">
            <Search size={14} />
          </span>
          <input
            autoFocus
            value={handQuery}
            placeholder={t("hand.search")}
            aria-label={t("hand.search")}
            onChange={(e) => {
              setHandQuery(e.target.value);
              setHandActive(0);
            }}
            onKeyDown={handKeys}
          />
        </div>
        {handList.bots.length ? (
          <MentionMenu
            className="answer-menu"
            bots={handList.bots}
            near={handList.near}
            nests={handList.nests}
            active={Math.min(handActive, handList.bots.length - 1)}
            onPick={pickHand}
          />
        ) : (
          <p className="choice-hand-empty">{t("hand.none")}</p>
        )}
      </div>
    );

  // An answer being changed is already sent: there is nothing to close.
  const closeButton = editing ? null : (
    <button
      type="button"
      className="choice-x"
      title={t("thread.choiceClose")}
      aria-label={t("thread.choiceClose")}
      onClick={() => setAskClose(true)}
    >
      <X size={16} />
    </button>
  );

  // In a stack every step keeps its place; only the one in front shows.
  function stepClass(i: number) {
    if (!stacked) return "";
    if (i !== step) return " is-away";
    return turn ? " is-turn-" + turn : "";
  }
  function awayProps(i: number) {
    const away = stacked && i !== step;
    return { inert: away || handed, "aria-hidden": away || undefined };
  }

  function renderQuestion(q: ChoiceQuestion, qi: number) {
    const header = (q.header || q.question || "").trim();
    const hint =
      (q.hint || "").trim() ||
      (q.header &&
      q.question &&
      q.header.trim() !== q.question.trim()
        ? q.question.trim()
        : "");
    const selected = pending || editing ? picks[qi] || [] : q.selected || [];
    const fields = q.fields || [];
    const fieldValues = values[qi] || fields.map((f) => f.value || "");
    // Answered, an optional box left blank has nothing to show. A required
    // one left blank reads as no answer, the same words the bot gets.
    const shownFields = fields
      .map((f, fi) => ({ f, fi }))
      .filter(
        ({ f, fi }) =>
          open || (fieldValues[fi] || "").trim() || (card.state === "answered" && !fieldOptional(q, f)),
      );
    const showFields = shownFields.length > 0 && card.state !== "closed";
    const showList =
      (q.options || []).length > 0 &&
      (open ||
        (card.state === "answered" && (showAllOptions || q.multi || questions.length > 1)));
    const picked = (q.options || []).filter((o) => selected.includes(o.id));
    const other = pending || editing ? others[qi] || "" : q.other || "";
    // Kept in its row while an option is the pick: shown, not chosen.
    const otherOn = !!other.trim() && !((pending || editing) && othersOff[qi]);
    // Below the options: an answer the bot did not list.
    const badge = otherBadge(q.options || []);
    // Per question, not per option: "A" beside "백오프" as a badge reads as
    // two kinds of answer.
    // A multi pick has its own mark in the badge's place, so its labels stay whole.
    const short = !q.multi && shortLabels(q.options || []);
    // One option with a picture gives every row the picture's slot.
    const thumbs = optionsHaveImages(q);
    // Options with rows to compare by stand side by side as a table while
    // the card is open; answered, the pick reads as a row as ever.
    const cmp = open ? compareRows(q) : null;
    // While open, an answer takes files, unless something on it is secret.
    const fileOk = open && !!onAnswer && takesFiles(q);
    // Where the + sits: on the box that takes the user's words, when it is not
    // the typed-answer row.
    const free = freeField(q);
    const lastField = (q.options || []).length ? free : fields.length - 1;
    // Closing ends the whole card, so it sits once: on the first
    // question, or on the one in front of the stack. A stack keeps it up
    // here even with text boxes, since its foot holds Back and Next.
    // One ⋯ and one ✕ only: the stack's menu anchors to a single button.
    const first = stacked ? qi === (onSummary ? path[path.length - 1] : frontQ) : qi === 0;
    const follows = followsFrom(questions, livePicks, qi);
    const qNeeds = needs(qi);
    const needPick = qNeeds.includes("pick");
    const needLine = (key: MessageKey) => <p className="choice-need">{t(key)}</p>;
    return (
      <div
        className={"choice-q" + stepClass(qi)}
        key={q.question + qi}
        {...awayProps(qi)}
        data-file-drop={fileOk ? qi : undefined}
        onPaste={
          fileOk
            ? (e) => {
                const pasted = carriedFiles(e.clipboardData);
                if (!pasted.length || notForCard(e)) return;
                e.preventDefault();
                void addFiles(qi, pasted);
              }
            : undefined
        }
        onDragOver={(e) => {
          if (!e.dataTransfer.types.includes("Files")) return;
          if (notForCard(e)) {
            // Refused, but still taken: the browser would open the file.
            e.preventDefault();
            e.dataTransfer.dropEffect = "none";
          } else if (fileOk) e.preventDefault();
        }}
        onDrop={(e) => {
          const dropped = carriedFiles(e.dataTransfer);
          const refused = notForCard(e);
          if (!dropped.length || (!refused && !fileOk)) return;
          e.preventDefault();
          e.stopPropagation();
          if (!refused) void addFiles(qi, dropped);
        }}
      >
        <div className="choice-head">
          <div className="choice-title">
            {header}
            {open && (q.options || []).length ? <RequiredMark optional={!!q.optional} mixed={mixed} /> : null}
          </div>
          {first ? (
            <div className="choice-tools">
              {card.resurfaced && open ? (
                <span className="choice-back-tag" role="img" title={t("snooze.back")} aria-label={t("snooze.back")}>
                  <AlarmClock size={14} />
                </span>
              ) : null}
              {open && onAnswer && !editing && !handed && (canHand || canSnooze || bookmark) ? moreButton : null}
              {open && onAnswer && !handed ? closeButton : null}
            </div>
          ) : null}
        </div>
        {qi === frontQ ? handPanel : null}
        {follows && card.state !== "closed" ? (
          <p className="choice-why">
            {t("thread.choiceFollows", {
              n: follows.n,
              label: `‘${follows.label}’`,
            })}
          </p>
        ) : null}
        {hint && card.state !== "closed" ? (
          <ClampedHint text={hint} />
        ) : null}
        {(q.images || []).length && card.state !== "closed" ? (
          <ChoiceImages images={q.images || []} pending={pending} onOpen={(i) => openShots(qi, i)} />
        ) : null}
        {q.multi && open && (q.options || []).length ? (
          <div className="choice-multi">
            <span>{t("thread.choiceMulti")}</span>
            {offersSelectAll(q) && onAnswer ? (
              <button type="button" className="choice-all" onClick={() => pickAll(qi)}>
                {allPicked(q.options || [], selected)
                  ? t("thread.choiceNone")
                  : t("thread.choiceAll")}
              </button>
            ) : null}
          </div>
        ) : null}
        {showList && open && !thumbs && !cmp && (q.options || []).length > SEARCH_OVER ? (
          <div className={"choice-combo" + (needPick ? " is-need" : "")} data-need={needPick || undefined}>
            <OptionPick
              options={q.options || []}
              selected={selected}
              multi={!!q.multi}
              disabled={!onAnswer}
              label={header}
              typeable={free >= 0}
              onToggle={(id) => choose(qi, id, !!q.multi)}
              onRemove={(id) => unpick(qi, id)}
              onPickMany={(ids) => pickMany(qi, ids)}
              pictures={
                (q.images || []).length
                  ? { images: q.images || [], pending, onOpen: (i) => openShots(qi, i), viewing: viewer?.qi === qi }
                  : undefined
              }
            />
          </div>
        ) : showList ? (
          <>
          {cmp ? (
            <div className={"choice-compare" + (needPick ? " is-need" : "")} data-need={needPick || undefined}>
              <ChoiceCompare
                options={q.options || []}
                keys={cmp.keys}
                cell={cmp.cell}
                selected={selected}
                disabled={!open || !onAnswer || handed}
                multi={!!q.multi}
                onToggle={(id) => choose(qi, id, !!q.multi)}
              />
            </div>
          ) : null}
          <div
            className={"choice-list" + (needPick && !cmp ? " is-need" : "") + (cmp ? " is-under-cmp" : "")}
            data-need={(needPick && !cmp) || undefined}
          >
            {cmp ? null : (q.options || []).map((o, oi) => {
              const view = optionView(o, oi, short);
              const on = selected.includes(o.id);
              return (
                <button
                  type="button"
                  key={o.id}
                  className={"choice-option" + (thumbs ? " has-thumb" : "") + (on ? " is-on" : "")}
                  style={cascade === qi ? ({ "--pop-i": oi } as CSSProperties) : undefined}
                  disabled={!open || !onAnswer}
                  onClick={() => choose(qi, o.id, !!q.multi)}
                >
                  {thumbs ? (
                    <ChoiceThumb
                      img={o.image}
                      badge={view.badge}
                      pending={pending}
                      onOpen={() => openShots(qi, { option: o.id })}
                    />
                  ) : q.multi ? (
                    <span className="choice-box" aria-hidden="true">
                      {on ? <Check size={13} /> : null}
                    </span>
                  ) : (
                    <span className="choice-badge">{view.badge}</span>
                  )}
                  {view.title || view.sub || o.recommended ? (
                    <span className="choice-copy">
                      {view.title || o.recommended ? (
                        <span className="choice-label">
                          {view.title}
                          {o.recommended ? <RecommendedPill alone={!view.title} /> : null}
                        </span>
                      ) : null}
                      {view.sub ? (
                        <span className="choice-desc">{view.sub}</span>
                      ) : null}
                    </span>
                  ) : null}
                  {on && !q.multi ? (
                    <span className="choice-check">
                      <Check size={14} />
                    </span>
                  ) : null}
                </button>
              );
            })}
            {!open && other.trim() ? (
              // A div, not a label. The line is a contenteditable, so a label
              // would take the + button as its control and open the file
              // picker on any click in the row.
              <div
                className={
                  "choice-option choice-other" +
                  (otherOn ? " is-on" : other.trim() ? " is-kept" : "")
                }
                onClick={(e) => {
                  focusField(e.currentTarget, e.target);
                  if (other.trim() && !otherOn) chooseOther(qi);
                }}
              >
                <span className="choice-badge">{badge}</span>
                <span className={"choice-typed is-bare" + (fileOk ? " has-attach" : "")}>
                  <MentionField
                    className="choice-other-input"
                    value={other}
                    placeholder={t("thread.choiceOther")}
                    disabled={!open || !onAnswer}
                    agents={agents}
                    skip={asker}
                    onChange={(next) => setOther(qi, next)}
                    onEnter={enter}
                  />
                  {fileOk ? attachButton(qi) : null}
                </span>
                {otherOn ? (
                  <span className="choice-check">
                    <Check size={14} />
                  </span>
                ) : null}
              </div>
            ) : null}
          </div>
          {open && free < 0 ? (
            // A div, not a label: the line is a contenteditable (see above).
            <div
              className={"choice-direct" + (otherOn ? " is-on" : "")}
              onClick={(e) => {
                focusField(e.currentTarget, e.target);
                if (other.trim() && !otherOn) chooseOther(qi);
              }}
            >
              <MentionField
                className="choice-other-input"
                value={other}
                placeholder={t("thread.choiceOther")}
                disabled={!onAnswer}
                agents={agents}
                skip={asker}
                onChange={(next) => setOther(qi, next)}
                onEnter={enter}
              />
              {fileOk ? attachButton(qi) : null}
              <button
                type="button"
                className="choice-direct-send"
                title={t(stacked ? "thread.choiceNext" : "thread.choiceSubmit")}
                aria-label={t(stacked ? "thread.choiceNext" : "thread.choiceSubmit")}
                disabled={!onAnswer || !other.trim()}
                onClick={(e) => {
                  e.stopPropagation();
                  enter();
                }}
              >
                <ArrowUp size={14} />
              </button>
            </div>
          ) : null}
          </>
        ) : picked.length || otherOn ? (
          <div className="choice-picked">
            {picked.map((o) => {
              const view = q.multi ? optionView(o, (q.options || []).findIndex((x) => x.id === o.id), false) : answeredOptionView(q.options || [], o);
              return (
                <div className={"choice-option is-on" + (o.image ? " has-thumb" : "")} key={o.id}>
                  {o.image ? (
                    <ChoiceThumb
                      img={o.image}
                      badge={view.badge}
                      pending={pending}
                      onOpen={() => openShots(qi, { option: o.id })}
                    />
                  ) : q.multi ? (
                    <span className="choice-box" aria-hidden="true">
                      <Check size={13} />
                    </span>
                  ) : (
                    <span className="choice-badge">{view.badge}</span>
                  )}
                  {view.title || o.recommended ? (
                    <span className="choice-copy">
                      <span className="choice-label">
                        {view.title}
                        {o.recommended ? <RecommendedPill alone={!view.title} /> : null}
                      </span>
                    </span>
                  ) : null}
                  {q.multi ? null : (
                    <span className="choice-check">
                      <Check size={14} />
                    </span>
                  )}
                </div>
              );
            })}
            {otherOn ? (
              <div className="choice-option is-on">
                <span className="choice-badge">{badge}</span>
                <span className="choice-copy">
                  <span className="choice-label">
                    <MentionRunsView runs={mentionRuns(other.trim(), named, labelGroups)} />
                  </span>
                </span>
                <span className="choice-check">
                  <Check size={14} />
                </span>
              </div>
            ) : null}
          </div>
        ) : null}
        {!open && card.state === "answered" && (q.options || []).length > 0 && !q.optional && !picked.length && !otherOn ? (
          <p className="choice-no-answer">{t("thread.choiceNoAnswer")}</p>
        ) : null}
        {needPick ? needLine("thread.choiceNeedPick") : null}
        {showFields ? (
          <div className="choice-fields">
            {shownFields.map(({ f, fi }) => {
              const id = `${card.id}-${qi}-${f.id || fi}`;
              // A typed field (a day, a time, a number…) draws its own control; answered, it reads in words.
              const need = qNeeds.includes(fi);
              const mark = open ? <RequiredMark optional={fieldOptional(q, f)} mixed={mixed} /> : null;
              const blankRequired =
                !open && card.state === "answered" && !(fieldValues[fi] || "").trim() && !fieldOptional(q, f);
              if (blankRequired) {
                return (
                  <div className="choice-field" key={f.id || fi}>
                    <span className="choice-field-label">{f.label}</span>
                    <span className="choice-answered-value is-none">{t("thread.choiceNoAnswer")}</span>
                  </div>
                );
              }
              if (drawsKind(f)) {
                const labelId = `${id}-label`;
                const attach = open && onAnswer && fileOk && fi === lastField;
                const control = (
                  <AnswerField
                    field={f}
                    value={fieldValues[fi] || ""}
                    labelId={labelId}
                    onChange={(next) => setField(qi, fi, next)}
                    onEnter={enter}
                    agents={agents}
                    groups={labelGroups}
                    onOpenFile={showFile}
                  />
                );
                return (
                  <div className={"choice-field" + (need ? " is-need" : "") + (fi === free ? " choice-free" : "")} data-need={need || undefined} key={f.id || fi}>
                    <span className="choice-field-label" id={labelId}>
                      {f.label}
                      {mark}
                    </span>
                    {attach ? (
                      <span className="choice-typed is-long has-attach">
                        {control}
                        {attachButton(qi)}
                      </span>
                    ) : open && onAnswer ? (
                      control
                    ) : (
                      <span className="choice-answered-value">{readAnswer(f, fieldValues[fi] || "", locale)}</span>
                    )}
                    {need ? needLine("thread.choiceNeedFill") : null}
                  </div>
                );
              }
              return (
                <label
                  className={"choice-field" + (need ? " is-need" : "") + (fi === free ? " choice-free" : "")}
                  data-need={need || undefined}
                  key={f.id || fi}
                  htmlFor={id}
                  onClick={(e) => focusField(e.currentTarget, e.target)}
                >
                  <span className="choice-field-label">
                    {f.label}
                    {mark}
                  </span>
                  {f.secret ? (
                    <input
                      id={id}
                      className="textin choice-input"
                      type="password"
                      value={fieldValues[fi] || ""}
                      disabled={!open || !onAnswer}
                      autoComplete="off"
                      onChange={(e) => setField(qi, fi, e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key !== "Enter" || e.nativeEvent.isComposing) {
                          return;
                        }
                        e.preventDefault();
                        enter();
                      }}
                    />
                  ) : (
                    <span className={"choice-typed" + (fileOk && fi === lastField ? " has-attach" : "")}>
                      <MentionField
                        id={id}
                        className="textin choice-input"
                        value={fieldValues[fi] || ""}
                        disabled={!open || !onAnswer}
                        agents={agents}
                        skip={asker}
                        onChange={(next) => setField(qi, fi, next)}
                        onEnter={enter}
                      />
                      {fileOk && fi === lastField ? attachButton(qi) : null}
                    </span>
                  )}
                  {need ? needLine("thread.choiceNeedFill") : null}
                </label>
              );
            })}
          </div>
        ) : null}
        {open && (files[qi] || []).length ? (
          <div className="choice-files">
            {files[qi].some((f) => f.image) ? (
              <AttachPhotos
                photos={files[qi]
                  .filter((f) => f.image)
                  .map((f) => ({ id: f.id, name: f.name, path: f.path, preview: f.preview || fileSrc(f.path) }))}
                onRemove={(id) => removeFile(qi, id)}
              />
            ) : null}
            {files[qi].some((f) => !f.image) ? (
              <div className="attach-row">
                {files[qi]
                  .filter((f) => !f.image)
                  .map((f) => (
                    <FileChip key={f.id} name={f.name} path={f.path} size={f.size} onOpen={() => showFile(f.path)} onRemove={() => removeFile(qi, f.id)} />
                  ))}
              </div>
            ) : null}
          </div>
        ) : null}
        {open && fileNotes[qi] ? <p className="field-hint mobile-error choice-file-note">{fileNotes[qi]}</p> : null}
        {!open && (q.answer_images || []).length ? <AnswerImages images={q.answer_images || []} onOpenFile={showFile} /> : null}
      </div>
    );
  }

  // What the whole card decides, over every step: the title, where the step
  // is in the stack, and the background once, under the title.
  function cardHead(position: string | null, withAbout: boolean) {
    const about = withAbout && card.state !== "closed" ? cardAbout : "";
    if (!cardTitle && !about) return null;
    return (
      <div className="choice-card-head">
        {cardTitle ? (
          <div className="choice-card-title-row">
            <div className="choice-card-title" title={cardTitle}>
              <strong>
                <TitleParts text={cardTitle} />
              </strong>
              {position ? <span className="choice-card-step"> · {position}</span> : null}
            </div>
          </div>
        ) : null}
        {about ? <MdBody className="choice-about md" text={about} agents={NO_AGENTS} /> : null}
      </div>
    );
  }

  // How much is still to be filled, beside the send button that waits on it.
  const leftNote = left ? (
    <small className={"choice-left" + (tried ? " is-bad" : "")}>{t(left === 1 ? "thread.choiceLeftOne" : "thread.choiceLeft", { n: left })}</small>
  ) : null;

  if (snoozed && onSnooze) {
    const title = (card.title || questions[0]?.header || questions[0]?.question || "").trim();
    const back = new Date(card.snoozed_until || 0);
    const when = snoozedWhen || snoozeWords(back, new Date(), locale);
    return (
      <div className="choice-card is-snoozed" ref={cardRef}>
        <div className="choice-head">
          <div className="choice-title">{title}</div>
          <span className="choice-later-tag" role="img" title={t("snooze.tag")} aria-label={t("snooze.tag")}>
            <Clock size={14} />
          </span>
        </div>
        <div className="choice-status is-quiet">
          <span className="choice-status-ico is-muted">
            <Clock size={14} />
          </span>
          <span className="choice-status-text">
            {t("snooze.until", { when })}
            <small>{t("snooze.untilSub")}</small>
          </span>
          <button
            type="button"
            ref={snoozeAnchor}
            className="choice-status-btn is-plain"
            onClick={() => setSnoozeOpen(true)}
          >
            {t("snooze.change")}
          </button>
          <button type="button" className="choice-status-btn" onClick={() => void Promise.resolve(onSnooze(null, "")).catch(() => undefined)}>
            {t("snooze.now")}
          </button>
        </div>
        {snoozeMenu}
      </div>
    );
  }

  function jumpToGap() {
    const first = path.find((qi) => missing(qi).length > 0);
    setTried(true);
    if (stacked && first !== undefined) go(first);
    setAttempt((n) => n + 1);
  }

  const closeDialog =
    askClose && pending && onAnswer ? (
      <CloseCardDialog
        cardId={card.id}
        onCancel={() => setAskClose(false)}
        onClose={(note) => {
          setAskClose(false);
          void send(picks, values, others, true, note);
        }}
      />
    ) : null;

  const emptyDialog =
    askEmpty && pending && onAnswer ? (
      <EmptyRequiredDialog
        onCancel={() => {
          setAskEmpty(false);
          jumpToGap();
        }}
        onSend={() => {
          setAskEmpty(false);
          void send(picks, values, chosenOthers, false);
        }}
      />
    ) : null;

  if (stacked) {
    const behind = Math.min(path.length - pos + (more ? 1 : 0), STACK_BEHIND);
    const summary = (
      <div className={"choice-q" + stepClass(questions.length)} key="summary" {...awayProps(questions.length)}>
        <div className="choice-head">
          <div className="choice-title">{t("thread.choiceSummary")}</div>
          <div className="choice-tools">{onAnswer ? closeButton : null}</div>
        </div>
        <div className="choice-summary">
          {path.map((qi) => {
            const q = questions[qi];
            const ok = done(qi);
            const gaps = missing(qi);
            // Left empty where it may be, it reads as the bot will get it.
            const leftEmpty = !ok && !gaps.length;
            // Answered in part: what is still to come is named after it.
            const unfilled = gaps.map((need) =>
              need === "pick"
                ? t("thread.choiceUnanswered")
                : `${q.fields![need].label}: ${t("thread.choiceUnanswered")}`,
            );
            return (
              <button
                type="button"
                key={q.question + qi}
                className={"choice-sum-row" + (gaps.length ? " is-missing" : "")}
                onClick={() => go(qi)}
              >
                <span className="choice-sum-q">{(q.header || q.question || "").trim()}</span>
                <span className="choice-sum-a">
                  {ok
                    ? [mentionText(answerSummary(q, picks[qi], values[qi], chosenOthers[qi]), named, labelGroups), ...unfilled]
                        .filter(Boolean)
                        .join(", ")
                    : leftEmpty
                      ? t("thread.choiceLeftEmpty")
                      : t("thread.choiceUnanswered")}
                </span>
              </button>
            );
          })}
        </div>
      </div>
    );
    return (
      <>
      <div className="choice-stack" data-behind={behind} onWheel={onStackWheel}>
        {Array.from({ length: behind }, (_, i) => (
          <div className="choice-layer" key={i} style={{ "--layer": i + 1 } as CSSProperties} />
        ))}
        <div
          className={"choice-card is-pending" + (handed ? " is-handed" : "") + (typing ? " is-typing" : "")}
          ref={cardRef}
          tabIndex={-1}
          onKeyDown={onCardKey}
          {...typingProps}
        >
          {fileInputEl}
          {cardHead(
            onSummary
              ? t("thread.choiceReview")
              : more
                ? t("thread.choiceCardStepMore", { n: pos + 1 })
                : t("thread.choiceCardStep", { n: pos + 1, total: path.length }),
            pos === 0,
          )}
          <div className="choice-steps" ref={stepsRef}>
            {path.map((qi) => renderQuestion(questions[qi], qi))}
            {summary}
          </div>
          {status}
          {byLine}
          {keysHint}
          {onAnswer ? (
            <div className="choice-foot is-steps">
              <button
                type="button"
                className="choice-step"
                disabled={pos <= 0}
                onClick={() => move(-1)}
              >
                <ChevronLeft size={14} />
                {t("thread.choicePrev")}
              </button>
              <div className="choice-dots">
                {/* One dot a question. The review page has none of its own: there
                    every dot is filled, as all the questions are behind. One with
                    something required still empty is not. */}
                {path.map((i, k) => (
                  <button
                    key={i}
                    type="button"
                    className={
                      "choice-dot" +
                      (i === step ? " is-here" : "") +
                      ((onSummary || done(i)) && !missing(i).length ? " is-done" : "") +
                      (needs(i).length ? " is-bad" : "") +
                      (fresh.includes(i) ? " is-new" : "")
                    }
                    aria-label={t("thread.choiceStep", { n: k + 1, total: path.length })}
                    aria-current={i === step ? "step" : undefined}
                    onClick={() => go(i)}
                  />
                ))}
                {more ? (
                  <span className="choice-dot is-maybe" role="img" title={t("thread.choiceMaybe")} aria-label={t("thread.choiceMaybe")} />
                ) : null}
              </div>
              {onSummary ? (
                <>
                  <button
                    type="button"
                    className="choice-submit"
                    disabled={!fieldsReady || handed}
                    onClick={submit}
                  >
                    {t(editing ? "thread.choiceResend" : "thread.choiceSubmit")}
                    {leftNote}
                  </button>
                </>
              ) : (
                <button
                  type="button"
                  className="choice-step is-next"
                  onClick={() => move(1)}
                >
                  {t(pos === path.length - 1 && !more ? "thread.choiceReview" : "thread.choiceNext")}
                  <ChevronRight size={14} />
                </button>
              )}
            </div>
          ) : null}
        </div>
        {viewerEl}
      </div>
      {closeDialog}
      {emptyDialog}
      {moreMenu}
      {snoozeMenu}
      </>
    );
  }

  // Kept around an answered card from the start, so it folds with a short
  // slide when its held answer goes on, not with a jump.
  const foldWrap = foldable && card.state === "answered";
  const foldTitle = cardTitle || (questions[0]?.header || questions[0]?.question || "").trim();
  const foldSaid = foldLine(questions, (q) => mentionText(plainAnswer(q), named, labelGroups));
  // The answer quoted, and in Korean the particle after it: ‘새로 짜기’로.
  const foldSummary =
    foldSaid.key === "thread.choiceFoldOne"
      ? t(foldSaid.key, {
          answer: locale === "ko" ? `‘${foldSaid.vars.answer}’${foldSaid.vars.with}` : `“${foldSaid.vars.answer}”`,
        })
      : t(foldSaid.key, foldSaid.vars as Record<string, number>);

  return (
    <>
    <div
      className={
        "choice-card is-" + card.state + (handed ? " is-handed" : "") + (typing ? " is-typing" : "") +
        (canFold ? " is-foldable" + (isFolded ? " is-folded" : "") : "")
      }
      ref={cardRef}
      style={capped ? { maxHeight: cap, minHeight: canFold ? undefined : cap, overflow: "hidden" } : undefined}
      tabIndex={open && onAnswer ? -1 : undefined}
      onKeyDown={onCardKey}
      {...typingProps}
    >
      {canFold ? (
        <button
          type="button"
          className="choice-fold"
          aria-expanded={!isFolded}
          onClick={() => {
            const next = !folded;
            foldedCards.set(card.id, next);
            setFolded(next);
            setCap(null);
          }}
        >
          <span className="choice-fold-ico">
            <Check size={13} />
          </span>
          <span className="choice-fold-title">{foldTitle}</span>
          {foldSummary ? <span className="choice-fold-sum">{foldSummary}</span> : null}
          <span className="choice-fold-chev">
            <ChevronDown size={14} />
          </span>
        </button>
      ) : null}
      <div className={foldWrap ? "choice-fold-body" : "choice-fold-plain"}>
      <div className={foldWrap ? "choice-fold-inner" : "choice-fold-plain"} inert={isFolded ? true : undefined}>
      {open ? fileInputEl : null}
      {cardHead(null, true)}
      {path.map((qi) => renderQuestion(questions[qi], qi))}
      {closedLine}
      {canFold && waiting ? null : status}
      {byLine}
      {keysHint}
      {open && onAnswer && !handed && (!instant || stuck) ? (
        <div className={"choice-foot" + (hasFields && questions.length > 1 ? " is-form" : "")}>
          <button
            type="button"
            className="choice-submit"
            disabled={!fieldsReady}
            onClick={submit}
          >
            {t(editing ? "thread.choiceResend" : hasFields && questions.length > 1 ? "thread.choiceContinue" : "thread.choiceSubmit")}
            {leftNote}
          </button>
        </div>
      ) : null}
      </div>
      </div>
      {canFold && (waiting || isFolded) ? <FoldTail show={waiting}>{status}</FoldTail> : null}
      {viewerEl}
    </div>
    {closeDialog}
    {emptyDialog}
    {moreMenu}
    {snoozeMenu}
    </>
  );
}

function Bubble({
  message: m,
  agents,
  selected,
  selectedKind,
  currentAgent,
  caret = false,
  onSelectAgent,
  onApprove,
  onAnswerChoice,
  onUndoAnswer,
  onSendHeldNow,
  onSnooze,
  onHandOff,
  answerWaiting = false,
  onCancel,
  onEdit,
  onSend,
  picked = false,
  queueAct,
  onReply,
  onJump,
  flash = false,
  faceId = null,
  cont = false,
  lookAtCaret = false,
}: {
  message: ChatMessage;
  agents: AgentInfo[];
  selected: string | null;
  selectedKind: Kind;
  currentAgent: AgentInfo | null;
  caret?: boolean;
  onSelectAgent?: (id: string) => void;
  onApprove?: (allow: boolean, always?: boolean) => void;
  onAnswerChoice?: (
    answers: string[][],
    values: string[][],
    others: string[],
    closed: boolean,
    attachments?: AnswerAttach[][],
    note?: string,
    spawn?: SpawnPick[],
  ) => void | Promise<void>;
  onUndoAnswer?: () => void | Promise<void>;
  onSendHeldNow?: () => void | Promise<void>;
  onSnooze?: (until: number | null, when: string) => void | Promise<void>;
  onHandOff?: (to: string, note: string) => void | Promise<void>;
  answerWaiting?: boolean;
  onCancel?: () => void;
  onEdit?: (text: string, replies: ReplyTarget[]) => void;
  onSend?: () => void;
  picked?: boolean;
  queueAct?: QueueAct;
  onReply?: (target: ReplyTarget) => void;
  onJump?: (id: string) => void;
  flash?: boolean;
  faceId?: string | null;
  cont?: boolean;
  lookAtCaret?: boolean;
}) {
  const t = useT();
  const labelOf = useBotLabel();
  const text =
    m.role === "assistant" ? stripCrewMarkers(m.text || "") : m.text || "";
  if (m.role !== "user") {
    const agent =
      agents.find((a) => a.id === m.from) ?? currentAgent ?? null;
    const self = selectedKind === "agent" && !!agent && agent.id === selected;
    return (
      <Incoming
        message={{ ...m, text }}
        agent={agent}
        who={displayWho(m.from, agent, t, labelOf)}
        agents={agents}
        caret={caret}
        openName={!self}
        showName={!self}
        showFace={!self || m.id === faceId}
        cont={cont}
        lookAtCaret={self && m.id === faceId && lookAtCaret}
        onSelectAgent={onSelectAgent}
        onApprove={onApprove}
        onAnswerChoice={onAnswerChoice}
        onUndoAnswer={onUndoAnswer}
        onSendHeldNow={onSendHeldNow}
        onSnooze={onSnooze}
        onHandOff={onHandOff}
        answerWaiting={answerWaiting}
        onReply={onReply}
        onJump={onJump}
        flash={flash}
      />
    );
  }
  const appearance = userLineAppearance(m);
  const queued = appearance === "waiting";
  // Drawn at once, before the daemon has it. Its row has no id to reply to yet.
  const sending = appearance === "sending";
  // Picked skills are drawn as chips; copied and quoted, each is its `/name`.
  const { replies, forwards, body } = splitReplies(markSkills(text, m.skills));
  const parts = splitBubbles(body);
  const media = parts.filter((part) => isMediaBlock(part));
  const prose = parts.filter((part) => !isMediaBlock(part)).join("\n\n");
  // A picture attached in this message hides its quote chip. Its words, if
  // any, move into the balloon. Marks with no words keep a count on the picture.
  const sent = sentRegions(replies, media.join("\n"));
  const hidden = new Set(sent.hidden);
  const shown = hidden.size ? replies.filter((_, i) => !hidden.has(i)) : replies;
  const badges = new Map(sent.badges.map((badge) => [badge.key, badge.count]));
  const noteCopy = regionCopy(sent.groups, t("thread.regionMarked"));
  // Inside the balloon when the reply is words only; a picture comes first.
  const quoteInside = !!shown.length && !media.length && !!(prose.trim() || forwards.length);
  // A forward with nothing written under it is copied and replied to as its own words.
  const words = plainSkills(prose).trim() || forwards.map((f) => f.text).join("\n\n");
  const cls =
    "bubble md" + (caret ? " streaming" : "") + (queued ? " queued" : "");
  return (
    <div
      className={
        "row me" +
        (queued ? " queued" : "") +
        (sending ? " sending" : "") +
        (flash ? " flash" : "") +
        (picked ? " queue-picked" : "")
      }
      aria-selected={picked || undefined}
      data-msg-id={m.id}
      data-reply-from={m.from || "user"}
      data-reply-who={t("thread.you")}
    >
      <div className="me-msg">
        {!quoteInside ? (
          <ReplyQuotes replies={shown} agents={agents} whoOf={quoteWho} onJump={onJump} alone marksAgent={currentAgent?.id} />
        ) : null}
        {media.length ? (
          <RegionBadgeContext.Provider value={badges}>
            <MediaRow
              id={m.id}
              ts={m.ts}
              parts={media}
              baseDir={workDir(currentAgent)}
              onReply={sending ? undefined : onReply}
            >
              {media.map((part, i) => (
                <MdBody
                  key={m.id + "-media-" + i}
                  className="md"
                  text={part}
                  agents={agents}
                  onMention={onSelectAgent}
                  baseDir={workDir(currentAgent)}
                  albumKey={mediaKey(m.id, i)}
                  marksAgent={currentAgent?.id}
                />
              ))}
            </MediaRow>
          </RegionBadgeContext.Provider>
        ) : null}
        {prose.trim() || sent.groups.length || forwards.length ? (
          <div className="bubble-row">
            <MdBody
              className={cls}
              text={prose}
              agents={agents}
              onMention={onSelectAgent}
              baseDir={workDir(currentAgent)}
              albumKey={proseKey(m.id)}
              skills={m.skills}
              marksAgent={currentAgent?.id}
              lead={
                quoteInside || sent.groups.length || forwards.length ? (
                  <>
                    {quoteInside ? (
                      <ReplyQuotes replies={shown} agents={agents} whoOf={quoteWho} onJump={onJump} marksAgent={currentAgent?.id} />
                    ) : null}
                    {forwards.map((forward, i) => (
                      <ForwardCard key={i} forward={forward} baseDir={workDir(currentAgent)} remote={!!currentAgent?.remote} />
                    ))}
                    {sent.groups.length ? (
                      <RegionNotes groups={sent.groups} beforeComment={!!prose.trim()} agent={currentAgent?.id} messageId={m.id} />
                    ) : null}
                  </>
                ) : undefined
              }
            />
            <BookmarkMark id={m.id} />
            <MsgActions
              id={m.id}
              copy={[noteCopy, words].filter(Boolean).join("\n\n")}
              ts={m.ts}
              onReply={
                onReply && !sending
                  ? () => onReply(makeReply({ ...m, text: words || noteCopy }, agents, t))
                  : undefined
              }
            />
          </div>
        ) : null}
        <ForwardedTo id={m.id} />
        {queued ? (
          <QueueWait
            act={queueAct}
            onCancel={onCancel}
            onSend={onSend}
            onEdit={
              onEdit
                ? () =>
                    onEdit(
                      body,
                      groupPictureReplies(replies).map((reply) => ({
                        id: reply.id,
                        from: reply.from,
                        who: quoteWho(reply.from, agents, t),
                        text: reply.snippet,
                        regions: reply.regions,
                        partial: reply.partial,
                        refs: reply.refs,
                      })),
                    )
                : undefined
            }
          />
        ) : null}
      </div>
    </div>
  );
}

/**
 * A message's pictures, drawn as one with the buttons of a balloon: its time,
 * a reply to all of them, and on a bot's reply its thumbs. A right click on
 * one picture replies to that one (FileMenu).
 */
function MediaRow({
  id,
  ts,
  parts,
  defs,
  baseDir,
  onReply,
  rate,
  mark,
  children,
}: {
  id: string;
  ts: number;
  /** The group's blocks, and what their pictures are read against. */
  parts: string[];
  defs?: string;
  baseDir?: string;
  onReply?: (target: ReplyTarget) => void;
  rate?: ReactNode;
  mark?: ReactNode;
  children: ReactNode;
}) {
  const row = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = row.current;
    if (!el || !onReply) return;
    pictureRows.set(el, {
      reply: (path) => onReply(pictureTarget([path])),
      bookmark: (path) => one.current(path),
    });
    return () => void pictureRows.delete(el);
  }, [onReply]);
  const pictures = () => parts.flatMap((part) => pictureRefs(part, defs, baseDir));
  // A group of clips only has nothing to quote or keep. Reading it parses
  // markdown, so only new content does it, not each redraw of a long chat.
  const words = parts.join("\n\n");
  const can = !!onReply;
  const kept = useMemo(
    () => (can ? parts.flatMap((part) => pictureSources(part, defs, baseDir)) : []),
    [can, words, defs, baseDir],
  );
  const some = kept.length > 0;
  const bookmark = useBookmark(id, kept);
  // Read as the menu opens, so the row's registration does not follow every change.
  const one = useRef<PictureRow["bookmark"]>(() => null);
  one.current = (path) => {
    const written = parts.map((part) => pictureSource(path, part, defs, baseDir)).find(Boolean);
    if (!bookmark || !written) return null;
    const on = bookmark.has(written);
    return { on, toggle: () => bookmark.set(!on, false, written) };
  };
  // One mark for the row when all are kept; else each kept picture wears its
  // own, and stays so while a press on one of them moves.
  const whole = kept.length < 2 || !!bookmark?.moving || (!!bookmark?.on && !bookmark.oneMoving);
  return (
    <div className="bubble-row media-row has-actions" ref={row}>
      <div className="msg-media">
        <ShotMarks.Provider value={bookmark ? { id, each: !whole } : null}>{children}</ShotMarks.Provider>
      </div>
      {some && whole ? <BookmarkMark id={id} pictures={kept} /> : null}
      <MsgActions
        id={id}
        pictures={kept}
        ts={ts}
        onReply={
          some && onReply
            ? () => {
                const refs = pictures();
                if (refs.length) onReply(pictureTarget(refs));
              }
            : undefined
        }
        rate={rate}
      />
      {mark}
    </div>
  );
}

const QUEUE_ACT_TEXT = {
  cancel: "thread.cancelling",
  send: "thread.sendingQueued",
  edit: "thread.savingQueued",
} as const;

function QueueWait({
  act,
  onCancel,
  onEdit,
  onSend,
}: {
  act?: QueueAct;
  onCancel?: () => void;
  onEdit?: () => void;
  onSend?: () => void;
}) {
  const t = useT();
  const text = t(act ? QUEUE_ACT_TEXT[act] : "thread.queueing");
  return (
    <div className="queue-wait" aria-label={text}>
      <span className="queue-wait-text" role="status">{text}</span>
      <span className="queue-dots" aria-hidden="true">
        <i />
        <i />
        <i />
      </span>
      {!act && onSend ? (
        <button type="button" className="queue-cancel" onClick={onSend}>
          {t("thread.sendQueued")}
        </button>
      ) : null}
      {!act && onEdit ? (
        <button type="button" className="queue-cancel" onClick={onEdit}>
          {t("thread.editQueued")}
        </button>
      ) : null}
      {!act && onCancel ? (
        <button type="button" className="queue-cancel" onClick={onCancel}>
          {t("thread.cancelQueued")}
        </button>
      ) : null}
    </div>
  );
}

function makeReply(m: ChatMessage, agents: AgentInfo[], t: TFn): ReplyTarget {
  const text = replyBody(m.text || "").trim();
  const agent = agents.find((a) => a.id === m.from) ?? null;
  const who =
    m.role === "user" || m.from === "user"
      ? t("thread.you")
      : displayWho(m.from, agent, t);
  return { id: m.id, from: m.from || "user", who, text };
}

function quoteWho(from: string, agents: AgentInfo[], t: TFn): string {
  const id = quoteFrom(from);
  if (!id) return t("thread.you");
  return displayWho(id, agents.find((a) => a.id === id) ?? null, t);
}

function NewFromHere() {
  const t = useT();
  return (
    <div className="thread-new" data-resume-divider role="separator">
      <span>{t("thread.newFromHere")}</span>
    </div>
  );
}

function ThreadTime({ ts, label }: { ts: number; label: string }) {
  return (
    <time className="thread-time" dateTime={new Date(ts).toISOString()}>
      {label}
    </time>
  );
}

/** When a message was written, at the start of its buttons. */
function MsgTime({ ts }: { ts: number }) {
  const { locale } = useLocale();
  const { day, time } = messageClockParts(ts, locale);
  return time ? (
    <time className="msg-time" dateTime={new Date(ts).toISOString()}>
      {day ? <span className="msg-time-day">{day}</span> : null}
      <span className="msg-time-clock">{time}</span>
    </time>
  ) : null;
}

export function MsgActions({
  copy,
  ts = 0,
  onReply,
  rate,
  id,
  pictures,
}: {
  /** The message, for its bookmark button. */
  id?: string;
  /** Set on a picture group: the button keeps these, not the words. */
  pictures?: string[];
  copy?: string;
  ts?: number;
  onReply?: () => void;
  /** 👍 👎 at the chip's end, on a finished bot reply. */
  rate?: ReactNode;
}) {
  if (!copy && !onReply && !rate) return null;
  return (
    <div className="msg-actions">
      <MsgTime ts={ts} />
      {copy ? <CopyButton text={copy} /> : null}
      {onReply ? <ReplyButton onClick={onReply} /> : null}
      {onReply && id ? <BookmarkButton id={id} pictures={pictures} /> : null}
      {rate}
      {onReply && id ? <ForwardButton id={id} /> : null}
    </div>
  );
}

function ReplyButton({ onClick }: { onClick: () => void }) {
  const t = useT();
  return (
    <button
      type="button"
      className="copy-btn reply-btn"
      title={t("thread.reply")}
      aria-label={t("thread.reply")}
      onClick={(e) => {
        e.stopPropagation();
        onClick();
      }}
    >
      <Reply size={13} />
    </button>
  );
}

function isCrewMarkerLine(line: string): boolean {
  const t = line.trim();
  return /^\[crew (from:[^\]]+|routine:[^\]]+|channel:[^\]]+|system)\]$/.test(t);
}

function stripCrewMarkers(text: string): string {
  return text
    .split("\n")
    .filter((line) => !isCrewMarkerLine(line))
    .join("\n")
    .trim();
}

function isEnvelopeEcho(raw: string, prev: ChatMessage | undefined): boolean {
  if (!/\[crew (from:|routine:|channel:|system)/.test(raw)) return false;
  const text = stripCrewMarkers(raw);
  if (!text) return true;
  if (!prev || (prev.role !== "user" && prev.role !== "system")) return false;
  const src = (prev.text || "").trim();
  if (!src) return false;
  return text
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean)
    .every((line) => line === src);
}

function isPlainEcho(raw: string, messages: ChatMessage[], index: number): boolean {
  const text = stripCrewMarkers(raw);
  if (!text) return false;
  for (let i = index - 1; i >= 0; i--) {
    const prev = messages[i];
    if (prev.role === "user" || prev.role === "system") {
      return text === (prev.text || "").trim();
    }
  }
  return false;
}

function displayText(m: ChatMessage): string {
  return stripCrewMarkers(m.text || "");
}

/**
 * The bot to show beside the thread when this chat has only side chats: the
 * one whose run holds `hit`, else the one it spoke with last. `null` once
 * the reader has a conversation here.
 */
export function sideOnlyPeer(
  messages: ChatMessage[],
  agents: AgentInfo[],
  hit: string | null = null,
  selfId: string | null = null,
): string | null {
  const rows = threadRows(visibleMessages(messages, false, selfId), agents);
  if (rows.some((row) => row.kind === "msg" || row.kind === "files" || row.kind === "subs")) return null;
  let peer: string | null = null;
  for (const row of rows) {
    if (row.kind !== "notes") continue;
    for (const m of row.msgs) {
      const id = runPeer(m, agents);
      if (!id || id.startsWith("#")) continue;
      if (m.id === hit) return id;
      peer = id;
    }
  }
  return peer;
}

function visibleMessages(
  messages: ChatMessage[],
  showTools: boolean,
  selfId: string | null = null,
): ChatMessage[] {
  const notes = closeNotes(messages);
  const shown = messages.filter((m, i) => {
    if (isSelfMentionDelivery(m, selfId)) return false;
    // A card's close shows on the card, with any words left on it. While the
    // close still waits in the bot's line it stays there too, to change or
    // take back.
    if (notes.rows.has(m.id) && !m.queued) return false;
    // A card's answer waiting in the bot's line shows on the card ("waiting",
    // with Edit), not as a bubble of the user's. Once sent it is AnswerLine.
    if (m.answer && m.queued && m.role === "user") return false;
    if (m.kind === "tool") return showTools;
    // An older chat's "compacted" line. A compact now shows only while it runs.
    if (m.kind === "compact") return false;
    if (m.role !== "assistant") return true;
    const raw = m.text || "";
    if (isEnvelopeEcho(raw, messages[i - 1])) return false;
    if (isPlainEcho(raw, messages, i)) return false;
    // A card has no words of its own.
    return stripCrewMarkers(raw).length > 0 || !!m.choice || !!m.secret;
  });
  if (!notes.cards.size) return shown;
  return shown.map((m) => {
    const note = m.choice ? notes.cards.get(m.choice.id) : undefined;
    return note && m.choice ? { ...m, choice: { ...m.choice, close_note: note } } : m;
  });
}

/**
 * The lines that carried the user's close of a question card, which its last
 * line now says, and the words they left on it by card id. A close without
 * words points at the answer line instead, which is no note. The account card
 * keeps its own look.
 */
function closeNotes(messages: ChatMessage[]): { rows: Set<string>; cards: Map<string, string> } {
  const rows = new Set<string>();
  const cards = new Map<string, string>();
  let byId: Map<string, ChatMessage> | null = null;
  for (const m of messages) {
    const card = m.choice;
    if (!card?.closed_by_user || !card.close_row || card.account) continue;
    byId ??= new Map(messages.map((row) => [row.id, row]));
    const row = byId.get(card.close_row);
    if (!row) continue;
    // The card's last line says it was closed, so the line that carried the
    // close goes either way; only words left on it are a note.
    rows.add(row.id);
    const text = (row.text || "").trim();
    if (!row.answer && text) cards.set(card.id, text);
  }
  return { rows, cards };
}

/**
 * Files a bot showed with `crew show`, one after another: one card, a line
 * each. They opened beside the chat as tabs; a line opens its tab again, and
 * the one the panel shows says so.
 */
function FileGroup({ msgs, flashId }: { msgs: ChatMessage[]; flashId?: string | null }) {
  const t = useT();
  const files = useFileOpen();
  const targets = msgs.map((m) => parseFileRef(m.text || ""));
  // In the bot's column, past the empty spot its face takes, like its bubbles.
  return (
    <div className="row them" data-msg-id={msgs[0].id}>
      <div className="msg-avatar" aria-hidden="true" />
      <div className={"file-card" + (msgs.some((m) => m.id === flashId) ? " flash" : "")}>
        {msgs.map((m, i) => {
          const target = targets[i];
          const { name, dir } = splitFilePath(target.path);
          const open = sameFile(files?.current, target);
          return (
            <button
              key={m.id}
              type="button"
              className={"file-card-row" + (open ? " open" : "")}
              data-msg-id={m.id}
              title={target.path}
              {...fileAttrs(target)}
              disabled={!files}
              onClick={() => files?.open(target, targets)}
            >
              <FileText className="file-card-icon" size={16} />
              <span className="file-card-text">
                <span className="file-card-name">
                  {name}
                  {target.line ? <span className="file-line">:{target.line}</span> : null}
                </span>
                {dir ? (
                  <span className="file-card-dir">
                    <bdi>{dir}</bdi>
                  </span>
                ) : null}
              </span>
              <span className="file-card-action">{open ? t("file.shown") : t("file.show")}</span>
            </button>
          );
        })}
      </div>
    </div>
  );
}
