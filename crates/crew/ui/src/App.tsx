import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { UpdateBanner } from "./components/UpdateBanner";
import { ChatHeader } from "./components/ChatHeader";
import { ChatThread, sideOnlyPeer } from "./components/ChatThread";
import { PeekRoom } from "./components/PeekRoom";
import { Composer, type ComposerHandle } from "./components/Composer";
import { SelectToolbar } from "./components/SelectToolbar";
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
import { ForwardLabel } from "./components/Forward";
import { ForwardTrail } from "./components/ForwardCard";
import type { Forward } from "./forward";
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
import { GoneNamesProvider } from "./goneNames";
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
import { THREAD_MIN } from "./peekWidth";
import {
  dropPaneWidth,
  PaneWidthContext,
  setPaneWidth,
  type PaneWidth,
  type PaneWidths,
} from "./paneWidth";
import {
  Archive,
  ArrowRight,
  Columns2,
  Copy,
  CopyPlus,
  Eraser,
  Globe,
  Info,
  MessageSquare,
  Pencil,
  Pin,
  Plus,
  Rows2,
  Settings,
  Star,
  StarOff,
  Trash2,
  Users,
  X,
} from "./icons";
import type { TFn } from "./i18n";
import { jumpTarget } from "./island";
import { focusComposerOnTab, isTypingTarget, shortcutId, tabPlace } from "./shortcuts";
import { fileViewTakesKey } from "./fileFind";
import { BubbleMenu } from "./components/BubbleMenu";
import { FileMenu } from "./components/FileMenu";
import { BookmarksPane } from "./components/BookmarksPane";
import { bookmarkLines, shownBookmarks, useBookmarkList, type BookmarkMemo } from "./bookmarkList";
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
import { loadTypeToQuote, saveTypeToQuote } from "./typeToQuote";
import { loadShowTools, saveShowTools } from "./tools";
import { enterOnWaiting, waitingAnswer, waitingEdit, waitingIds } from "./queuePick";
import { publishCaret } from "./caretPoint";
import { stopTurn } from "./sendGate";
import { pickSuggestion } from "./nextSay";
import { useNextSuggest } from "./nextSuggestPref";
import { useCrew } from "./useCrew";
import { botsAtWork, useUpdater } from "./updater";
import { api, errMsg } from "./api";
import { escapeLayerOpen, previewTakesEscape } from "./escapeLayer";
import { watchHoldsSend } from "./watchView";
import { runningIds } from "./subView";
import { loadAiList } from "./aiListSync";
import {
  alsoShown,
  closeSlot,
  dropInto,
  openBeside,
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
  installLongPress,
  installSwipeReply,
  installTapActions,
  installRailDrag,
  isMobile,
  useMobile,
  useTouch,
  watchViewport,
} from "./mobile";
import { installWheelSwipe } from "./wheelSwipe";
import type { AgentInfo } from "./types";
import { markSkills } from "./skillLine";

const NO_SPLIT: string[] = [];
/** Shortcuts that act on the open chat. */
const BEHIND_BOOKMARKS = new Set(["composer", "attach", "stop", "bottom", "approve", "deny"]);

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
    // A drag right from the left edge pulls the rail out under the finger;
    // a drag left on it, or on its shade, pushes it back.
    const undrag = installRailDrag({
      app: () => document.querySelector<HTMLElement>(".app"),
      isOpen: () => railOpenRef.current,
      setOpen: setRailOpen,
      covered: () => !!document.querySelector(".modal.open, .img-preview"),
    });
    return () => {
      unwatch();
      undrag();
    };
  }, [mobile]);
  // A trackpad swipes a balloon to answer it. The app says when the fingers
  // lift where it can (macOS); elsewhere the page guesses.
  useEffect(() => {
    let off = () => {};
    let gone = false;
    void api
      .scrollPhases()
      .catch(() => false)
      .then((phases) => {
        if (!gone) off = installWheelSwipe({ phases });
      });
    return () => {
      gone = true;
      off();
    };
  }, []);
  // On any touch screen, an unfolded phone or a tablet too: a held rail row
  // opens its menu, a balloon swiped sideways starts a reply, and a
  // tapped balloon shows its time, copy and reply. Holding a balloon is left
  // to the system, which selects its text.
  const touch = useTouch();
  useEffect(() => {
    if (!touch) return;
    const off = [installLongPress(), installSwipeReply(), installTapActions()];
    return () => off.forEach((stop) => stop());
  }, [touch]);
  const bookmarkList = useBookmarkList(crew.bookmarksOpen, crew.agents, crew.bookmarkSaves);
  const bookmarked = bookmarkList.items ? shownBookmarks(bookmarkList.items, crew.agents) : null;
  const bookmarkMemo = useRef<BookmarkMemo>({ bot: null, query: "", scroll: 0 });
  const [renameId, setRenameId] = useState<string | null>(null);
  // A bot whose name its menu asked to edit, in its own sidebar row.
  const [renameBot, setRenameBot] = useState<string | null>(null);
  const [drafting, setDrafting] = useState<string[]>([]);
  const [helpOpen, setHelpOpen] = useState(false);
  // ⌘K: the bot switcher.
  const [switchOpen, setSwitchOpen] = useState(false);
  // A message being forwarded, while the user picks the bot that gets it.
  const [forwarding, setForwarding] = useState<Forward[] | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [skillsOpen, setSkillsOpen] = useState(false);
  // The skill a chat line asked for; the window opens on it.
  const [skillAt, setSkillAt] = useState<string | null>(null);
  const [templatesOpen, setTemplatesOpen] = useState(false);
  /** Bots an update would cut short, while asking whether to go on. */
  const [updateAsk, setUpdateAsk] = useState(0);
  // Asked from settings, so it is drawn over them and Escape shuts it first.
  // The alias outlives the dialog, so its title holds while it fades out.
  const [leaveOpen, setLeaveOpen] = useState(false);
  // A sub bot being removed: whether its maker keeps its chat, as the daemon will.
  const removingId =
    crew.confirmOpen && crew.confirmKind === "remove" ? crew.confirmId : null;
  const removingMaker = removingId
    ? crew.agents.find((a) => a.id === removingId)?.sub?.made_by ?? null
    : null;
  const [makerKeeps, setMakerKeeps] = useState<{ maker: string; keeps: boolean } | null>(null);
  useEffect(() => {
    if (!removingMaker) return;
    let live = true;
    api.getSubCleanup(removingMaker).then(
      (v) => {
        if (live) setMakerKeeps({ maker: removingMaker, keeps: v.archive_on_remove });
      },
      () => {
        if (live) setMakerKeeps(null);
      },
    );
    return () => {
      live = false;
    };
  }, [removingMaker]);
  const removingSub = removingMaker
    ? { kept: makerKeeps?.maker === removingMaker ? makerKeeps.keeps : null }
    : null;
  const [leaveAlias, setLeaveAlias] = useState("");
  const [theme, setTheme] = useState<ThemePref>(loadThemePref);
  const [showTools, setShowTools] = useState(loadShowTools);
  const [chatWidth, setChatWidth] = useState(loadChatWidth);
  const [delivery, setDelivery] = useState(loadDelivery);
  const [typeToQuote, setTypeToQuote] = useState(loadTypeToQuote);
  const replyFlowing = useReplyFlow(crew.messages, crew.selected ?? "");
  const [jumpSeq, setJumpSeq] = useState(0);
  const [queuePick, setQueuePick] = useState<string | null>(null);
  const waiting = useMemo(() => waitingIds(crew.messages), [crew.messages]);
  // The next message to offer in the input box: not while the bot works, a
  // question card waits for the user, or the setting is off.
  const [suggestOn] = useNextSuggest();
  const nextSay = useMemo(() => {
    const bot = crew.currentAgent;
    if (!suggestOn || !bot || crew.selectedKind !== "agent") return null;
    if (bot.status === "working" || bot.status === "blocked" || bot.asking) return null;
    return pickSuggestion(bot, crew.messagesFor === bot.id ? crew.messages : []);
  }, [suggestOn, crew.currentAgent, crew.selectedKind, crew.messages, crew.messagesFor]);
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
  // Panels a chip's split put away to make room, brought back when the split
  // closes, unless a panel was opened or closed by hand in between.
  const tucked = useRef<{
    lead: string;
    file: typeof file;
    peek: typeof peek;
    group: string | null;
    touched: boolean;
  } | null>(null);
  const touchPanels = useCallback(() => {
    if (tucked.current) tucked.current.touched = true;
  }, []);
  // The file rows each chat had when it was first loaded. One that arrives
  // after is a bot running `crew show` now, and opens.
  const seenFiles = useRef(new Map<string, Set<string>>());
  const openFile = useCallback((target: FileTarget, group?: FileTarget[]) => {
    touchPanels();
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
      switchOpen || forwarding
        ? chatOrder(
            { groups: crew.groups, ungrouped: crew.ungrouped, order: crew.order },
            crew.agents,
            crew.remotes,
            loadRemoteFolds(),
            loadRemoteLayout(),
          ).map((row) => row.id)
        : [],
    [switchOpen, forwarding, crew.groups, crew.ungrouped, crew.order, crew.agents, crew.remotes],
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
  // Not split, the first half already holds the open chat's rows: a split that
  // moves the chat off the composer shows them at once. An empty moment there
  // read as the end of the thread, and took the reader to it.
  const rows0 = usePaneMessages(
    slotIds[0],
    view && active !== 0 ? null : liveRows,
    paneHot(slotAgents[0]),
  );
  const rows1 = usePaneMessages(
    view ? slotIds[1] : null,
    active === 1 ? liveRows : null,
    paneHot(slotAgents[1]),
  );
  // Where each half was scrolled. The open half's is the crew's own. Not
  // split, the one chat is the first half, and a second one opens at its end.
  const [paneStick, setPaneStick] = useState<[boolean, boolean]>([true, true]);
  useEffect(() => {
    setPaneStick((cur) => {
      const next: [boolean, boolean] = active === null ? [crew.stick, true] : [...cur];
      if (active !== null) next[active] = crew.stick;
      return next[0] === cur[0] && next[1] === cur[1] ? cur : next;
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
    if (keep && keep !== c.selected) {
      c.selectAgent(keep);
      // The first half's thread stays on the page: its reader stays put.
      if (slot === 1) c.setStick(paneStick[0]);
    }
  }

  /**
   * Halves under `THREAD_MIN` wide are hard to read: the panel beside the
   * chat (the group, a file or a side chat, none of which holds anything
   * unsaved) is put away first. A window still too narrow splits all the same.
   */
  function makeRoom(lead: string) {
    const main = mainRef.current;
    const room = main?.querySelector(".chat-split.is-split") ?? main?.querySelector(".thread-wrap");
    const width = room?.getBoundingClientRect().width ?? 0;
    // Half of it, less the line between. An unmeasured chat is left alone.
    if (!width || (width - 1) / 2 >= THREAD_MIN) return;
    const group = leadKept[lead] ?? null;
    if (!file && !peek && !group) return;
    tucked.current = { lead, file, peek, group, touched: false };
    setFile(null);
    setPeek(null);
    if (group) setLeadKept((kept) => dropLeadKept(kept, lead));
  }

  useEffect(() => {
    const back = tucked.current;
    if (split || !back) return;
    tucked.current = null;
    if (back.touched) return;
    const { lead, group } = back;
    if (group) setLeadKept((kept) => ({ ...kept, [lead]: group }));
    if (!back.file && !back.peek) return;
    if (crew.selected === lead) {
      setFile(back.file);
      setPeek(back.peek);
    } else {
      // Another chat stayed: the panel comes back with the lead's.
      panelsKept.current = keepPanels(panelsKept.current, lead, { file: back.file, peek: back.peek });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [split]);

  /**
   * A waited-on bot's chip in a lead's header, on a computer: the lead keeps its
   * half and the composer, and that bot opens beside it.
   */
  function openWaited(lead: string, bot: string) {
    const { split: next, focus } = openBeside(viewRef.current, lead, bot);
    if (focus !== null) {
      focusSlot(focus);
      return;
    }
    const at = next.panes.indexOf(bot);
    makeRoom(lead);
    setSplit(next);
    // The half shows a chat it did not have: at its end.
    setPaneStick((stick) => {
      const fresh: [boolean, boolean] = [...stick];
      fresh[at] = true;
      return fresh;
    });
    const c = crewRef.current;
    if (c.selected !== lead) c.selectAgent(lead);
  }

  /**
   * What the waited-on chips of `head`'s header do: they open that bot's chat,
   * and in a lead's header on a computer they open it beside the lead's.
   */
  function waitedChips(head: string | null): { onSelectAgent: (bot: string) => void; beside?: "right" | "other" } {
    if (mobile || !head || !ledGroup(crew.groups, head)) {
      return { onSelectAgent: (bot) => crew.selectAgent(bot) };
    }
    const right = !view || (view.dir === "row" && view.panes[1] !== head);
    return { onSelectAgent: (bot) => openWaited(head, bot), beside: right ? "right" : "other" };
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
    c.closeBookmarks();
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

  function togglePeek(peer: string, focus: string[] = []) {
    touchPanels();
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
      // A confirm drawn over a window answers Escape itself. Closing the pane
      // or settings under it would throw that question away.
      if (document.querySelector(".confirm-over")) return;
      if (previewTakesEscape(e, document)) return;
      // The skills window handles its own Escape, and no shortcut should act
      // on the app hidden behind it.
      if (skillsOpen || templatesOpen) return;
      // The drawing pad takes its own keys (Esc, ⌘Z, its tools).
      if (document.querySelector(".draw-sheet")) return;
      // The switcher takes its own keys. ⌘K again shuts it.
      if (switchOpen || forwarding) {
        if (shortcutId(e, true) === "quick-switch" || (forwarding && e.key === "Escape")) {
          e.preventDefault();
          setSwitchOpen(false);
          setForwarding(null);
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
              !c.bookmarksOpen && c.selectedKind === "agent" && !!c.selected && c.currentAgent?.headless === true,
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
      // Esc leaves the bookmark list for the chat behind it.
      if (e.key === "Escape" && c.bookmarksOpen && !typing && !popoverIsOpen()) {
        e.preventDefault();
        c.closeBookmarks();
        return;
      }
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
      if (!c.bookmarksOpen && (peek || file || leadPane) && e.key === "Escape") {
        if (typing) return;
        e.preventDefault();
        touchPanels();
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
      // Keys for the open chat do nothing while the bookmark list covers it.
      if (c.bookmarksOpen && BEHIND_BOOKMARKS.has(id)) return;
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
  }, [helpOpen, settingsOpen, skillsOpen, templatesOpen, switchOpen, forwarding, peek, file, leadPane, leaveOpen, updateAsk]);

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
    touchPanels();
    setPeek(null);
    setFile(null);
    setLeadKept((kept) => toggleLeadKept(kept, crew.groups, id, leadPane === id));
    if (leadPane === id) setPaneWidths((w) => dropPaneWidth(w, id));
  }

  function closeLeadPane(id: string) {
    touchPanels();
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
    // half waiting for its pick. A press on its ✕ closes it from where it is:
    // opening its chat first moved the other thread to its end.
    const onPointerDownCapture = view
      ? (e: ReactPointerEvent) => {
          if (slot !== active && !(e.target as Element).closest(".split-close")) focusSlot(slot);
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
            {...waitedChips(id)}
            onClose={onClose}
          />
          <ForwardTrail
            chat={id}
            agents={crew.agents}
            onOpenOrigin={(chat, row) => void crew.openForwardOrigin(chat, row)}
            onOpenSent={(to, row) => crew.selectAgent(to, row)}
          >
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
              onBookmark={(msg, on, part) => {
                if (id) crew.setBookmark(id, msg, on, part);
              }}
            />
          </ForwardTrail>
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
          {...waitedChips(crew.selectedKind === "agent" ? crew.selected : null)}
          onClose={onClose}
          onOpenRail={mobile ? () => setRailOpen(true) : undefined}
        />
        <ForwardTrail
          chat={crew.selectedKind === "agent" ? crew.selected : null}
          agents={crew.agents}
          onOpenOrigin={(chat, id) => void crew.openForwardOrigin(chat, id)}
          onOpenSent={(to, row) => crew.selectAgent(to, row)}
        >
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
            queueActs={crew.queueActs}
            onEditQueued={(id, text, replies, skills, forwards) =>
              composerRef.current?.edit(id, text, replies, skills, forwards)
            }
            onSendQueued={(id) => void crew.sendQueued(id)}
            queuePick={queuePick}
            enterSends={rows && !liveRows ? null : waitingAnswer(crew.messages)}
            onAnswerChoice={(agentId, messageId, answers, values, others, closed, attachments, note, spawn) =>
              crew.answerChoice(agentId, messageId, answers, values, others, closed, attachments, note, spawn)
            }
            onUndoAnswer={(agentId, messageId) => crew.undoAnswer(agentId, messageId)}
            onSendHeldNow={(agentId, messageId) => crew.sendHeldNow(agentId, messageId)}
            onSnooze={(agentId, messageId, until, when) => crew.snoozeChoice(agentId, messageId, until, when)}
            onHandOff={(agentId, messageId, to, note) => crew.handOffChoice(agentId, messageId, to, note)}
            highlightId={crew.highlightId}
            highlightPart={crew.highlightPart}
            onHighlightDone={crew.clearHighlight}
            openedRead={crew.openedRead}
            ready={!!liveRows || !!rows || crew.messagesFor === crew.selected}
            jumpSeq={jumpSeq}
            olderRows={liveRows || !rows ? crew.olderRows : 0}
            onLoadOlder={crew.loadOlder}
            outsideAskId={crew.outsideAskId}
            onReply={(target) => composerRef.current?.replyTo(target)}
            onForward={setForwarding}
            onBookmark={
              crew.selectedKind === "agent" && crew.selected
                ? (msg, on, part) => crew.setBookmark(crew.selected!, msg, on, part)
                : undefined
            }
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
            onOpenSkill={
              crew.currentAgent?.remote
                ? undefined
                : (name) => {
                    setSkillAt(name);
                    setSkillsOpen(true);
                  }
            }
            split={!!view}
            lookAtCaret={
              crew.currentAgent?.status !== "working" &&
              crew.currentAgent?.status !== "blocked" &&
              crew.currentAgent?.status !== "exited"
            }
          />
        </ForwardTrail>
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
        onRestoreArchived={(g) => void (g.solo ? crew.restoreArchivedBot(g.id) : crew.restoreArchivedGroup(g.id))}
        onDeleteArchived={(g) => crew.openConfirm(g.id, g.solo ? "delete-archived-bot" : "delete-archived")}
        groups={crew.groups}
        ungrouped={crew.ungrouped}
        order={crew.order}
        selected={crew.bookmarksOpen ? null : crew.selected}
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
        splitShown={crew.bookmarksOpen ? NO_SPLIT : splitShown}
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
        bookmarks={bookmarkLines(bookmarked ?? []).length}
        bookmarksOpen={crew.bookmarksOpen}
        onOpenBookmarks={() => {
          setRailOpen(false);
          crew.openBookmarks();
        }}
      />
      <main
        ref={mainRef}
        className={
          [
            crew.bookmarksOpen
              ? "is-bookmarks"
              : (peekOpen || fileOpen || leadOpen) && "has-peek",
            chatWidth === "narrow" && "narrow-chat",
          ]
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
            onWaitingEnter={(pick) => {
              const todo = enterOnWaiting(crew.messages, pick);
              if (!todo) return false;
              setQueuePick(null);
              if (todo.act === "send") {
                void crew.sendQueued(todo.id);
                return true;
              }
              const message = crew.messages.find((m) => m.id === todo.id);
              if (!message) return false;
              const next = waitingEdit(markSkills(message.text || "", message.skills), crew.agents, t);
              composerRef.current?.edit(todo.id, next.body, next.replies, message.skills, next.forwards);
              return true;
            }}
            onJump={crew.highlightMessage}
            busy={
              crew.currentAgent?.status === "working" ||
              crew.currentAgent?.status === "blocked"
            }
            canSteer={crew.currentAgent?.status === "working"}
            watching={watchHoldsSend(crew.currentAgent)}
            replyFlowing={replyFlowing}
            compacting={!!crew.currentAgent?.compacting}
            delegating={runningIds(crew.currentAgent).size > 0}
            delivery={delivery}
            onStop={() => stopTurn(() => void crew.stopAgent())}
            onOpenSkills={() => setSkillsOpen(true)}
            onCaret={publishCaret}
            suggest={nextSay}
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
        {crew.bookmarksOpen ? (
          <BookmarksPane
            items={bookmarked}
            failed={bookmarkList.failed}
            onRetry={bookmarkList.retry}
            agents={crew.agents}
            groups={crew.groups}
            remotes={crew.remotes}
            memo={bookmarkMemo.current}
            phone={mobile}
            onOpen={(agent, id, part) => crew.selectAgent(agent, id, true, part ?? null)}
            onRemove={(item) => crew.setBookmark(item.agent, item.id, false, item.part)}
            onOpenRail={mobile ? () => setRailOpen(true) : undefined}
          />
        ) : null}
        <SelectToolbar composerRef={composerRef} typeToQuote={typeToQuote} />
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
          onRemove={() => {
            crew.closePane();
            if (crew.selected) crew.openConfirm(crew.selected, "remove");
          }}
          onArchive={() => {
            crew.closePane();
            if (crew.selected) crew.openConfirm(crew.selected, "archive-bot");
          }}
          onSetFace={crew.saveAgentFace}
          onSave={crew.saveAgentInfo}
          onSetCli={crew.saveAgentCli}
          onToggleRoutine={crew.toggleRoutine}
          onSkipRoutine={crew.setRoutineSkip}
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
              touchPanels();
              const next = closeFileTab(file, at);
              setFile(next);
              if (!next) forgetPaneWidth();
            }}
            onClose={() => {
              touchPanels();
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
              touchPanels();
              setPeek(null);
              forgetPaneWidth();
            }}
          />
        ) : null}
      </main>
      <ConfirmDialog
        open={crew.confirmOpen}
        kind={crew.confirmKind}
        represents={
          crew.confirmKind === "remove" && crew.confirmId
            ? representing(crew.confirmId, crew.remotes)
            : []
        }
        removingSub={removingSub}
        archiving={(() => {
          if (crew.confirmKind !== "archive-group") return null;
          const group = crew.groups.find((g) => g.id === crew.confirmId);
          return group ? { name: group.name, ...archiveSummary(group, crew.agents) } : null;
        })()}
        deleting={(() => {
          const solo = crew.confirmKind === "delete-archived-bot";
          if (!solo && crew.confirmKind !== "delete-archived") return null;
          const held = crew.archived.find((g) => g.id === crew.confirmId && !!g.solo === solo);
          return held ? { name: held.name, bots: held.bots.length } : null;
        })()}
        archivingBot={(() => {
          if (crew.confirmKind !== "archive-bot") return null;
          const bot = crew.agents.find((a) => a.id === crew.confirmId);
          if (!bot) return null;
          return {
            name: bot.name || bot.id,
            routines: bot.routines?.length ?? 0,
            working: bot.status === "working" || bot.status === "blocked",
            leads: crew.groups.find((g) => g.lead === bot.id)?.name ?? null,
            subs: crew.agents.filter((a) => a.sub?.made_by === bot.id).length,
          };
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
        agents={crew.agents}
        onLoad={crew.loadGroupMemory}
        onSave={crew.saveGroupSettings}
        onSetLead={crew.changeLead}
        onBusy={crew.setGroupSettingsBusy}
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
      <BubbleMenu onOpen={() => crew.hideCtx()} />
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
        typeToQuote={typeToQuote}
        onTypeToQuote={(on) => {
          setTypeToQuote(on);
          saveTypeToQuote(on);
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
        initial={skillAt}
        onClose={() => {
          setSkillsOpen(false);
          setSkillAt(null);
        }}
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
      {forwarding ? (
        <QuickSwitcher
          agents={crew.agents}
          groups={crew.groups}
          order={switchOrderIds}
          recent={recent}
          current={openId}
          forward={{
            head: <ForwardLabel forward={forwarding[0]} agents={crew.agents} />,
            phone: mobile,
          }}
          onPick={(id) => {
            setForwarding(null);
            composerRef.current?.forward(`agent:${id}`, forwarding);
            crew.selectAgent(id);
          }}
          onClose={() => setForwarding(null)}
        />
      ) : null}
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
    <GoneNamesProvider agents={crew.agents}>
      <BotLabelProvider
        groups={crew.groups}
        viewer={crew.selectedKind === "agent" ? crew.selected : null}
      >
        <FileOpenContext.Provider value={fileCtx}>
          <PaneWidthContext.Provider value={paneWidth}>{app}</PaneWidthContext.Provider>
        </FileOpenContext.Provider>
      </BotLabelProvider>
    </GoneNamesProvider>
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
      { type: "action", icon: Columns2, label: t("split.row"), hint: "⌘D", onClick: () => split.split("row") },
      { type: "action", icon: Rows2, label: t("split.col"), hint: "⌘⇧D", onClick: () => split.split("col") },
    ];
    if (split.on) {
      items.push({ type: "sep" }, { type: "action", icon: X, label: t("split.off"), onClick: split.off });
    }
    return items;
  }
  if (ctx.kind === "create") {
    return [
      {
        type: "action",
        icon: Plus,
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
        icon: Users,
        label: t("menu.newGroup"),
        onClick: () => {
          crew.hideCtx();
          crew.openNewGroup();
        },
      },
      {
        type: "action",
        icon: Globe,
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
    // The head of a group on a phone has no button of its own for it.
    if (isMobile()) {
      items.push({
        type: "action",
        icon: Plus,
        label: t("sidebar.groupNewBot"),
        onClick: () => {
          crew.hideCtx();
          crew.openNewBot(id);
        },
      });
    }
    items.push(
      {
        type: "action",
        icon: Pencil,
        label: t("menu.rename"),
        onClick: () => {
          crew.hideCtx();
          if (id) setRenameId(id);
        },
      },
      {
        type: "action",
        icon: Settings,
        label: t("menu.groupSettings"),
        onClick: () => {
          crew.hideCtx();
          if (id) crew.openGroupSettings(id);
        },
      },
      {
        type: "action",
        icon: Archive,
        label: t("menu.archiveGroup"),
        onClick: () => {
          crew.hideCtx();
          if (id) crew.openConfirm(id, "archive-group");
        },
      },
      {
        type: "action",
        icon: Trash2,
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
        icon: MessageSquare,
        label: t("menu.openChat"),
        onClick: () => {
          crew.hideCtx();
          crew.selectAgent(remote.id);
        },
      },
      {
        type: "action",
        icon: Copy,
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
      icon: null,
      label: g.name,
      onClick: () => {
        crew.hideCtx();
        if (id) crew.moveToGroup("agent", id, g.id);
      },
    }));
  if (currentGroup) {
    moveItems.push({
      type: "action",
      icon: null,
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
      icon: Pencil,
      label: t("menu.rename"),
      onClick: () => {
        crew.hideCtx();
        if (id) setRenameBot(id);
      },
    },
    {
      type: "action",
      icon: Info,
      label: t("menu.botInfo"),
      onClick: () => {
        crew.hideCtx();
        if (id) crew.openInfo(id);
      },
    },
    { type: "sep" },
    {
      type: "action",
      icon: Eraser,
      label: t("menu.clearChat"),
      onClick: () => {
        crew.hideCtx();
        if (id) crew.openConfirm(id, "reset");
      },
    },
    {
      type: "action",
      icon: CopyPlus,
      label: t("menu.cloneBot"),
      onClick: () => {
        crew.hideCtx();
        if (id) crew.openClone(id);
      },
    },
    { type: "sep" },
  ];
  if (moveItems.length) {
    items.push({ type: "sub", icon: ArrowRight, label: t("menu.moveToGroup"), items: moveItems });
  }
  items.push({
    type: "action",
    icon: Users,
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
      icon: leads ? StarOff : Star,
      label: leads ? t("menu.clearLead") : t("menu.makeLead"),
      onClick: () => {
        crew.hideCtx();
        if (id) crew.setLead(currentGroup, leads ? null : id);
      },
    });
  }
  items.push({ type: "sep" });
  const sub = crew.agents.find((a) => a.id === id)?.sub;
  if (sub && id) {
    // A sub bot: keep it as a bot of its own, or clear it away now.
    const name = crew.agents.find((a) => a.id === id)?.name || id;
    items.push({
      type: "action",
      icon: Pin,
      label: t("menu.keepSub"),
      onClick: () => {
        crew.hideCtx();
        api.keepSubBot(id).then(
          () => crew.showToast(t("subKeep.done", { name }), "ok", true),
          (err) => crew.showToast(t("subKeep.failed", { error: errMsg(err) }), "error"),
        );
      },
    });
  }
  if (!sub) {
    // A sub bot has its own rules for going.
    items.push({
      type: "action",
      icon: Archive,
      label: t("menu.archiveBot"),
      onClick: () => {
        crew.hideCtx();
        if (id) crew.openConfirm(id, "archive-bot");
      },
    });
  }
  items.push({
    type: "action",
    icon: Trash2,
    label: sub ? t("menu.removeSubNow") : t("menu.deleteBot"),
    danger: true,
    onClick: () => {
      crew.hideCtx();
      if (id) crew.openConfirm(id, "remove");
    },
  });
  return items;
}
