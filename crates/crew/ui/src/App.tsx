import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { UpdateBanner } from "./components/UpdateBanner";
import { ChatHeader } from "./components/ChatHeader";
import { ChatThread, sideOnlyPeer } from "./components/ChatThread";
import { PeekRoom } from "./components/PeekRoom";
import { Composer, type ComposerHandle } from "./components/Composer";
import { CloneBotModal } from "./components/CloneBotModal";
import { TemplatesHost } from "./components/TemplatesHost";
import { UpdateConfirm } from "./components/UpdateConfirm";
import { canCarryChat } from "./cloneParts";
import { archiveSummary, itemKey } from "./groups";
import { ConfirmDialog } from "./components/ConfirmDialog";
import { ContextMenu, type MenuEntry } from "./components/ContextMenu";
import { AgentPane } from "./components/AgentPane";
import { ConnectionBanner } from "./components/ConnectionBanner";
import { NewBotModal } from "./components/NewBotModal";
import { NewGroupModal } from "./components/NewGroupModal";
import { RemoteAddModal } from "./components/RemoteAddModal";
import { GroupSettingsModal } from "./components/GroupSettingsModal";
import { SettingsPane } from "./components/SettingsPane";
import { SkillsPane } from "./components/SkillsPane";
import { ShortcutHelp } from "./components/ShortcutHelp";
import { QuickSwitcher } from "./components/QuickSwitcher";
import { loadRecent, pushRecent, saveRecent } from "./quickSwitch";
import { Sidebar } from "./components/Sidebar";
import { HeldStrip } from "./components/HeldStrip";
import { Island } from "./components/Island";
import { RestSendDialog } from "./components/RestSendDialog";
import {
  adjacentChat,
  chatOrder,
  chatSlots,
  loadRemoteFolds,
  loadRemoteLayout,
  representing,
} from "./remote";
import { copyText } from "./components/CopyButton";
import { useT } from "./LocaleContext";
import { BotLabelProvider } from "./BotLabelContext";
import {
  closeFileTab,
  FileOpenContext,
  fileRun,
  fileSeenKey,
  fileTabs,
  freshFileRow,
  parseFileRef,
  type FileTarget,
} from "./fileRef";
import { FileView } from "./components/FileView";
import { LeadGroupPane } from "./components/LeadGroupPane";
import {
  dropLeadKept,
  groupBots,
  ledGroup,
  shownLeadGroup,
  toggleLeadKept,
  type LeadKept,
} from "./leadGroup";
import { keepPanels, restorePanels, type PanelsKept } from "./panelsKept";
import {
  dropPaneWidth,
  PaneWidthContext,
  setPaneWidth,
  type PaneWidth,
  type PaneWidths,
} from "./paneWidth";
import { X } from "./icons";
import type { TFn } from "./i18n";
import { jumpTarget } from "./island";
import { focusComposerOnTab, isTypingTarget, shortcutId, tabPlace } from "./shortcuts";
import { fileViewTakesKey } from "./fileFind";
import { FileMenu } from "./components/FileMenu";
import { isWeb } from "./web";
import { onOpenChat } from "./webPush";
import { popoverIsOpen } from "./usePopover";
import {
  applyTheme,
  loadThemePref,
  saveThemePref,
  type ThemePref,
} from "./theme";
import { loadChatWidth, saveChatWidth } from "./chatWidth";
import { loadDelivery, saveDelivery, useReplyFlow } from "./deliveryPref";
import { loadShowTools, saveShowTools } from "./tools";
import { waitingEdit, waitingIds } from "./queuePick";
import { publishCaret } from "./caretPoint";
import { stopTurn } from "./sendGate";
import { useCrew } from "./useCrew";
import { botsAtWork, useUpdater } from "./updater";
import { api } from "./api";
import { escapeLayerOpen } from "./escapeLayer";
import { watchHoldsSend } from "./watchView";
import { AskHoldDialog, type AskPick } from "./components/AskHoldDialog";
import { openQuestionIds, questionFocusTarget } from "./questionJump";
import { loadAiList } from "./aiListSync";
import {
  alsoShown,
  closeSlot,
  dropInto,
  dropSide,
  openSlot,
  openSplit,
  placeOpen,
  prunePanes,
  type DropSide,
  type Slot,
  type Split,
  type SplitDir,
} from "./split";
import { usePaneMessages } from "./usePaneMessages";
import {
  EDGE_PX,
  installLongPress,
  installSwipeReply,
  installTapActions,
  railSwipe,
  useMobile,
  useTouch,
  watchViewport,
} from "./mobile";
import type { AgentInfo } from "./types";

export function App() {
  const t = useT();
  const crew = useCrew();
  const crewRef = useRef(crew);
  crewRef.current = crew;
  // A web notification tapped while the app is open: its chat comes forward.
  useEffect(() => (isWeb() ? onOpenChat((chat) => crewRef.current.selectAgent(chat)) : undefined), []);
  // The Mac's window says whether it is in front, so a phone stays quiet
  // about what the user is already looking at here.
  useEffect(() => {
    if (isWeb()) return;
    const report = () =>
      void api
        .setWindowActive(document.visibilityState === "visible" && document.hasFocus())
        .catch(() => null);
    report();
    window.addEventListener("focus", report);
    window.addEventListener("blur", report);
    document.addEventListener("visibilitychange", report);
    return () => {
      window.removeEventListener("focus", report);
      window.removeEventListener("blur", report);
      document.removeEventListener("visibilitychange", report);
      void api.setWindowActive(false).catch(() => null);
    };
  }, []);
  // A phone: the rail is a drawer over the chat, and a chosen chat shuts it.
  const mobile = useMobile();
  const [railOpen, setRailOpen] = useState(false);
  const railOpenRef = useRef(railOpen);
  railOpenRef.current = railOpen;
  useEffect(() => {
    if (mobile) setRailOpen(!crew.selected);
  }, [mobile, crew.selected]);
  useEffect(() => {
    if (!mobile) return;
    // The web page watches the viewport from main.tsx at any width.
    const unwatch = isWeb() ? () => {} : watchViewport();
    // A swipe right from the left edge opens the rail; left on it shuts it.
    let swipe: { kind: "open" | "close"; x: number; y: number } | null = null;
    const onStart = (e: TouchEvent) => {
      const t = e.touches[0];
      swipe = null;
      if (!t || e.touches.length !== 1) return;
      const onRail = e.target instanceof Element && !!e.target.closest(".app > aside");
      if (railOpenRef.current && onRail) swipe = { kind: "close", x: t.clientX, y: t.clientY };
      else if (!railOpenRef.current && t.clientX <= EDGE_PX) swipe = { kind: "open", x: t.clientX, y: t.clientY };
    };
    const onEnd = (e: TouchEvent) => {
      const t = e.changedTouches[0];
      if (!swipe || !t) return;
      if (railSwipe(swipe.kind, t.clientX - swipe.x, t.clientY - swipe.y)) {
        setRailOpen(swipe.kind === "open");
      }
      swipe = null;
    };
    document.addEventListener("touchstart", onStart, { passive: true });
    document.addEventListener("touchend", onEnd, { passive: true });
    return () => {
      unwatch();
      
      document.removeEventListener("touchstart", onStart);
      document.removeEventListener("touchend", onEnd);
    };
  }, [mobile]);
  // On any touch screen, an unfolded phone or a tablet too: a held rail row
  // opens its menu, a balloon swiped right to left starts a reply, and a
  // tapped balloon shows its time, copy and reply. Holding a balloon is left
  // to the system, which selects its text.
  const touch = useTouch();
  useEffect(() => {
    if (!touch) return;
    const off = [installLongPress(), installSwipeReply(), installTapActions()];
    return () => off.forEach((stop) => stop());
  }, [touch]);
  const [renameId, setRenameId] = useState<string | null>(null);
  // A bot whose name its menu asked to edit, in its own sidebar row.
  const [renameBot, setRenameBot] = useState<string | null>(null);
  const [drafting, setDrafting] = useState<string[]>([]);
  const [helpOpen, setHelpOpen] = useState(false);
  // ⌘K: the bot switcher.
  const [switchOpen, setSwitchOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [skillsOpen, setSkillsOpen] = useState(false);
  const [templatesOpen, setTemplatesOpen] = useState(false);
  /** Bots an update would cut short, while asking whether to go on. */
  const [updateAsk, setUpdateAsk] = useState(0);
  // Asked from settings, so it is drawn over them and Escape shuts it first.
  // The alias outlives the dialog, so its title holds while it fades out.
  const [leaveOpen, setLeaveOpen] = useState(false);
  const [leaveAlias, setLeaveAlias] = useState("");
  const [theme, setTheme] = useState<ThemePref>(loadThemePref);
  const [showTools, setShowTools] = useState(loadShowTools);
  const [chatWidth, setChatWidth] = useState(loadChatWidth);
  const [delivery, setDelivery] = useState(loadDelivery);
  const replyFlowing = useReplyFlow(crew.messages, crew.selected ?? "");
  const [jumpSeq, setJumpSeq] = useState(0);
  const [queuePick, setQueuePick] = useState<string | null>(null);
  const waiting = useMemo(() => waitingIds(crew.messages), [crew.messages]);
  // A send while the bot waits on a question asks first; `agent` is the chat it was in.
  // `busy` while "send anyway" closes the questions: the dialog stays up and
  // holds the keys until the send goes.
  const [askHold, setAskHold] = useState<{
    agent: string;
    resolve: (pick: AskPick) => void;
    busy?: boolean;
  } | null>(null);
  const askHoldRef = useRef(askHold);
  askHoldRef.current = askHold;
  const openAsks = useMemo(
    () =>
      crew.selectedKind === "agent" && crew.selected && crew.messagesFor === crew.selected
        ? openQuestionIds(crew.messages)
        : [],
    [crew.selectedKind, crew.selected, crew.messagesFor, crew.messages],
  );
  // `focus` is the run that was clicked, flashed where it sits; the panel
  // opens at the bottom. A search hit is opened on instead (`openAtFocus`).
  const [peek, setPeek] = useState<{
    peer: string;
    focus: string[];
    openAtFocus?: boolean;
  } | null>(null);
  const updater = useUpdater();
  const renamingId = crew.pendingRenameId || renameId;
  const searchRef = useRef<HTMLInputElement>(null);
  const composerRef = useRef<ComposerHandle>(null);
  const peekOpen = !!(peek && crew.currentAgent);
  // Files beside the chat take the panel's place; one or the other is open.
  // `list` is the files shown together, one tab each; `at` is the one shown.
  const [file, setFile] = useState<{ list: FileTarget[]; at: number } | null>(null);
  const fileOpen = !!(file && crew.currentAgent);
  // A group's bots beside its lead's chat, the third thing that panel holds.
  // Kept for each lead the user opened it on until they close it, so it is
  // there again when that chat is. A file or a side chat takes its place
  // meanwhile and gives it back when it closes.
  const [leadKept, setLeadKept] = useState<LeadKept>({});
  const paneGroup =
    crew.selectedKind === "agent"
      ? shownLeadGroup(leadKept, crew.groups, crew.selected, !!file || !!peek)
      : null;
  // The width each bot's panel was dragged to, until the user closes that
  // panel. Another chat, another file or a smaller window does not drop it.
  const [paneWidths, setPaneWidths] = useState<PaneWidths>({});
  const widthBot = crew.selectedKind === "agent" ? crew.selected : null;
  const paneWidth = useMemo<PaneWidth | null>(
    () =>
      widthBot
        ? {
            bot: widthBot,
            width: paneWidths[widthBot] ?? null,
            set: (px) => setPaneWidths((w) => setPaneWidth(w, widthBot, px)),
          }
        : null,
    [widthBot, paneWidths],
  );
  const closing = useRef<{ bot: string | null; leadBehind: boolean }>({ bot: null, leadBehind: false });
  closing.current = {
    bot: widthBot,
    leadBehind: !!(widthBot && shownLeadGroup(leadKept, crew.groups, widthBot, false)),
  };
  /** The user closed a file or a side chat. With no group pane under it, the panel is gone, and its width with it. */
  const forgetPaneWidth = useCallback(() => {
    const { bot, leadBehind } = closing.current;
    if (bot && !leadBehind) setPaneWidths((w) => dropPaneWidth(w, bot));
  }, []);
  const leadOpen = !!(paneGroup && crew.currentAgent);
  const leadPane = leadOpen ? crew.selected : null;
  const current = file ? file.list[file.at] ?? null : null;
  // The file rows each chat had when it was first loaded. One that arrives
  // after is a bot running `crew show` now, and opens.
  const seenFiles = useRef(new Map<string, Set<string>>());
  const openFile = useCallback((target: FileTarget, group?: FileTarget[]) => {
    setPeek(null);
    setFile(fileTabs(group?.length ? group : [target], target));
  }, []);
  const fileCtx = useMemo(() => ({ open: openFile, current }), [openFile, current]);
  const autoFor = useRef<string | null>(null);
  const hitFor = useRef<string | null>(null);

  // The chat split in two. The open chat is one half and has the composer;
  // the other half shows its own bot until it is clicked.
  const [split, setSplit] = useState<Split | null>(null);
  const openId = crew.selectedKind === "agent" ? crew.selected : null;
  // What the effect below is about to store, so no frame shows the old half.
  // A phone has room for one chat: the split stays stored, not shown.
  const view = useMemo(
    () => (mobile ? null : placeOpen(split, openId)),
    [split, openId, mobile],
  );
  const viewRef = useRef(view);
  viewRef.current = view;
  useEffect(() => {
    setSplit((cur) => placeOpen(cur, openId));
  }, [openId]);
  useEffect(() => {
    if (!crew.agents.length) return;
    const live = new Set(crew.agents.map((a) => a.id));
    setSplit((cur) => prunePanes(cur, live));
  }, [crew.agents]);
  const active = view ? openSlot(view, openId) : null;
  const splitShown = useMemo(() => alsoShown(view, openId), [view, openId]);
  // Bot ids top to bottom as the sidebar stacks them, for the ⌘K list.
  const switchOrderIds = useMemo(
    () =>
      switchOpen
        ? chatOrder(
            { groups: crew.groups, ungrouped: crew.ungrouped, order: crew.order },
            crew.agents,
            crew.remotes,
            loadRemoteFolds(),
            loadRemoteLayout(),
          ).map((row) => row.id)
        : [],
    [switchOpen, crew.groups, crew.ungrouped, crew.order, crew.agents, crew.remotes],
  );
  // Chats opened, newest first, for the ⌘K list.
  const [recent, setRecent] = useState<string[]>(loadRecent);
  useEffect(() => {
    if (!openId) return;
    setRecent((cur) => {
      if (cur[0] === openId) return cur;
      const next = pushRecent(cur, openId);
      saveRecent(next);
      return next;
    });
  }, [openId]);
  const closeTemplates = useCallback(() => setTemplatesOpen(false), []);
  /** An update restarts Crew: with bots at work, ask once first. */
  function askInstall() {
    const bots = botsAtWork(crew.agents);
    if (bots > 0) setUpdateAsk(bots);
    else void updater.install();
  }
  const cloneSource = crew.cloneId
    ? crew.agents.find((a) => a.id === crew.cloneId) ?? null
    : null;
  const slotIds: [string | null, string | null] = view ? view.panes : [openId, null];
  const slotAgents = slotIds.map((id) =>
    id ? crew.agents.find((a) => a.id === id) ?? null : null,
  ) as [AgentInfo | null, AgentInfo | null];
  const liveRows = openId && crew.messagesFor === openId ? crew.messages : null;
  const rows0 = usePaneMessages(
    view ? slotIds[0] : null,
    active === 0 ? liveRows : null,
    paneHot(slotAgents[0]),
  );
  const rows1 = usePaneMessages(
    view ? slotIds[1] : null,
    active === 1 ? liveRows : null,
    paneHot(slotAgents[1]),
  );
  // Where each half was scrolled. The open half's is the crew's own.
  const [paneStick, setPaneStick] = useState<[boolean, boolean]>([true, true]);
  useEffect(() => {
    if (active === null) return;
    setPaneStick((cur) => {
      if (cur[active] === crew.stick) return cur;
      const next: [boolean, boolean] = [...cur];
      next[active] = crew.stick;
      return next;
    });
  }, [active, crew.stick]);
  const [dropHint, setDropHint] = useState<DropSide | null>(null);
  const mainRef = useRef<HTMLElement>(null);

  function splitChat(dir: SplitDir) {
    setSplit((cur) => openSplit(placeOpen(cur, openId), dir, openId));
  }

  function unsplit() {
    setSplit(null);
  }

  /**
   * A click on a half: the next pick lands there, and its bot becomes the open
   * chat. `type` puts the caret in the composer, as a click on its stand-in does.
   */
  function focusSlot(slot: Slot, type = false) {
    const cur = viewRef.current;
    if (!cur) return;
    const id = cur.panes[slot];
    if (cur.target !== slot) setSplit({ ...cur, target: slot });
    const c = crewRef.current;
    if (id && id !== c.selected) {
      c.selectAgent(id, null, type);
      c.setStick(paneStick[slot]);
    }
  }

  function closeHalf(slot: Slot) {
    const cur = viewRef.current;
    if (!cur) return;
    const { keep } = closeSlot(cur, slot);
    setSplit(null);
    const c = crewRef.current;
    if (keep && keep !== c.selected) c.selectAgent(keep);
  }

  function chatSide(x: number, y: number): DropSide | null {
    const el = mainRef.current;
    if (!el) return null;
    const r = el.getBoundingClientRect();
    if (x < r.left || x > r.right || y < r.top || y > r.bottom) return null;
    return dropSide(x, y, r);
  }

  function onChatDrag(id: string | null, x: number, y: number, drop: boolean) {
    const side = id ? chatSide(x, y) : null;
    if (!drop) {
      setDropHint((cur) =>
        cur && side && cur.dir === side.dir && cur.slot === side.slot ? cur : side,
      );
      return;
    }
    setDropHint(null);
    if (!id || !side) return;
    const c = crewRef.current;
    const open = c.selectedKind === "agent" ? c.selected : null;
    setSplit(dropInto(viewRef.current, id, side, open));
    if (id !== open) c.selectAgent(id);
  }

  const splitCommand = useRef<(cmd: string) => void>(() => undefined);
  splitCommand.current = (cmd: string) => {
    if (cmd === "row" || cmd === "col") splitChat(cmd);
    else if (cmd === "close") unsplit();
  };
  useEffect(() => {
    let off: (() => void) | null = null;
    let gone = false;
    import("@tauri-apps/api/event")
      .then(({ listen }) => listen<string>("split", (e) => splitCommand.current(e.payload)))
      .then((stop) => {
        if (gone) stop();
        else off = stop;
      })
      .catch(() => undefined);
    return () => {
      gone = true;
      off?.();
    };
  }, []);

  useEffect(() => {
    setQueuePick(null);
  }, [crew.selected]);

  useEffect(() => {
    if (queuePick && !waiting.includes(queuePick)) setQueuePick(null);
  }, [queuePick, waiting]);

  function finishRename() {
    crew.clearPendingRename();
    setRenameId(null);
  }

  // The default AI moved into a list the daemon reads when a bot's own AI
  // is out of its limit. The old single default moves in once.
  useEffect(() => {
    void loadAiList().catch(() => {});
  }, []);

  useEffect(() => {
    void updater.init();
    void updater.check();
    const interval = window.setInterval(
      () => void updater.check(),
      24 * 60 * 60 * 1000,
    );
    return () => window.clearInterval(interval);
  }, []);

  // Layout effects, in this order: a switch shuts the panel before the next
  // one opens, with no frame painted between. A file or a side chat the user
  // left open comes back with that chat, at the same width (`paneWidths`),
  // until they close it. The group pane is the lead's to keep the same way.
  // `file` and `peek` here are still the ones of the chat just left.
  const panelsKept = useRef<PanelsKept>(new Map());
  const panelsOf = useRef<{ bot: string | null }>({ bot: null });
  useLayoutEffect(() => {
    const left = panelsOf.current.bot;
    if (left) panelsKept.current = keepPanels(panelsKept.current, left, { file, peek });
    const bot = crew.selectedKind === "agent" ? crew.selected : null;
    panelsOf.current = { bot };
    const back = restorePanels(panelsKept.current, bot, (id) => crew.agents.some((a) => a.id === id));
    setFile(back.file);
    setPeek(back.peek);
    autoFor.current = null;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [crew.selected, crew.selectedKind]);

  useEffect(() => {
    const chat = crew.messagesFor;
    if (!chat) return;
    const files = crew.messages.filter((m) => m.kind === "file").map(fileSeenKey);
    const seen = seenFiles.current.get(chat);
    const fresh = freshFileRow(seen, crew.messages);
    seenFiles.current.set(chat, new Set([...(seen ?? []), ...files]));
    if (fresh) {
      const run = fileRun(crew.messages, fresh.id).map((m) => parseFileRef(m.text));
      openFile(parseFileRef(fresh.text), run);
    }
  }, [crew.messagesFor, crew.messages, openFile]);

  // A bot with only side chats opens its latest beside the empty thread, and
  // a search hit opens the one it is in. Once per pick, when that bot's own
  // messages land: a note arriving later must not pop it open mid-sentence.
  useLayoutEffect(() => {
    const sel = crew.selected;
    const hit = crew.highlightId;
    if (!sel || crew.messagesFor !== sel) return;
    if (!hit) hitFor.current = null;
    if (autoFor.current === sel && (!hit || hitFor.current === hit)) return;
    autoFor.current = sel;
    hitFor.current = hit;
    const peer = sideOnlyPeer(crew.messages, crew.agents, hit, crew.selected);
    if (peer) {
      setFile(null);
      setPeek({ peer, focus: hit ? [hit] : [], openAtFocus: !!hit });
    }
  }, [
    crew.selected,
    crew.messagesFor,
    crew.messages,
    crew.agents,
    crew.highlightId,
  ]);

  /** The questions still open in `agent`'s chat, when that chat is on screen. */
  function asksIn(agent: string): string[] {
    const c = crewRef.current;
    const here = c.selectedKind === "agent" && c.selected === agent;
    return here && c.messagesFor === agent ? openQuestionIds(c.messages) : [];
  }

  /**
   * "Send anyway" closes the questions before the send goes, so a bot that
   * cannot be cut into is not left asking. A bot that can is stopped by the
   * send, which closes them too.
   */
  async function closeAsks(agent: string, asks: string[]) {
    const c = crewRef.current;
    await Promise.all(
      asks.map((id) => c.answerChoice(agent, id, [], [], [], true, [], true).catch(() => undefined)),
    );
  }

  /** `skip` is ⌘Enter: send anyway, without the dialog. */
  async function holdForQuestion(agent: string, skip = false): Promise<AskPick> {
    if (skip) {
      await closeAsks(agent, asksIn(agent));
      return "send";
    }
    return new Promise((resolve) => setAskHold({ agent, resolve }));
  }

  /** Brings the question into view, with the keys on its first answer. */
  function goToQuestion(id: string) {
    crew.highlightMessage(id);
    let tries = 0;
    // The row may mount only after the thread scrolls to it.
    const step = () => {
      const card = document.querySelector(
        `[data-msg-id="${CSS.escape(id)}"] .choice-card.is-pending`,
      );
      const target = card ? questionFocusTarget(card) : null;
      if (target) {
        target.focus({ preventScroll: true });
        return;
      }
      if (++tries < 30) requestAnimationFrame(step);
      // Answered elsewhere, or never drawn: the keys go back to the draft.
      else composerRef.current?.focus();
    };
    requestAnimationFrame(step);
  }

  async function pickAsk(pick: AskPick) {
    const hold = askHoldRef.current;
    // The first pick decides; one already under way takes no other.
    if (!hold || hold.busy) return;
    const asks = asksIn(hold.agent);
    if (pick === "send") {
      const busy = { ...hold, busy: true };
      askHoldRef.current = busy;
      setAskHold(busy);
      await closeAsks(hold.agent, asks);
    }
    askHoldRef.current = null;
    setAskHold(null);
    if (pick === "go") {
      const last = asks[asks.length - 1];
      // Answered or closed while the dialog was up: back to the draft.
      if (!last) {
        hold.resolve("cancel");
        return;
      }
      goToQuestion(last);
    }
    hold.resolve(pick);
  }

  function togglePeek(peer: string, focus: string[] = []) {
    if (peek && peek.peer === peer && peek.focus[0] === focus[0]) forgetPaneWidth();
    setFile(null);
    setPeek((cur) =>
      cur && cur.peer === peer && cur.focus[0] === focus[0]
        ? null
        : { peer, focus },
    );
  }

  useEffect(() => {
    applyTheme(theme);
    saveThemePref(theme);
    if (theme !== "system") return;
    const mq = window.matchMedia("(prefers-color-scheme: light)");
    const onChange = () => applyTheme("system");
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, [theme]);

  useEffect(() => {
    let current: boolean | null = null;
    let queued = false;
    const sync = () => {
      const open = escapeLayerOpen(document);
      if (open === current) return;
      current = open;
      void api.setEscapeLayer(open);
    };
    // After this turn's DOM writes, and before the next key.
    const schedule = () => {
      if (queued) return;
      queued = true;
      queueMicrotask(() => {
        queued = false;
        sync();
      });
    };
    schedule();
    const obs = new MutationObserver(schedule);
    obs.observe(document.documentElement, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ["class", "data-popover-open"],
    });
    return () => obs.disconnect();
  }, []);

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.isComposing) return;
      // The skills window handles its own Escape, and no shortcut should act
      // on the app hidden behind it. The question dialog takes its own keys too.
      if (skillsOpen || templatesOpen || askHoldRef.current) return;
      // The drawing pad takes its own keys (Esc, ⌘Z, its tools).
      if (document.querySelector(".draw-sheet")) return;
      // The switcher takes its own keys. ⌘K again shuts it.
      if (switchOpen) {
        if (shortcutId(e, true) === "quick-switch") {
          e.preventDefault();
          setSwitchOpen(false);
        }
        return;
      }
      if (updateAsk) {
        if (e.key === "Escape") {
          e.preventDefault();
          setUpdateAsk(0);
        }
        return;
      }
      if (leaveOpen) {
        if (e.key === "Escape") {
          e.preventDefault();
          setLeaveOpen(false);
        }
        return;
      }
      if ((settingsOpen || helpOpen) && e.key === "Escape" && popoverIsOpen()) return;
      if (settingsOpen && e.key === "Escape") {
        e.preventDefault();
        setSettingsOpen(false);
        return;
      }
      if (helpOpen && e.key === "Escape") {
        e.preventDefault();
        setHelpOpen(false);
        return;
      }
      const c = crewRef.current;
      if (c.confirmOpen) return;
      // The file panel finds in its file with ⌘F, ⌘G and Esc while the focus is in it.
      if (fileViewTakesKey(e)) return;
      // ⌘J focuses this same composer, caret at the end of the draft.
      // The active split half is the open chat, so this is that half's field.
      if (
        focusComposerOnTab(
          e,
          tabPlace(e.target),
          {
            web: isWeb(),
            composer:
              c.selectedKind === "agent" && !!c.selected && c.currentAgent?.headless === true,
            blocked: !!document.querySelector(
              ".modal.open, .overlay.open, .ctx.open, [data-popover-open]",
            ),
          },
          () => composerRef.current?.focus(),
        )
      ) {
        return;
      }
      const typing = isTypingTarget(e.target);
      // Esc on a question card (outside its text boxes) leaves it for the
      // composer; the card stays as it was. A side panel closes on the next Esc.
      if (
        e.key === "Escape" &&
        !typing &&
        !popoverIsOpen() &&
        e.target instanceof Element &&
        e.target.closest(".choice-card.is-pending") &&
        composerRef.current
      ) {
        e.preventDefault();
        composerRef.current.focus();
        return;
      }
      if ((peek || file || leadPane) && e.key === "Escape") {
        if (typing) return;
        e.preventDefault();
        // A file or side chat goes first; the group pane under it shows again.
        if (peek || file) {
          setPeek(null);
          setFile(null);
          forgetPaneWidth();
        } else if (leadPane) {
          closeLeadPane(leadPane);
        }
        return;
      }
      const id = shortcutId(e, typing);
      // The composer sends with ⌘⇧↩. Anywhere else the key keeps its own use.
      if (!id || id === "steer") return;
      if (helpOpen && id !== "help") return;
      e.preventDefault();
      if (id === "help") {
        setHelpOpen((open) => !open);
        return;
      }
      if (id === "settings") {
        setSettingsOpen((open) => !open);
        return;
      }
      if (settingsOpen) setSettingsOpen(false);
      if (id === "quick-switch") {
        setSwitchOpen(true);
        return;
      }
      if (id === "search") {
        searchRef.current?.focus();
        searchRef.current?.select();
        return;
      }
      if (id === "composer") {
        composerRef.current?.focus();
        return;
      }
      if (id === "island-go") {
        // The island's Go for the notice that most needs the user. It closes that bot's
        // notices, so the next press takes the next one. With none, nothing happens.
        const hit = jumpTarget(c.islands, new Set(c.agents.map((a) => a.id)));
        if (hit) openFromIsland(hit.botId);
        return;
      }
      if (id === "attach") {
        composerRef.current?.attach();
        return;
      }
      if (id === "new-bot") {
        c.openNewBot();
        return;
      }
      if (id === "quick-bot") {
        // A held key repeats. One press, one bot.
        if (!e.repeat) void c.createQuickBot();
        return;
      }
      if (id === "info") {
        if (c.selected) c.openInfo(c.selected);
        return;
      }
      if (id === "routines") {
        if (c.selectedKind === "agent" && c.selected) c.openRoutines(c.selected);
        return;
      }
      if (id === "stop") {
        stopTurn(() => void c.stopAgent());
        return;
      }
      if (id === "bottom") {
        setJumpSeq((n) => n + 1);
        return;
      }
      if (id === "split-row" || id === "split-col") {
        splitCommand.current(id === "split-row" ? "row" : "col");
        return;
      }
      if (id === "prev-chat" || id === "next-chat") {
        const nextId = adjacentChat(
          chatSlots(
            { groups: c.groups, ungrouped: c.ungrouped, order: c.order },
            c.agents,
            c.remotes,
            loadRemoteFolds(),
            loadRemoteLayout(),
          ),
          c.selectedKind === "agent" ? c.selected : null,
          id === "next-chat" ? "next" : "prev",
        );
        if (nextId) c.selectAgent(nextId);
        return;
      }
      if (id === "approve" || id === "deny") {
        const allow = id === "approve";
        const agent = c.currentAgent;
        const waiting =
          agent?.status === "blocked" &&
          c.messagesFor === agent.id &&
          c.messages.some((m) => m.approval === "pending");
        if (waiting && agent) void c.approveAgent(allow, agent.id);
      }
    }
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [helpOpen, settingsOpen, skillsOpen, templatesOpen, switchOpen, peek, file, leadPane, leaveOpen, updateAsk]);

  /**
   * The island's Go, by its button or ⌘G. The bot may already be open behind a
   * blurred window; either way this answers it. Reads the live crew, since the
   * key handler outlives the render it was made in.
   */
  function openFromIsland(id: string) {
    const c = crewRef.current;
    c.closeBotNotices(id);
    c.selectAgent(id);
  }

  function toggleLeadPane(id: string) {
    setPeek(null);
    setFile(null);
    setLeadKept((kept) => toggleLeadKept(kept, crew.groups, id, leadPane === id));
    if (leadPane === id) setPaneWidths((w) => dropPaneWidth(w, id));
  }

  function closeLeadPane(id: string) {
    setLeadKept((kept) => dropLeadKept(kept, id));
    setPaneWidths((w) => dropPaneWidth(w, id));
  }

  /** The header's group button, for a bot that leads its sidebar group. */
  function groupButton(id: string | null) {
    if (!id || !ledGroup(crew.groups, id)) return {};
    return {
      onOpenGroup: () => toggleLeadPane(id),
      groupOpen: leadOpen && leadPane === id,
    };
  }

  function renderSlot(slot: Slot) {
    const id = slotIds[slot];
    const agent = slotAgents[slot];
    const rows = slot === 0 ? rows0 : rows1;
    const target = !!view && view.target === slot;
    const onClose = view ? () => closeHalf(slot) : undefined;
    const cls =
      "split-pane" +
      (view && slot === active ? " is-open" : "") +
      (target ? " is-target" : "") +
      (view && !id ? " is-empty" : "");
    // The open half already has the keys. A click there leaves an empty
    // half waiting for its pick.
    const onPointerDownCapture = view
      ? () => {
          if (slot !== active) focusSlot(slot);
        }
      : undefined;
    if (view && !id) {
      return (
        <section className={cls} data-slot={slot} onPointerDownCapture={onPointerDownCapture}>
          <header data-tauri-drag-region="deep">
            <div className="head-identity" />
            <button
              type="button"
              className="head-action"
              title={t("split.close")}
              aria-label={t("split.close")}
              onClick={onClose}
            >
              <X />
            </button>
          </header>
          <div className="split-empty">
            <p>{target ? t("split.emptyTarget") : t("split.empty")}</p>
            <p className="split-empty-hint">{t("split.drop")}</p>
          </div>
        </section>
      );
    }
    if (view && slot !== active) {
      return (
        <section className={cls} data-slot={slot} onPointerDownCapture={onPointerDownCapture}>
          <ChatHeader
            currentAgent={agent}
            agents={crew.agents}
            groups={crew.groups}
            onOpenInfo={() => {
              if (id) crew.openInfo(id);
            }}
            {...groupButton(id)}
            onRenameAgent={(bot, name) => void crew.renameAgent(bot, name)}
            onSelectAgent={(bot) => crew.selectAgent(bot)}
            onClose={onClose}
          />
          <ChatThread
            messages={rows ?? []}
            agents={crew.agents}
            selected={id}
            selectedKind="agent"
            currentAgent={agent}
            stick={paneStick[slot]}
            onStick={(stick) =>
              setPaneStick((cur) => {
                if (cur[slot] === stick) return cur;
                const next: [boolean, boolean] = [...cur];
                next[slot] = stick;
                return next;
              })
            }
            streaming={paneHot(agent)}
            onSelectAgent={crew.selectAgent}
            ready={!!rows}
            showTools={showTools}
            lookAtCaret={false}
            split
          />
        </section>
      );
    }
    return (
      <section className={cls} data-slot={slot} onPointerDownCapture={onPointerDownCapture}>
        <ChatHeader
          currentAgent={crew.currentAgent}
          agents={crew.agents}
          groups={crew.groups}
          onOpenInfo={() => {
            if (crew.selected) crew.openInfo(crew.selected);
          }}
          {...groupButton(crew.selectedKind === "agent" ? crew.selected : null)}
          onRenameAgent={(id, name) => void crew.renameAgent(id, name)}
          onSelectAgent={(id) => crew.selectAgent(id)}
          onClose={onClose}
          onOpenRail={mobile ? () => setRailOpen(true) : undefined}
        />
        <ChatThread
          messages={liveRows ?? rows ?? crew.messages}
          agents={crew.agents}
          selected={crew.selected}
          selectedKind={crew.selectedKind}
          currentAgent={crew.currentAgent}
          stick={crew.stick}
          onStick={crew.setStick}
          streaming={
            crew.selectedKind === "agent" &&
            !watchHoldsSend(crew.currentAgent) &&
            (crew.currentAgent?.status === "working" ||
              crew.currentAgent?.status === "blocked")
          }
          onSelectAgent={crew.selectAgent}
          onApprove={(allow, id, always) =>
            void crew.approveAgent(allow, id, !!always)
          }
          onCancelQueued={(id) => void crew.cancelQueued(id)}
          onEditQueued={(id, text, reply) =>
            composerRef.current?.edit(id, text, reply)
          }
          onSendQueued={(id) => void crew.sendQueued(id)}
          queuePick={queuePick}
          onAnswerChoice={(agentId, messageId, answers, values, others, closed, attachments, note) =>
            crew.answerChoice(agentId, messageId, answers, values, others, closed, attachments, false, note)
          }
          highlightId={crew.highlightId}
          onHighlightDone={crew.clearHighlight}
          openedRead={crew.openedRead}
          ready={!!liveRows || !!rows || crew.messagesFor === crew.selected}
          jumpSeq={jumpSeq}
          olderRows={liveRows || !rows ? crew.olderRows : 0}
          onLoadOlder={crew.loadOlder}
          onReply={(target) => composerRef.current?.replyTo(target)}
          onJump={crew.highlightMessage}
          peekFocus={peekOpen ? peek?.focus[0] ?? null : null}
          onPeek={togglePeek}
          showTools={showTools}
          onOpenRoutines={
            crew.currentAgent?.remote
              ? undefined
              : () => {
                  if (crew.selected) crew.openRoutines(crew.selected);
                }
          }
          split={!!view}
          lookAtCaret={
            crew.currentAgent?.status !== "working" &&
            crew.currentAgent?.status !== "blocked" &&
            crew.currentAgent?.status !== "exited"
          }
        />
      </section>
    );
  }

  const app = (
    <div className={mobile && railOpen ? "app rail-open" : "app"}>
      {mobile ? (
        <div className="rail-scrim" aria-hidden="true" onClick={() => setRailOpen(false)} />
      ) : null}
      <Sidebar
        agents={crew.agents}
        remotes={crew.remotes}
        archived={crew.archived}
        onRestoreArchived={(id) => void crew.restoreArchivedGroup(id)}
        onDeleteArchived={(id) => crew.openConfirm(id, "delete-archived")}
        groups={crew.groups}
        ungrouped={crew.ungrouped}
        order={crew.order}
        selected={crew.selected}
        selectedKind={crew.selectedKind}
        query={crew.query}
        searchHits={
          showTools
            ? crew.searchHits
            : crew.searchHits.filter((hit) => hit.kind !== "tool")
        }
        renamingId={renamingId}
        onQuery={crew.setQuery}
        onSearchHit={(hit) => {
          setRailOpen(false);
          crew.openSearchHit(hit);
        }}
        onSelectAgent={(id) => {
          // Picking a row shuts the drawer even when it is the chat already
          // open, where the selection does not change.
          setRailOpen(false);
          crew.selectAgent(id);
        }}
        onCreateMenu={crew.showCreateMenu}
        onSplitMenu={mobile ? undefined : crew.showSplitMenu}
        splitDir={view?.dir ?? null}
        splitShown={splitShown}
        onChatDrag={onChatDrag}
        onAgentCtx={(e, id) => crew.showCtx(e, id, "agent")}
        onGroupCtx={(e, id) => crew.showCtx(e, id, "group")}
        onGroupMenu={crew.showGroupMenu}
        onGroupNewBot={crew.openNewBot}
        onToggleGroup={crew.toggleGroup}
        focusedGroup={crew.focusedGroup}
        onFocusGroup={crew.focusGroup}
        onRenameGroup={crew.renameGroup}
        onStartRenameGroup={(id) => {
          crew.clearPendingRename();
          setRenameId(id);
        }}
        onRenameAgent={(id, name) => void crew.renameAgent(id, name)}
        renameBot={renameBot}
        onRenameBotTaken={() => setRenameBot(null)}
        onRenameDone={finishRename}
        onMove={crew.moveToGroup}
        onReorderGroup={crew.reorderGroup}
        unread={crew.unread}
        drafting={drafting}
        searchRef={searchRef}
        onOpenSettings={() => {
          // Opened from the phone's drawer, it closes the drawer: closing
          // the window lands on the chat, not back in the rail.
          setRailOpen(false);
          setSettingsOpen(true);
        }}
        onOpenTemplates={() => {
          setRailOpen(false);
          setTemplatesOpen(true);
        }}
        templatesOpen={templatesOpen}
        drawer={mobile}
      />
      <main
        ref={mainRef}
        className={
          [(peekOpen || fileOpen || leadOpen) && "has-peek", chatWidth === "narrow" && "narrow-chat"]
            .filter(Boolean)
            .join(" ") || undefined
        }
      >
        <div className="titlebar-align" data-tauri-drag-region />
        {/* `connected` starts null — not checked yet, which is not a failure. */}
        <ConnectionBanner
          visible={crew.connected === false}
          detail={crew.connDetail}
        />
        <UpdateBanner
          visible={updater.shouldNotify}
          version={updater.available?.version}
          busy={updater.busy}
          error={updater.error}
          onInstall={askInstall}
          onLater={updater.dismiss}
          onClearError={updater.clearError}
        />
        <div
          className={view ? "chat-split is-split" : "chat-split"}
          data-dir={view?.dir}
          data-open={active ?? undefined}
        >
          {renderSlot(0)}
          {view ? renderSlot(1) : null}
          {crew.selectedKind === "agent" ? (
            <HeldStrip lines={crew.currentAgent?.held ?? []} onCancel={(id) => void crew.cancelHeld(id)} />
          ) : null}
          <Composer
            ref={composerRef}
            agents={crew.agents}
            selected={crew.selected}
            selectedKind={crew.selectedKind}
            focusNonce={crew.composerFocus}
            placeholder={crew.placeholder}
            onSend={crew.onSend}
            onEdit={crew.editQueued}
            waitingIds={waiting}
            queuePick={queuePick}
            onQueuePick={setQueuePick}
            onEditWaiting={(id) => {
              const message = crew.messages.find((m) => m.id === id);
              if (!message) return;
              const next = waitingEdit(message.text || "", crew.agents, t);
              setQueuePick(null);
              composerRef.current?.edit(id, next.body, next.reply);
            }}
            onJump={crew.highlightMessage}
            busy={
              crew.currentAgent?.status === "working" ||
              crew.currentAgent?.status === "blocked"
            }
            canSteer={crew.currentAgent?.status === "working"}
            watching={watchHoldsSend(crew.currentAgent)}
            replyFlowing={replyFlowing}
            delivery={delivery}
            onStop={() => stopTurn(() => void crew.stopAgent())}
            onOpenSkills={() => setSkillsOpen(true)}
            onCaret={publishCaret}
            askHold={
              openAsks.length && crew.selected
                ? holdForQuestion.bind(null, crew.selected)
                : undefined
            }
            onDrafts={(ids) =>
              setDrafting((prev) =>
                prev.length === ids.length && prev.every((id, i) => id === ids[i])
                  ? prev
                  : ids,
              )
            }
          />
          {view && active !== null && slotIds[active === 0 ? 1 : 0] ? (
            <div className="composer split-standin" data-slot={active === 0 ? 1 : 0}>
              <button
                type="button"
                className="composer-box"
                onClick={() => focusSlot(active === 0 ? 1 : 0, true)}
              >
                {t("split.standin", {
                  name:
                    slotAgents[active === 0 ? 1 : 0]?.name ||
                    slotIds[active === 0 ? 1 : 0] ||
                    "",
                })}
              </button>
            </div>
          ) : null}
        </div>
        {dropHint ? (
          <div className="split-drop" data-dir={dropHint.dir} data-slot={dropHint.slot} />
        ) : null}
        <AgentPane
          open={crew.paneOpen}
          tab={crew.paneTab}
          agent={crew.currentAgent}
          onTab={crew.setPaneTab}
          onClose={crew.closePane}
          onReset={() => {
            crew.closePane();
            if (crew.selected) crew.openConfirm(crew.selected, "reset");
          }}
          onSetFace={crew.saveAgentFace}
          onSave={crew.saveAgentInfo}
          onSetCli={crew.saveAgentCli}
          onToggleRoutine={crew.toggleRoutine}
          onDeleteRoutine={crew.deleteRoutine}
          onRunRoutine={crew.runRoutine}
          agents={crew.agents}
          groups={crew.groups}
          // The open chat holds only its end; the archive reads all of it.
          messages={null}
          onJump={(agent, msgId) => crew.selectAgent(agent, msgId)}
        />
        {leadOpen && paneGroup && leadPane ? (
          <LeadGroupPane
            group={paneGroup}
            bots={groupBots(paneGroup, crew.agents)}
            agents={crew.agents}
            leadId={leadPane}
            onPick={(id) => crew.selectAgent(id)}
            onClose={() => closeLeadPane(leadPane)}
          />
        ) : null}
        {file && crew.currentAgent ? (
          <FileView
            agent={crew.currentAgent.id}
            files={file.list}
            at={file.at}
            onPick={(at) => setFile((cur) => (cur ? { ...cur, at } : cur))}
            onCloseTab={(at) => {
              const next = closeFileTab(file, at);
              setFile(next);
              if (!next) forgetPaneWidth();
            }}
            onClose={() => {
              setFile(null);
              forgetPaneWidth();
            }}
          />
        ) : null}
        {peek && crew.currentAgent ? (
          <PeekRoom
            peerId={peek.peer}
            focus={peek.focus}
            openAtFocus={peek.openAtFocus}
            self={crew.currentAgent}
            messages={crew.messages}
            agents={crew.agents}
            onClose={() => {
              setPeek(null);
              forgetPaneWidth();
            }}
          />
        ) : null}
      </main>
      <AskHoldDialog
        open={!!askHold}
        busy={!!askHold?.busy}
        onPick={(pick) => void pickAsk(pick)}
      />
      <ConfirmDialog
        open={crew.confirmOpen}
        kind={crew.confirmKind}
        represents={
          crew.confirmKind === "remove" && crew.confirmId
            ? representing(crew.confirmId, crew.remotes)
            : []
        }
        archiving={(() => {
          if (crew.confirmKind !== "archive-group") return null;
          const group = crew.groups.find((g) => g.id === crew.confirmId);
          return group ? { name: group.name, ...archiveSummary(group, crew.agents) } : null;
        })()}
        deleting={(() => {
          if (crew.confirmKind !== "delete-archived") return null;
          const held = crew.archived.find((g) => g.id === crew.confirmId);
          return held ? { name: held.name, bots: held.bots.length } : null;
        })()}
        onCancel={crew.closeConfirm}
        onConfirm={(drop) => void crew.doConfirm(drop)}
      />
      <NewBotModal
        open={crew.newBotOpen}
        groups={crew.groups}
        placeId={crew.newBotPlace}
        onClose={crew.closeNewBot}
        onCreate={crew.createBot}
      />
      <CloneBotModal
        open={!!cloneSource}
        sourceName={cloneSource?.name ?? ""}
        inGroup={
          !!cloneSource &&
          crew.groups.some((g) => g.items.includes(itemKey("agent", cloneSource.id)))
        }
        carriesChat={!!cloneSource && canCarryChat(cloneSource)}
        onClose={crew.closeClone}
        onClone={(name, pick) => {
          if (cloneSource) void crew.cloneBot(cloneSource.id, name, pick);
        }}
      />
      <NewGroupModal
        open={crew.newGroupOpen}
        onClose={crew.closeNewGroup}
        onPickFolder={crew.pickFolder}
        onCreate={crew.createNamedGroup}
      />
      <RemoteAddModal
        open={crew.remoteAddOpen}
        aliases={crew.remotes.map((r) => r.alias)}
        onClose={crew.closeRemoteAdd}
        onJoin={crew.joinRemote}
      />
      <GroupSettingsModal
        open={!!crew.groupSettingsId}
        group={crew.groups.find((g) => g.id === crew.groupSettingsId) ?? null}
        onClose={crew.closeGroupSettings}
        onPickFolder={crew.pickFolder}
        onLoad={crew.loadGroupMemory}
        onSave={crew.saveGroupSettings}
      />
      <ContextMenu
        open={crew.ctx.open}
        x={crew.ctx.x}
        y={crew.ctx.y}
        items={menuItems(crew, setRenameId, setRenameBot, t, {
          on: !!view,
          split: (dir) => {
            crew.hideCtx();
            splitChat(dir);
          },
          off: () => {
            crew.hideCtx();
            unsplit();
          },
        })}
      />
      <FileMenu
        openFile={openFile}
        attach={() => (composerRef.current ? (path) => composerRef.current?.attachPaths([path]) : null)}
        notify={(text, tone) => crew.showToast(text, tone, tone === "ok")}
        onOpen={() => crew.hideCtx()}
      />
      <SettingsPane
        open={settingsOpen}
        theme={theme}
        onTheme={setTheme}
        chatWidth={chatWidth}
        onChatWidth={(width) => {
          setChatWidth(width);
          saveChatWidth(width);
        }}
        showTools={showTools}
        onShowTools={(show) => {
          setShowTools(show);
          saveShowTools(show);
        }}
        delivery={delivery}
        onDelivery={(mode) => {
          setDelivery(mode);
          saveDelivery(mode);
        }}
        onClose={() => setSettingsOpen(false)}
        onOpenSkills={() => {
          setSettingsOpen(false);
          setSkillsOpen(true);
        }}
        updater={updater}
        onInstallUpdate={askInstall}
        remotes={crew.remotes}
        agents={crew.agents}
        groups={crew.groups}
        onSetRemote={crew.setRemote}
        onLeaveRemote={(alias) => {
          setLeaveAlias(alias);
          setLeaveOpen(true);
        }}
        onAddRemote={() => {
          setSettingsOpen(false);
          crew.openRemoteAdd();
        }}
      />
      <ConfirmDialog
        open={!!crew.leadMoving}
        kind="move-lead"
        movingLead={crew.leadMoving}
        onCancel={crew.cancelLeadMove}
        onConfirm={() => crew.confirmLeadMove()}
      />
      <ConfirmDialog
        open={leaveOpen}
        kind="leave-remote"
        leaving={{
          alias: leaveAlias,
          name: crew.remotes.find((r) => r.alias === leaveAlias)?.name ?? "",
        }}
        onCancel={() => setLeaveOpen(false)}
        onConfirm={() => {
          setLeaveOpen(false);
          if (leaveAlias) void crew.leaveRemote(leaveAlias);
        }}
      />
      <SkillsPane
        open={skillsOpen}
        onClose={() => setSkillsOpen(false)}
        agents={crew.agents}
        groups={crew.groups}
      />
      <UpdateConfirm
        bots={updateAsk}
        onCancel={() => setUpdateAsk(0)}
        onInstall={() => {
          setUpdateAsk(0);
          void updater.install();
        }}
      />
      <TemplatesHost
        open={templatesOpen}
        onClose={closeTemplates}
        groups={crew.groups}
        agents={crew.agents}
        currentGroupId={
          crew.selected
            ? crew.groups.find((g) => g.items.includes(itemKey("agent", crew.selected ?? "")))?.id ?? null
            : null
        }
        onError={crew.showError}
      />
      <ShortcutHelp open={helpOpen} onClose={() => setHelpOpen(false)} />
      {switchOpen ? (
        <QuickSwitcher
          agents={crew.agents}
          groups={crew.groups}
          order={switchOrderIds}
          recent={recent}
          current={openId}
          onPick={(id) => {
            setSwitchOpen(false);
            // As a click in the sidebar: split, the bot fills the half
            // that takes the next pick, or takes the keys where it already is.
            if (id === crew.selected && crew.selectedKind === "agent") {
              composerRef.current?.focus();
              return;
            }
            crew.selectAgent(id);
          }}
          onClose={() => setSwitchOpen(false)}
        />
      ) : null}
      <RestSendDialog ask={crew.restAsk} onAnswer={crew.answerRest} />
      <Island
        notices={crew.islands}
        agents={crew.agents}
        onOpenBot={openFromIsland}
        onClose={crew.closeIsland}
        onClearPile={crew.clearPile}
        onHold={crew.holdIsland}
        onRelease={crew.releaseIsland}
      />
    </div>
  );
  // Bots in the open chat's group go by their name; the rest say their group.
  return (
    <BotLabelProvider
      groups={crew.groups}
      viewer={crew.selectedKind === "agent" ? crew.selected : null}
    >
      <FileOpenContext.Provider value={fileCtx}>
        <PaneWidthContext.Provider value={paneWidth}>{app}</PaneWidthContext.Provider>
      </FileOpenContext.Provider>
    </BotLabelProvider>
  );
}

/** A half that works or waits is polled as fast as the open chat. */
function paneHot(agent: AgentInfo | null): boolean {
  return (
    !!agent &&
    !watchHoldsSend(agent) &&
    (agent.status === "working" || agent.status === "blocked")
  );
}

type SplitMenu = { on: boolean; split: (dir: SplitDir) => void; off: () => void };

export function menuItems(
  crew: ReturnType<typeof useCrew>,
  setRenameId: (id: string | null) => void,
  setRenameBot: (id: string | null) => void,
  t: TFn,
  split: SplitMenu,
): MenuEntry[] {
  const { ctx, groups } = crew;
  if (ctx.kind === "split") {
    const items: MenuEntry[] = [
      { type: "action", label: t("split.row"), hint: "⌘D", onClick: () => split.split("row") },
      { type: "action", label: t("split.col"), hint: "⌘⇧D", onClick: () => split.split("col") },
    ];
    if (split.on) {
      items.push({ type: "sep" }, { type: "action", label: t("split.off"), onClick: split.off });
    }
    return items;
  }
  if (ctx.kind === "create") {
    return [
      {
        type: "action",
        label: t("menu.newBot"),
        hint: "⌘N",
        onClick: () => {
          crew.hideCtx();
          crew.openNewBot();
        },
      },
      { type: "sep" },
      {
        type: "action",
        label: t("menu.newGroup"),
        onClick: () => {
          crew.hideCtx();
          crew.openNewGroup();
        },
      },
      {
        type: "action",
        label: t("menu.addRemote"),
        onClick: () => {
          crew.hideCtx();
          crew.openRemoteAdd();
        },
      },
    ];
  }
  if (ctx.kind === "group") {
    const id = ctx.id;
    const items: MenuEntry[] = [];
    items.push(
      {
        type: "action",
        label: t("menu.rename"),
        onClick: () => {
          crew.hideCtx();
          if (id) setRenameId(id);
        },
      },
      {
        type: "action",
        label: t("menu.groupSettings"),
        onClick: () => {
          crew.hideCtx();
          if (id) crew.openGroupSettings(id);
        },
      },
      {
        type: "action",
        label: t("menu.archiveGroup"),
        onClick: () => {
          crew.hideCtx();
          if (id) crew.openConfirm(id, "archive-group");
        },
      },
      {
        type: "action",
        label: t("menu.deleteGroup"),
        danger: true,
        onClick: () => {
          crew.hideCtx();
          if (id) crew.openConfirm(id, "remove-group");
        },
      },
    );
    return items;
  }
  const id = ctx.id;
  const remote = crew.agents.find((a) => a.id === id && a.remote);
  if (remote) {
    // A teammate's bot is only talked to: nothing of it lives on this PC.
    return [
      {
        type: "action",
        label: t("menu.openChat"),
        onClick: () => {
          crew.hideCtx();
          crew.selectAgent(remote.id);
        },
      },
      {
        type: "action",
        label: t("menu.copyMention"),
        onClick: () => {
          crew.hideCtx();
          void copyText("@" + remote.id).then((ok) => {
            if (ok) crew.showToast(t("common.copied"), "ok", true);
          });
        },
      },
    ];
  }
  const currentGroup = id ? crew.itemGroupId("agent", id) : null;
  const moveItems: MenuEntry[] = groups
    .filter((g) => g.id !== currentGroup)
    .map((g) => ({
      type: "action" as const,
      label: g.name,
      onClick: () => {
        crew.hideCtx();
        if (id) crew.moveToGroup("agent", id, g.id);
      },
    }));
  if (currentGroup) {
    moveItems.push({
      type: "action",
      label: t("menu.leaveGroup"),
      onClick: () => {
        crew.hideCtx();
        if (id) crew.moveToGroup("agent", id, null);
      },
    });
  }
  const items: MenuEntry[] = [
    // Renamed where it sits in the list, and its settings, without opening its chat first.
    {
      type: "action",
      label: t("menu.rename"),
      onClick: () => {
        crew.hideCtx();
        if (id) setRenameBot(id);
      },
    },
    {
      type: "action",
      label: t("menu.botInfo"),
      onClick: () => {
        crew.hideCtx();
        if (id) crew.openInfo(id);
      },
    },
    { type: "sep" },
    {
      type: "action",
      label: t("menu.clearChat"),
      onClick: () => {
        crew.hideCtx();
        if (id) crew.openConfirm(id, "reset");
      },
    },
    {
      type: "action",
      label: t("menu.cloneBot"),
      onClick: () => {
        crew.hideCtx();
        if (id) crew.openClone(id);
      },
    },
    { type: "sep" },
  ];
  if (moveItems.length) {
    items.push({ type: "sub", label: t("menu.moveToGroup"), items: moveItems });
  }
  items.push({
    type: "action",
    label: t("menu.moveToNewGroup"),
    onClick: () => {
      crew.hideCtx();
      if (id) crew.createGroup({ kind: "agent", id });
    },
  });
  const leads = !!currentGroup && groups.find((g) => g.id === currentGroup)?.lead === id;
  if (currentGroup) {
    items.push({
      type: "action",
      label: leads ? t("menu.clearLead") : t("menu.makeLead"),
      onClick: () => {
        crew.hideCtx();
        if (id) crew.setLead(currentGroup, leads ? null : id);
      },
    });
  }
  items.push({ type: "sep" });
  items.push({
    type: "action",
    label: t("menu.deleteBot"),
    danger: true,
    onClick: () => {
      crew.hideCtx();
      if (id) crew.openConfirm(id, "remove");
    },
  });
  return items;
}
