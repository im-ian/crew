import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent,
  type PointerEvent as ReactPointerEvent,
  type Ref,
} from "react";
import { createPortal } from "react-dom";
import { useLocale, useT } from "../LocaleContext";
import { useMobile, useTouch } from "../mobile";
import {
  groupLead,
  groupOrderChanges,
  itemKey,
  parseItemKey,
  railSlots,
  UNGROUPED_ID,
} from "../groups";
import type { AgentInfo, ArchivedGroup, Group, Kind, RemoteInfo, SearchHit } from "../types";
import { listStamp } from "../clock";
import { mentionRuns, mentionText, sameMentionAgents } from "../mentions";
import { useGoneNames, withGoneNames } from "../goneNames";
import { memoHandlers } from "../memoProps";
import { sameValue } from "../stableList";
import { duplicateOrdinals, foldsAt, RAIL_FOLDED } from "../rail";
import {
  isOnline,
  localBefore,
  isRemoteKey,
  loadRemoteFolds,
  loadRemoteLayout,
  localAgents,
  moveRailSection,
  moveRemoteBot,
  placedReps,
  placeRep,
  railSections,
  remoteKey,
  remoteSections,
  representing,
  saveRemoteFolds,
  saveRemoteLayout,
  unplaceRep,
  type RemoteLayout,
  type RemoteSection,
} from "../remote";
import { collapsedGroupMark, groupCount, groupSummary } from "../statusView";
import { Avatar } from "./Avatar";
import { ArchivedGroups } from "./ArchivedGroups";
import { watchCount } from "../watchView";
import { RenameField } from "./RenameField";
import { MentionRunsView } from "./MentionChip";
import { BotLabelProvider, useLabelGroups } from "../BotLabelContext";
import { botLabel, botSearchText } from "../botLabel";
import { listedHits, matchRuns } from "../searchView";
import { PlanUsageButton } from "./PlanUsageBar";
import { WaitTag } from "./WaitingOn";
import { asleepLine, asleepOf, coveredLine, coveredOf } from "../rest";
import { restingOn, waitingFailed, waitingList } from "../statusView";
import {
  ArrowRightLeft,
  ChevronDown,
  Columns2,
  Ellipsis,
  LayoutTemplate,
  Layers,
  ListTodo,
  Plus,
  Rows2,
  Search,
  Settings,
  Star,
  Bookmark,
} from "../icons";
import { followPress, pressWokeWindow } from "../press";
import { clearLineText, clearSpan, nestSubs, type Nest } from "../subBots";
import { undot } from "../i18n";
import { ClearLine } from "./ClearLine";

const RAIL_DEFAULT = 232;
const RAIL_MIN = 176;
const RAIL_MAX = 480;
const RAIL_KEY = "crew.rail-w";
const FOLD_KEY = "crew.rail-folded";

function clampRail(px: number, vw = window.innerWidth): number {
  const max = Math.max(RAIL_MIN, Math.min(RAIL_MAX, Math.floor(vw * 0.5)));
  return Math.min(max, Math.max(RAIL_MIN, Math.round(px)));
}

function loadRail(): number {
  try {
    const raw = localStorage.getItem(RAIL_KEY);
    if (!raw) return RAIL_DEFAULT;
    const n = Number(raw);
    if (!Number.isFinite(n)) return RAIL_DEFAULT;
    return Math.min(RAIL_MAX, Math.max(RAIL_MIN, Math.round(n)));
  } catch {
    return RAIL_DEFAULT;
  }
}

function saveRail(px: number) {
  try {
    localStorage.setItem(RAIL_KEY, String(px));
  } catch {
    /* private mode / quota */
  }
}

function loadFolded(): boolean {
  try {
    return localStorage.getItem(FOLD_KEY) === "on";
  } catch {
    return false;
  }
}

function saveFolded(on: boolean) {
  try {
    localStorage.setItem(FOLD_KEY, on ? "on" : "off");
  } catch {
    /* private mode / quota */
  }
}

function applyRail(px: number) {
  document.documentElement.style.setProperty("--rail-w", `${px}px`);
}

export type RailItem = {
  key: string;
  kind: Kind;
  id: string;
  name: string;
  preview?: string | null;
  /** Set only when another item shares this name. */
  ordinal?: number;
  agent?: AgentInfo;
};

type DropLine = { left: number; top: number; width: number };

type RailDrop =
  | {
      kind: "item";
      groupId: string | null;
      beforeKey: string | null;
      into: boolean;
      line: DropLine | null;
      /** The router section it lands in: only this PC's representative goes there. */
      remote?: string;
    }
  | {
      kind: "group";
      beforeId: string | null;
      line: DropLine | null;
    };

type DragGeom = {
  x: number;
  y: number;
  grabX: number;
  grabY: number;
  width: number;
  armed: boolean;
};

/** A "group" drag moves a rail section: a folder by its id, a router by `remote:alias`. */
type RailDrag = DragGeom &
  (
    | { kind: "item"; key: string; item: RailItem }
    | { kind: "group"; key: string; groupName: string; collapsed: boolean }
  );

function lineAt(rect: DOMRect, before: boolean, inset: number) {
  return {
    left: Math.round(rect.left + inset),
    width: Math.max(32, Math.round(rect.width - inset - 8)),
    top: Math.round(before ? rect.top : rect.bottom),
  };
}

function nextRailRow(row: HTMLElement): HTMLElement | null {
  let n = row.nextElementSibling;
  while (n) {
    if (n instanceof HTMLElement && n.hasAttribute("data-rail-row")) return n;
    n = n.nextElementSibling;
  }
  return null;
}

/**
 * The last row of `row`'s block: a maker and the sub bots shown under it.
 * Those always sit right under their maker, so nothing lands between them.
 */
function blockEnd(row: HTMLElement): HTMLElement {
  let end = row;
  let n = nextRailRow(row);
  while (n && n.classList.contains("sub-nested")) {
    end = n;
    n = nextRailRow(n);
  }
  return end;
}

/** The section after a one-bot loose row. A missing sibling is not the rail's end. */
function afterLooseSection(row: HTMLElement, dragKey: string): string | null {
  const section = row.closest("[data-rail-section]");
  if (!(section instanceof HTMLElement)) return null;
  if (section.closest("[data-rail-remote]")) return null;
  if (!parseItemKey(section.dataset.railSection || "")) return null;
  let n = section.nextElementSibling;
  while (n) {
    if (n instanceof HTMLElement) {
      const key = n.dataset.railSection;
      if (key && key !== dragKey) return key;
    }
    n = n.nextElementSibling;
  }
  return null;
}

function pickClosest(stack: Element[], sel: string): HTMLElement | null {
  for (const node of stack) {
    const hit = node.closest(sel);
    if (hit instanceof HTMLElement) return hit;
  }
  return null;
}

function rowDrop(
  row: HTMLElement,
  y: number,
  dragKey: string,
  groupId: string | null,
): Extract<RailDrop, { kind: "item" }> {
  const key = row.dataset.railRow || null;
  const rect = row.getBoundingClientRect();
  const inset = 8;
  const before = !row.classList.contains("sub-nested") && y < rect.top + rect.height * 0.5;
  if (before) {
    return {
      kind: "item",
      groupId,
      beforeKey: key,
      into: false,
      line: lineAt(rect, true, inset),
    };
  }
  // Below a maker or one of its sub bots: past the whole block.
  const end = blockEnd(row);
  const next = nextRailRow(end);
  let insertBefore = next?.dataset.railRow || null;
  if (insertBefore === dragKey && next) {
    insertBefore = nextRailRow(blockEnd(next))?.dataset.railRow || null;
  }
  if (!insertBefore && groupId == null) {
    insertBefore = afterLooseSection(end, dragKey);
  }
  return {
    kind: "item",
    groupId,
    beforeKey: insertBefore,
    into: false,
    line: lineAt(end === row ? rect : end.getBoundingClientRect(), false, inset),
  };
}

/**
 * Where a bot on this PC lands. A router's section takes only the bot that
 * represents this PC there (`reps`, its aliases); for any other it is no drop.
 */
/**
 * The row under the pointer. Rows sit a few pixels apart, and a pointer in
 * that gap still means the row next to it, not the end of the group.
 */
function rowNear(stack: Element[], x: number, y: number): HTMLElement | null {
  return (
    pickClosest(stack, "[data-rail-row]") ??
    pickClosest(document.elementsFromPoint(x, y - ROW_GAP_REACH), "[data-rail-row]") ??
    pickClosest(document.elementsFromPoint(x, y + ROW_GAP_REACH), "[data-rail-row]") ??
    rowAcross(stack, y)
  );
}

/**
 * The row at this height when the pointer is left of it: a sub bot's row is
 * set in under its maker, and that margin belongs to no row.
 */
function rowAcross(stack: Element[], y: number): HTMLElement | null {
  const box = pickClosest(stack, "[data-rail-group], [data-rail-section]");
  if (!box) return null;
  const r = box.getBoundingClientRect();
  if (r.width <= 0) return null;
  const row = pickClosest(document.elementsFromPoint(r.left + r.width / 2, y), "[data-rail-row]");
  return row && box.contains(row) ? row : null;
}

// Half of .rail-row's margin-bottom, and one more, so every point in the gap reaches a row.
const ROW_GAP_REACH = 3;

function hitRailTarget(
  x: number,
  y: number,
  dragKey: string,
  reps: readonly string[],
): RailDrop | null {
  const stack = document.elementsFromPoint(x, y);
  const router = pickClosest(stack, "[data-rail-remote]");
  if (router) {
    const alias = router.dataset.railRemote || "";
    if (!reps.includes(alias)) return null;
    const row = rowNear(stack, x, y);
    if (row && router.contains(row)) return { ...rowDrop(row, y, dragKey, null), remote: alias };
    return { kind: "item", groupId: null, beforeKey: null, into: true, line: null, remote: alias };
  }
  const row = rowNear(stack, x, y);
  if (row) {
    const groupEl = row.closest("[data-rail-group]");
    const groupId =
      groupEl instanceof HTMLElement ? groupEl.dataset.railGroup || null : null;
    return rowDrop(row, y, dragKey, groupId);
  }

  const head = pickClosest(stack, "[data-rail-group-head]");
  if (head) {
    return {
      kind: "item",
      groupId: head.dataset.railGroupHead || null,
      beforeKey: null,
      into: true,
      line: null,
    };
  }

  const empty = pickClosest(stack, "[data-rail-empty]");
  if (empty) {
    const groupEl = empty.closest("[data-rail-group]");
    const groupId =
      groupEl instanceof HTMLElement ? groupEl.dataset.railGroup || null : null;
    return { kind: "item", groupId, beforeKey: null, into: true, line: null };
  }

  const group = pickClosest(stack, "[data-rail-group]");
  if (group) {
    return {
      kind: "item",
      groupId: group.dataset.railGroup || null,
      beforeKey: null,
      into: true,
      line: null,
    };
  }

  const ungrouped = pickClosest(stack, "[data-rail-ungrouped]");
  if (ungrouped) {
    return { kind: "item", groupId: null, beforeKey: null, into: true, line: null };
  }

  return null;
}

/** A router's bot moves among that router's bots and nowhere else. */
function hitRemoteRow(x: number, y: number, dragKey: string, alias: string): RailDrop | null {
  const row = rowNear(document.elementsFromPoint(x, y), x, y);
  const section = row?.closest<HTMLElement>("[data-rail-remote]");
  if (!row || section?.dataset.railRemote !== alias) return null;
  return rowDrop(row, y, dragKey, null);
}

/**
 * Section reorder: a folder, a loose bot, and a router move among each other.
 * A loose bot can sit between folders. Dropping one on a folder's rows still
 * files it into that folder; that path is not this one.
 */
function hitGroupTarget(y: number, dragId: string, order: string[]): RailDrop {
  const sections = [...document.querySelectorAll<HTMLElement>("[data-rail-section]")].filter(
    (el) => el.dataset.railSection && el.dataset.railSection !== dragId,
  );
  let beforeId: string | null = null;
  let anchor: HTMLElement | null = null;
  let before = true;
  for (const section of sections) {
    const key = section.dataset.railSection || null;
    const head = section.querySelector<HTMLElement>(
      "[data-rail-group-head], [data-rail-remote-head]",
    );
    const headRect = (head ?? section).getBoundingClientRect();
    if (y < headRect.top + headRect.height * 0.5) {
      beforeId = key;
      anchor = section;
      break;
    }
  }
  if (!anchor) {
    const all = document.querySelectorAll<HTMLElement>("[data-rail-section]");
    anchor = all[all.length - 1] ?? null;
    before = false;
  }
  const changes = groupOrderChanges(order, dragId, beforeId);
  return {
    kind: "group",
    beforeId,
    line: changes && anchor ? lineAt(anchor.getBoundingClientRect(), before, 8) : null,
  };
}

function autoScrollLists(y: number) {
  const lists = document.querySelector(".rail-lists");
  if (!(lists instanceof HTMLElement)) return;
  const r = lists.getBoundingClientRect();
  const edge = 36;
  if (y < r.top + edge) {
    lists.scrollTop -= Math.max(6, (r.top + edge - y) * 0.4);
  } else if (y > r.bottom - edge) {
    lists.scrollTop += Math.max(6, (y - (r.bottom - edge)) * 0.4);
  }
}

type Props = {
  agents: AgentInfo[];
  /** Routers this PC is on. Their bots come from `agents`, by `remote`. */
  remotes?: RemoteInfo[];
  /** Groups put away with their bots. */
  archived?: readonly ArchivedGroup[];
  onRestoreArchived?: (entry: ArchivedGroup) => void;
  onDeleteArchived?: (entry: ArchivedGroup) => void;
  groups: Group[];
  ungrouped: string[];
  /** Folder ids and loose bot keys, when a bot sits between folders. */
  order?: string[];
  selected: string | null;
  selectedKind: Kind;
  query: string;
  searchHits?: SearchHit[];
  renamingId: string | null;
  onQuery: (q: string) => void;
  onSearchHit?: (hit: SearchHit) => void;
  onSelectAgent: (id: string) => void;
  onCreateMenu: (e: MouseEvent) => void;
  /** The split button beside the add button. */
  onSplitMenu?: (e: MouseEvent) => void;
  /** The way the chat is split, which the split button shows. */
  splitDir?: "row" | "col" | null;
  /** Bots in a split half besides the open chat: marked more lightly than it. */
  splitShown?: readonly string[];
  /**
   * A bot dragged over the chat: its id while there, null when it leaves.
   * `drop` is the release, which splits the chat with it.
   */
  onChatDrag?: (id: string | null, x: number, y: number, drop: boolean) => void;
  onAgentCtx: (e: MouseEvent, id: string) => void;
  onGroupCtx: (e: MouseEvent, id: string) => void;
  onGroupMenu: (e: MouseEvent, id: string) => void;
  onGroupNewBot: (id: string) => void;
  onToggleGroup: (id: string) => void;
  /** The group new bots go to with ⌘⇧N; a click anywhere in it but the chevron. */
  focusedGroup?: string | null;
  onFocusGroup?: (id: string) => void;
  onRenameGroup: (id: string, name: string) => void;
  onStartRenameGroup: (id: string) => void;
  onRenameAgent: (id: string, name: string) => void;
  /** A bot whose menu asked to rename it: its row opens the name field. */
  renameBot?: string | null;
  /** The row took `renameBot`; the ask can be forgotten. */
  onRenameBotTaken?: () => void;
  onRenameDone: () => void;
  /** `then` runs once the move is made: at once, or after the user says yes
      to moving a group's lead out of it (never, if they cancel). */
  onMove: (
    kind: Kind,
    id: string,
    groupId: string | null,
    beforeKey?: string | null,
    then?: () => void,
  ) => void;
  onReorderGroup: (id: string, beforeId: string | null) => void;
  unread?: string[];
  /** Agent ids whose composer still holds unsent text. */
  drafting?: string[];
  searchRef?: Ref<HTMLInputElement>;
  onOpenSettings?: () => void;
  onOpenTemplates?: () => void;
  /** The templates window is up: its button shows pressed. */
  templatesOpen?: boolean;
  /** Drawn as a phone's drawer: never folded, never dragged wider. */
  drawer?: boolean;
  /** How many messages are bookmarked, and whether their list is showing. */
  bookmarks?: number;
  bookmarksOpen?: boolean;
  onOpenBookmarks?: () => void;
};

function matches(parts: Array<string | null | undefined>, query: string): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  return parts.filter(Boolean).join(" ").toLowerCase().includes(q);
}

function toItems(agents: AgentInfo[]): RailItem[] {
  const ordinals = duplicateOrdinals(agents);
  const items: RailItem[] = [];
  for (const a of agents) {
    items.push({
      key: itemKey("agent", a.id),
      kind: "agent",
      id: a.id,
      name: a.name || a.id,
      preview: a.preview,
      agent: a,
      ordinal: ordinals.get(a.id),
    });
  }
  return items;
}

function orderItems(items: RailItem[], order: string[], locale: string): RailItem[] {
  const byKey = new Map(items.map((item) => [item.key, item]));
  const out: RailItem[] = [];
  const seen = new Set<string>();
  for (const key of order) {
    const item = byKey.get(key);
    if (!item || seen.has(key)) continue;
    out.push(item);
    seen.add(key);
  }
  const rest = items.filter((item) => !seen.has(item.key));
  rest.sort((a, b) => a.name.localeCompare(b.name, locale));
  return out.concat(rest);
}

function SidebarView({
  agents,
  remotes = [],
  archived = [],
  onRestoreArchived,
  onDeleteArchived,
  groups,
  ungrouped,
  order,
  selected,
  selectedKind,
  query,
  searchHits = [],
  renamingId,
  onQuery,
  onSearchHit,
  onSelectAgent,
  onCreateMenu,
  onSplitMenu,
  splitDir,
  splitShown = [],
  onChatDrag,
  onAgentCtx,
  onGroupCtx,
  onGroupMenu,
  onGroupNewBot,
  onToggleGroup,
  focusedGroup = null,
  onFocusGroup,
  onRenameGroup,
  onStartRenameGroup,
  onRenameAgent,
  renameBot = null,
  onRenameBotTaken,
  onRenameDone,
  onMove,
  onReorderGroup,
  unread = [],
  drafting = [],
  searchRef,
  onOpenSettings,
  onOpenTemplates,
  templatesOpen = false,
  drawer = false,
  bookmarks = 0,
  bookmarksOpen = false,
  onOpenBookmarks,
}: Props) {
  const t = useT();
  const gone = useGoneNames();
  const named = useMemo(() => withGoneNames(agents, gone), [agents, gone]);
  // Rows move with a mouse; a finger only scrolls the rail (beginDrag).
  const touch = useTouch();
  const { locale } = useLocale();
  const day = new Date().toDateString();
  // Rebuilding the list numbers every duplicate name and re-sorts each group;
  // a drag re-renders this on every pointermove and none of it can change.
  // Where routers and their bots sit is this PC's, so it is kept here.
  const [remoteLayout, setRemoteLayout] = useState(loadRemoteLayout);
  const sections = useMemo(
    () => remoteSections(agents, remotes, locale, remoteLayout.bots),
    [agents, remotes, locale, remoteLayout.bots],
  );
  // A representative put in its router's section is not in the local list too.
  const placed = useMemo(() => placedReps(sections), [sections]);
  const local = useMemo(
    () => localAgents(agents).filter((a) => !placed.has(a.id)),
    [agents, placed],
  );
  const built = useMemo(() => toItems(local), [local]);
  const localKeys = useMemo(
    () => railSlots(groups, ungrouped, local, order),
    [groups, ungrouped, local, order],
  );
  const railKeys = useMemo(
    () =>
      railSections(
        localKeys,
        sections.map((s) => s.alias),
        remoteLayout.sections,
      ),
    [localKeys, sections, remoteLayout.sections],
  );
  const localKeySet = useMemo(() => new Set(localKeys), [localKeys]);
  const hit = (item: RailItem) =>
    matches(
      [
        item.agent ? botSearchText(item.agent, groups) : null,
        item.agent?.title,
        item.agent?.role,
        item.agent?.remote,
        // The row shows resolved names, so the query has to see them too.
        mentionText(item.preview || "", named, groups),
      ],
      query,
    );
  const all = built.filter(hit);
  const byKey = new Map(all.map((item) => [item.key, item]));
  const used = new Set<string>();
  const grouped = groups.map((group) => {
    const items: RailItem[] = [];
    for (const key of group.items) {
      const item = byKey.get(key);
      if (!item) continue;
      items.push(item);
      used.add(key);
    }
    return { group, items };
  });
  const ungroupedItems = orderItems(
    all.filter((item) => !used.has(item.key)),
    ungrouped,
    locale,
  );
  const searching = !!query.trim();
  const remoteShown = sections
    .map((section) => ({ section, items: toItems(section.bots).filter(hit) }))
    .filter(({ items }) => !searching || items.length);
  const empty = !all.length && !remoteShown.length;
  const hits = searching ? listedHits(searchHits) : [];
  const [remoteFolds, setRemoteFolds] = useState(loadRemoteFolds);
  const groupByKey = new Map(grouped.map((g) => [g.group.id, g]));
  const remoteByKey = new Map(remoteShown.map((r) => [remoteKey(r.section.alias), r]));
  // The sections on screen, top to bottom, for telling whether a drop moves one.
  const looseByKey = new Map(ungroupedItems.map((item) => [item.key, item]));
  const shownKeys = railKeys.filter((key) =>
    key === UNGROUPED_ID
      ? ungroupedItems.length > 0
      : looseByKey.has(key) || groupByKey.has(key) || remoteByKey.has(key),
  );

  function keepRemoteLayout(next: RemoteLayout) {
    setRemoteLayout(next);
    saveRemoteLayout(next);
  }

  // A folder's place among folders is the layout's; next to a router it is this PC's.
  function reorderSection(key: string, beforeKey: string | null) {
    const next = moveRailSection(remoteLayout, railKeys, sections, key, beforeKey);
    if (!isRemoteKey(key)) {
      const before = localBefore(next.sections, key, localKeySet);
      const loose = parseItemKey(key);
      if (loose) onMoveRef.current(loose.kind, loose.id, null, before);
      else onReorderGroupRef.current(key, before);
    }
    if (sections.length) keepRemoteLayout(next);
  }

  function toggleRemote(alias: string) {
    setRemoteFolds((prev) => {
      const next = prev.includes(alias) ? prev.filter((a) => a !== alias) : [...prev, alias];
      saveRemoteFolds(next);
      return next;
    });
  }

  // Folding keeps the open width, so opening the rail again lands where it was.
  const [foldedPref, setFoldedState] = useState(loadFolded);
  // A drawer on a phone is always open wide; the fold is kept for the desktop.
  const folded = foldedPref && !drawer;
  const [preferredRail, setPreferredRail] = useState(loadRail);
  const [viewW, setViewW] = useState(() => window.innerWidth);
  const railW = clampRail(preferredRail, viewW);
  const shownW = folded ? RAIL_FOLDED : railW;
  const dragRail = useRef<{
    startX: number;
    startW: number;
    /** The open width before the drag, kept if the drag ends folded. */
    startPref: number;
    startFolded: boolean;
  } | null>(null);
  const foldedRef = useRef(folded);
  foldedRef.current = folded;

  useLayoutEffect(() => {
    applyRail(shownW);
  }, [shownW]);

  function setFolded(on: boolean, persist: boolean) {
    setFoldedState(on);
    if (persist) saveFolded(on);
    // The folded rail has no field to show a filter in, so it lists every bot.
    if (on && query) onQuery("");
  }

  const [renamingAgent, setRenamingAgent] = useState<string | null>(null);
  // A name being edited needs the open rail to be readable.
  useEffect(() => {
    const groupOpen = !!renamingId && groups.some((g) => g.id === renamingId);
    if (folded && (groupOpen || renamingAgent)) setFolded(false, true);
  }, [folded, renamingId, renamingAgent, groups]);
  useEffect(() => {
    if (renamingId) setRenamingAgent(null);
  }, [renamingId]);

  useEffect(() => {
    function onWin() {
      setViewW(window.innerWidth);
    }
    window.addEventListener("resize", onWin);
    return () => window.removeEventListener("resize", onWin);
  }, []);

  function setRail(next: number, persist: boolean) {
    const stored = clampRail(next);
    setPreferredRail(stored);
    setFolded(false, persist);
    if (persist) saveRail(stored);
  }

  function onRailPointerDown(e: ReactPointerEvent<HTMLDivElement>) {
    if (e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    e.currentTarget.setPointerCapture(e.pointerId);
    dragRail.current = {
      startX: e.clientX,
      startW: shownW,
      startPref: preferredRail,
      startFolded: folded,
    };
    document.documentElement.classList.add("rail-resizing");
  }

  function onRailPointerMove(e: ReactPointerEvent<HTMLDivElement>) {
    const drag = dragRail.current;
    if (!drag) return;
    const next = drag.startW + (e.clientX - drag.startX);
    if (foldsAt(next)) setFolded(true, false);
    else setRail(next, false);
  }

  function onRailPointerUp(e: ReactPointerEvent<HTMLDivElement>) {
    const drag = dragRail.current;
    if (!drag) return;
    dragRail.current = null;
    document.documentElement.classList.remove("rail-resizing");
    try {
      e.currentTarget.releasePointerCapture(e.pointerId);
    } catch {
      /* already released */
    }
    // Passing the floor on the way to folding clamped the width to it; an
    // open rail that ends folded opens again at the width it had.
    const keep = foldedRef.current && !drag.startFolded;
    setPreferredRail((w) => {
      const next = keep ? drag.startPref : w;
      saveRail(next);
      return next;
    });
    saveFolded(foldedRef.current);
  }

  function onRailKeyDown(e: ReactKeyboardEvent<HTMLDivElement>) {
    const step = e.shiftKey ? 32 : 16;
    if (e.key === "ArrowLeft") {
      e.preventDefault();
      if (folded) return;
      if (railW <= RAIL_MIN) setFolded(true, true);
      else setRail(preferredRail - step, true);
    } else if (e.key === "ArrowRight") {
      e.preventDefault();
      if (folded) setFolded(false, true);
      else setRail(preferredRail + step, true);
    } else if (e.key === "Home") {
      e.preventDefault();
      setRail(RAIL_MIN, true);
    } else if (e.key === "End") {
      e.preventDefault();
      setRail(RAIL_MAX, true);
    } else if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      setRail(RAIL_DEFAULT, true);
    }
  }

  const [drag, setDrag] = useState<RailDrag | null>(null);
  const [drop, setDrop] = useState<RailDrop | null>(null);
  // A bot on this PC being dragged, which can land among the loose bots.
  const localDrag = drag?.kind === "item" && drag.armed && !drag.item.agent?.remote;
  const dragRef = useRef<RailDrag | null>(null);
  const dropRef = useRef<RailDrop | null>(null);
  const didDrag = useRef(false);
  const stopListen = useRef<(() => void) | null>(null);
  const expandTimer = useRef<number | null>(null);
  const expandFor = useRef<string | null>(null);
  const onMoveRef = useRef(onMove);
  const onReorderGroupRef = useRef(onReorderGroup);
  const onToggleGroupRef = useRef(onToggleGroup);
  const onChatDragRef = useRef(onChatDrag);
  onChatDragRef.current = onChatDrag;
  onMoveRef.current = onMove;
  onReorderGroupRef.current = onReorderGroup;
  onToggleGroupRef.current = onToggleGroup;

  useEffect(() => {
    return () => {
      stopListen.current?.();
      if (expandTimer.current) window.clearTimeout(expandTimer.current);
      document.documentElement.classList.remove("rail-dragging");
    };
  }, []);

  function select(item: RailItem) {
    onSelectAgent(item.id);
  }

  function ctx(e: MouseEvent, item: RailItem) {
    onAgentCtx(e, item.id);
  }

  function clearExpandTimer() {
    if (expandTimer.current) {
      window.clearTimeout(expandTimer.current);
      expandTimer.current = null;
    }
    expandFor.current = null;
  }

  function queueExpand(groupId: string | null, into: boolean) {
    if (!into || !groupId) {
      clearExpandTimer();
      return;
    }
    if (expandFor.current === groupId) return;
    clearExpandTimer();
    expandFor.current = groupId;
    expandTimer.current = window.setTimeout(() => {
      const collapsed = document.querySelector(
        `[data-rail-group="${groupId}"] .group-head.collapsed`,
      );
      if (collapsed) onToggleGroupRef.current(groupId);
    }, 450);
  }

  function endDrag(apply: boolean) {
    const d = dragRef.current;
    const t = dropRef.current;
    clearExpandTimer();
    stopListen.current?.();
    stopListen.current = null;
    document.documentElement.classList.remove("rail-dragging");
    dragRef.current = null;
    dropRef.current = null;
    setDrag(null);
    setDrop(null);
    if (!apply) didDrag.current = false;
    if (!apply || !d || !t) return;
    if (d.kind === "group") {
      if (t.kind === "item") {
        const loose = parseItemKey(d.key);
        if (!loose) return;
        if (t.remote) {
          const beforeId = t.beforeKey ? (parseItemKey(t.beforeKey)?.id ?? null) : null;
          keepRemoteLayout(placeRep(remoteLayout, sections, t.remote, loose.id, beforeId));
          return;
        }
        if (!t.groupId) return;
        onMoveRef.current(loose.kind, loose.id, t.groupId, t.beforeKey);
        if (sections.length) {
          keepRemoteLayout({
            sections: railKeys.filter((k) => k !== d.key),
            bots: remoteLayout.bots,
          });
        }
        return;
      }
      reorderSection(d.key, t.beforeId);
      return;
    }
    if (t.kind !== "item" || t.beforeKey === d.key) return;
    const parsed = parseItemKey(d.key);
    if (!parsed) return;
    const alias = d.item.agent?.remote;
    const beforeId = t.beforeKey ? (parseItemKey(t.beforeKey)?.id ?? null) : null;
    if (alias) {
      keepRemoteLayout(moveRemoteBot(remoteLayout, sections, alias, parsed.id, beforeId));
      return;
    }
    if (t.remote) {
      const remote = t.remote;
      const place = () => keepRemoteLayout(placeRep(remoteLayout, sections, remote, parsed.id, beforeId));
      // Out of its folder too: a folder is who a representative hands work to.
      if (groups.some((g) => g.items.includes(d.key))) {
        onMoveRef.current(parsed.kind, parsed.id, null, null, place);
      } else {
        place();
      }
      return;
    }
    if (placed.has(parsed.id)) keepRemoteLayout(unplaceRep(remoteLayout, sections, parsed.id));
    const before =
      t.beforeKey && isRemoteKey(t.beforeKey)
        ? localBefore(shownKeys, t.beforeKey, localKeySet)
        : t.beforeKey;
    const into = t.into ? t.groupId : null;
    onMoveRef.current(parsed.kind, parsed.id, t.groupId, before, () => {
      if (!into) return;
      const collapsed = document.querySelector(`[data-rail-group="${into}"] .group-head.collapsed`);
      if (collapsed) onToggleGroupRef.current(into);
    });
  }

  function beginDrag(
    e: ReactPointerEvent<HTMLElement>,
    pending: RailDrag,
    locate: (x: number, y: number) => RailDrop | null,
  ) {
    if (e.button !== 0 || searching) return;
    // A finger on the rail scrolls it; rows are moved with a mouse.
    if (e.pointerType === "touch") return;
    // A press on the label hits the text node, which has no closest().
    const hit = e.target instanceof Element ? e.target : e.currentTarget;
    if (hit.closest("input, textarea, a")) return;
    // The press that brings the window to the front only picks the row.
    if (pressWokeWindow()) return;
    // A press still followed (its release never came) is let go first.
    if (dragRef.current) endDrag(false);
    const rowEl = e.currentTarget;
    const pointerId = e.pointerId;
    dragRef.current = pending;
    didDrag.current = false;

    // A bot carried past the rail goes to the chat, not between the rows.
    const bot = onChatDragRef.current ? dragBotId(pending) : null;
    let overChat = false;
    stopListen.current = followPress(
      { pointerId, x: e.clientX, y: e.clientY },
      {
        arm() {
          const cur = dragRef.current;
          if (cur) cur.armed = true;
          didDrag.current = true;
          document.documentElement.classList.add("rail-dragging");
          try {
            rowEl.setPointerCapture(pointerId);
          } catch {
            /* already released */
          }
        },
        move(ev) {
          const cur = dragRef.current;
          if (!cur) return;
          ev.preventDefault();
          const next: RailDrag = {
            ...cur,
            x: ev.clientX,
            y: ev.clientY,
            armed: true,
          };
          dragRef.current = next;
          setDrag(next);
          const wasOver = overChat;
          overChat = !!bot && chatAt(ev.clientX, ev.clientY);
          if (overChat || wasOver) {
            onChatDragRef.current?.(overChat ? bot : null, ev.clientX, ev.clientY, false);
          }
          if (!overChat) autoScrollLists(ev.clientY);
          const target = overChat ? null : locate(ev.clientX, ev.clientY);
          dropRef.current = target;
          setDrop(target);
          if (target?.kind === "item") {
            queueExpand(target.groupId, target.into);
          } else {
            clearExpandTimer();
          }
        },
        drop(ev, armed) {
          const dropped = armed && overChat ? bot : null;
          endDrag(armed);
          if (overChat) onChatDragRef.current?.(dropped, ev.clientX, ev.clientY, true);
          if (armed) window.setTimeout(() => {
            didDrag.current = false;
          }, 0);
        },
        // Esc, a press given up, the window left or the button found up: nothing lands.
        cancel() {
          if (overChat) onChatDragRef.current?.(null, 0, 0, true);
          endDrag(false);
        },
      },
    );
  }

  function onRowPointerDown(e: ReactPointerEvent<HTMLButtonElement>, item: RailItem) {
    const rect = e.currentTarget.getBoundingClientRect();
    const alias = item.agent?.remote;
    const reps = alias ? [] : representing(item.id, remotes);
    // A loose bot is its own section, so it can sit between folders. Landing
    // on a folder's rows or header still files it into that folder, and a
    // representative can land in its own router.
    if (!alias && looseByKey.has(item.key)) {
      beginDrag(
        e,
        {
          kind: "group",
          key: item.key,
          groupName: item.name,
          collapsed: false,
          x: e.clientX,
          y: e.clientY,
          grabX: e.clientX - rect.left,
          grabY: e.clientY - rect.top,
          width: rect.width,
          armed: false,
        },
        (x, y) => {
          const into = hitRailTarget(x, y, item.key, reps);
          if (into?.kind === "item" && (into.groupId || into.remote)) return into;
          return hitGroupTarget(y, item.key, shownKeys);
        },
      );
      return;
    }
    beginDrag(
      e,
      {
        kind: "item",
        key: item.key,
        item,
        x: e.clientX,
        y: e.clientY,
        grabX: e.clientX - rect.left,
        grabY: e.clientY - rect.top,
        width: rect.width,
        armed: false,
      },
      (x, y) => {
        if (alias) return hitRemoteRow(x, y, item.key, alias);
        const hit = hitRailTarget(x, y, item.key, reps);
        if (hit) return hit;
        // The gap between sections pulls the bot out and parks it there.
        const section = hitGroupTarget(y, item.key, shownKeys);
        if (section.kind !== "group") return section;
        return {
          kind: "item" as const,
          groupId: null,
          beforeKey: section.beforeId,
          into: false,
          line: section.line,
        };
      },
    );
  }

  function onGroupPointerDown(
    e: ReactPointerEvent<HTMLDivElement>,
    key: string,
    name: string,
    collapsed: boolean,
  ) {
    const rect = e.currentTarget.getBoundingClientRect();
    const order = shownKeys;
    beginDrag(
      e,
      {
        kind: "group",
        key,
        groupName: name,
        collapsed,
        x: e.clientX,
        y: e.clientY,
        grabX: e.clientX - rect.left,
        grabY: e.clientY - rect.top,
        width: rect.width,
        armed: false,
      },
      (_x, y) => hitGroupTarget(y, key, order),
    );
  }

  function startAgentRename(id: string) {
    if (renamingId) onRenameDone();
    setRenamingAgent(id);
  }

  // The bot's menu asks for its name field; the row opens it, unfolding the rail if folded.
  useEffect(() => {
    if (!renameBot) return;
    onRenameBotTaken?.();
    if (!agents.some((a) => a.id === renameBot && !a.remote)) return;
    // A row in a folded-away folder is not drawn: the folder opens first.
    const folder = groups.find(
      (g) => g.collapsed && g.items.includes(`agent:${renameBot}`) && groupLead(g) !== renameBot,
    );
    if (folder) onToggleGroup(folder.id);
    startAgentRename(renameBot);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [renameBot]);

  function renameProps(item: RailItem) {
    const remote = !!item.agent?.remote;
    const editing = !remote && renamingAgent === item.id;
    return {
      renaming: editing,
      onStartRename: remote ? undefined : () => startAgentRename(item.id),
      onRename: (name: string) => {
        setRenamingAgent(null);
        void onRenameAgent(item.id, name);
      },
      onCancelRename: () => setRenamingAgent((cur) => (cur === item.id ? null : cur)),
      onPointerDown:
        searching || editing
          ? undefined
          : (e: ReactPointerEvent<HTMLButtonElement>) => onRowPointerDown(e, item),
    };
  }

  function renderFolder({ group, items }: { group: Group; items: RailItem[] }) {
    if (searching && !items.length) return null;
    const hidden = !searching && group.collapsed;
    const showEmpty = !hidden && !items.length && !searching;
    const lead = groupLead(group);
    const row = (item: RailItem, nest?: Nest) => (
      <ItemRow
        day={day}
        key={item.key}
        item={item}
        nest={nest}
        compact={folded}
        agents={agents}
        represents={representing(item.id, remotes)}
        lead={item.id === lead}
        active={selectedKind === item.kind && selected === item.id}
        shown={item.kind === "agent" && splitShown.includes(item.id)}
        unread={unread.includes(item.key)}
        drafting={drafting.includes(item.id)}
        dragging={drag?.kind === "item" && drag.key === item.key && drag.armed}
        onSelect={() => {
          if (didDrag.current) return;
          select(item);
        }}
        onContextMenu={(e) => ctx(e, item)}
        {...renameProps(item)}
      />
    );
    return (
      <section
        key={group.id}
        className={
          "rail-section grouped" +
          (drop?.kind === "item" && drop.groupId === group.id && drop.into
            ? " drop-into"
            : "") +
          (drag?.kind === "group" && drag.key === group.id && drag.armed
            ? " dragging"
            : "")
        }
        data-rail-group={group.id}
        data-rail-section={group.id}
        onClickCapture={(e) => {
          // The chevron only folds; anything else in the group focuses it.
          if (didDrag.current) return;
          if (e.target instanceof Element && e.target.closest(".group-toggle")) return;
          onFocusGroup?.(group.id);
        }}
      >
        <GroupHead
          group={group}
          agents={agents}
          focused={focusedGroup === group.id}
          compact={folded}
          renaming={renamingId === group.id}
          searching={searching}
          dropInto={
            drop?.kind === "item" && drop.groupId === group.id && drop.into
          }
          onToggle={() => {
            if (didDrag.current) return;
            onToggleGroup(group.id);
          }}
          onPointerDown={
            searching || renamingId === group.id
              ? undefined
              : (e) => onGroupPointerDown(e, group.id, group.name, group.collapsed)
          }
          onStartRename={() => {
            setRenamingAgent(null);
            onStartRenameGroup(group.id);
          }}
          onRename={(name) => {
            onRenameGroup(group.id, name);
            onRenameDone();
          }}
          onCancelRename={onRenameDone}
          onContextMenu={(e) => onGroupCtx(e, group.id)}
          onMenu={(e) => onGroupMenu(e, group.id)}
          onNewBot={() => onGroupNewBot(group.id)}
        />
        {hidden ? (
          // A collapsed group still shows its lead; picking it opens the chat only.
          items.filter((item) => item.id === lead).map((item) => row(item))
        ) : showEmpty ? (
          <div className="empty-rail" data-rail-empty="1">
            {t(touch ? "sidebar.emptyGroup" : "sidebar.dropHere")}
          </div>
        ) : (
          // A sub bot sits right under the bot that made it, when that one is here;
          // the lead is never one.
          nestSubs(items, lead).map(({ item, nest }) => row(item, nest))
        )}
      </section>
    );
  }

  function renderLooseBot(item: RailItem) {
    return (
      <section
        key={item.key}
        className={
          "rail-section loose" +
          (drag?.kind === "group" && drag.key === item.key && drag.armed ? " dragging" : "")
        }
        data-rail-ungrouped="1"
        data-rail-section={item.key}
      >
        <ItemRow
          day={day}
          item={item}
          compact={folded}
          agents={agents}
          represents={representing(item.id, remotes)}
          active={selectedKind === item.kind && selected === item.id}
          shown={item.kind === "agent" && splitShown.includes(item.id)}
          unread={unread.includes(item.key)}
          drafting={drafting.includes(item.id)}
          dragging={false}
          onSelect={() => {
            if (didDrag.current) return;
            select(item);
          }}
          onContextMenu={(e) => ctx(e, item)}
          {...renameProps(item)}
        />
      </section>
    );
  }

  function renderLoose() {
    if (!ungroupedItems.length && !localDrag) return null;
    return (
      <section
        key={UNGROUPED_ID}
        className={
          "rail-section" +
          (drop?.kind === "item" && drop.groupId === null && drop.into
            ? " drop-into"
            : "")
        }
        data-rail-ungrouped="1"
        data-rail-section={UNGROUPED_ID}
      >
        {ungroupedItems.map((item) => (
          <ItemRow
            day={day}
            key={item.key}
            item={item}
            compact={folded}
            agents={agents}
            represents={representing(item.id, remotes)}
            active={selectedKind === item.kind && selected === item.id}
            shown={item.kind === "agent" && splitShown.includes(item.id)}
            unread={unread.includes(item.key)}
            drafting={drafting.includes(item.id)}
            dragging={drag?.kind === "item" && drag.key === item.key && drag.armed}
            onSelect={() => {
              if (didDrag.current) return;
              select(item);
            }}
            onContextMenu={(e) => ctx(e, item)}
            {...renameProps(item)}
          />
        ))}
        {!ungroupedItems.length && localDrag ? (
          <div className="empty-rail" data-rail-empty="1">
            {t("sidebar.ungroupDrop")}
          </div>
        ) : null}
      </section>
    );
  }

  function renderRouter({ section, items }: { section: RemoteSection; items: RailItem[] }) {
    const hidden = !searching && remoteFolds.includes(section.alias);
    const key = remoteKey(section.alias);
    return (
      <section
        key={key}
        className={
          "rail-section grouped remote-section" +
          (drop?.kind === "item" && drop.remote === section.alias && drop.into
            ? " drop-into"
            : "") +
          (drag?.kind === "group" && drag.key === key && drag.armed ? " dragging" : "")
        }
        data-rail-section={key}
        data-rail-remote={section.alias}
      >
        <RemoteHead
          section={section}
          compact={folded}
          collapsed={hidden}
          onToggle={() => {
            if (didDrag.current) return;
            toggleRemote(section.alias);
          }}
          onPointerDown={
            searching ? undefined : (e) => onGroupPointerDown(e, key, section.alias, hidden)
          }
        />
        {hidden ? null : items.length ? (
          items.map((item) => (
            <ItemRow
              day={day}
              key={item.key}
              item={item}
              compact={folded}
              agents={agents}
              represents={item.agent?.remote ? undefined : representing(item.id, remotes)}
              active={selectedKind === item.kind && selected === item.id}
              shown={item.kind === "agent" && splitShown.includes(item.id)}
              unread={unread.includes(item.key)}
              drafting={drafting.includes(item.id)}
              dragging={drag?.kind === "item" && drag.key === item.key && drag.armed}
              onSelect={() => {
                if (didDrag.current) return;
                select(item);
              }}
              onContextMenu={(e) => ctx(e, item)}
              {...renameProps(item)}
            />
          ))
        ) : folded ? null : (
          <div className="empty-rail">{t("sidebar.remoteEmpty")}</div>
        )}
      </section>
    );
  }

  return (
    <aside className={folded ? "folded" : undefined}>
      <div className="drag-top" data-tauri-drag-region />
      <div className="search-row" data-tauri-drag-region="deep">
        {/* A folded rail keeps the field in the tree so ⌘F can still reach
            it; focusing it opens the rail. */}
        <label className="search-field rail-search">
        <Search size={14} />
        <input
          ref={searchRef}
          className="search"
          type="search"
          placeholder={t("sidebar.search")}
          title={t("sidebar.searchTitle")}
          autoComplete="off"
          spellCheck={false}
          value={query}
          onChange={(e) => onQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key !== "Escape" || e.nativeEvent.isComposing) return;
            // The first Escape clears the query, the next leaves the field.
            e.preventDefault();
            if (query) onQuery("");
            else e.currentTarget.blur();
          }}
          tabIndex={folded ? -1 : undefined}
          onFocus={() => {
            if (folded) setFolded(false, true);
          }}
        />
        </label>
        {folded ? (
          <button
            type="button"
            className="icon-btn search-open"
            title={t("sidebar.searchTitle")}
            aria-label={t("sidebar.search")}
            onClick={(e) =>
              e.currentTarget
                .closest(".search-row")
                ?.querySelector<HTMLInputElement>(".search")
                ?.focus()
            }
          >
            <Search />
          </button>
        ) : null}
        {onSplitMenu ? (
          <button
            type="button"
            className={"icon-btn" + (splitDir ? " is-on" : "")}
            title={t("split.menu")}
            aria-label={t("split.menu")}
            onClick={(e) => {
              e.preventDefault();
              e.stopPropagation();
              onSplitMenu(e);
            }}
          >
            {splitDir === "col" ? <Rows2 /> : <Columns2 />}
          </button>
        ) : null}
        <button
          type="button"
          className="icon-btn"
          title={t("sidebar.add")}
          aria-label={t("sidebar.add")}
          onClick={(e) => {
            e.preventDefault();
            e.stopPropagation();
            onCreateMenu(e);
          }}
        >
          <Plus />
        </button>
      </div>
      {onOpenBookmarks ? (
        <button
          type="button"
          className={"rail-bookmarks" + (bookmarksOpen ? " active" : "")}
          aria-current={bookmarksOpen ? "page" : undefined}
          aria-label={bookmarks ? `${t("bookmark.title")} ${bookmarks}` : t("bookmark.title")}
          title={folded ? t("bookmark.title") : undefined}
          onClick={onOpenBookmarks}
        >
          <Bookmark size={16} fill={bookmarksOpen ? "currentColor" : "none"} />
          <span className="rail-bookmarks-name">{t("bookmark.title")}</span>
          {bookmarks ? <span className="rail-bookmarks-count">{bookmarks}</span> : null}
        </button>
      ) : null}
      <div className="rail-lists">
        {empty && hits.length ? null : empty ? (
          <div className="empty-rail">
            {agents.length ? t("sidebar.noResults") : t("sidebar.empty")}
          </div>
        ) : (
          <>
            {railKeys.map((key) => {
              if (key === UNGROUPED_ID) return renderLoose();
              const loose = looseByKey.get(key);
              if (loose) return renderLooseBot(loose);
              const router = remoteByKey.get(key);
              if (router) return renderRouter(router);
              const folder = groupByKey.get(key);
              return folder ? renderFolder(folder) : null;
            })}
          </>
        )}
        {hits.length ? (
          <section className="search-hits" aria-label={t("search.messages")}>
            <div className="search-hits-head">
              {t("search.messages")}
              <span className="search-hits-count">{hits.length}</span>
            </div>
            {hits.map((hit) => (
              <SearchHitRow
                key={hit.kind + hit.id}
                hit={hit}
                query={query}
                agent={agents.find((a) => a.id === hit.bot)}
                groups={groups}
                onOpen={() => onSearchHit?.(hit)}
              />
            ))}
          </section>
        ) : null}
      </div>
      {archived.length && !folded && onRestoreArchived && onDeleteArchived ? (
        <ArchivedGroups groups={archived} onRestore={onRestoreArchived} onDelete={onDeleteArchived} />
      ) : null}
      {onOpenSettings ? (
        <div className="rail-foot">
          <button
            type="button"
            className="icon-btn"
            title={t("sidebar.settingsTitle")}
            aria-label={t("sidebar.settings")}
            onClick={onOpenSettings}
          >
            <Settings />
          </button>
          {onOpenTemplates ? (
            <button
              type="button"
              className={"icon-btn" + (templatesOpen ? " is-on" : "")}
              title={t("sidebar.templates")}
              aria-label={t("sidebar.templates")}
              aria-pressed={templatesOpen}
              onClick={onOpenTemplates}
            >
              <LayoutTemplate />
            </button>
          ) : null}
          <PlanUsageButton agents={agents} />
        </div>
      ) : null}
      <div
        className="rail-resize"
        role="separator"
        aria-orientation="vertical"
        aria-label={t("sidebar.resize")}
        aria-valuemin={RAIL_FOLDED}
        aria-valuemax={RAIL_MAX}
        aria-valuenow={shownW}
        tabIndex={0}
        onPointerDown={onRailPointerDown}
        onPointerMove={onRailPointerMove}
        onPointerUp={onRailPointerUp}
        onPointerCancel={onRailPointerUp}
        onDoubleClick={() => setRail(RAIL_DEFAULT, true)}
        onKeyDown={onRailKeyDown}
      />
      {drag?.armed
        ? createPortal(
            <>
              {drop?.line &&
              (drop.kind === "group" || drop.beforeKey !== drag.key) ? (
                <div
                  className="rail-drop-line"
                  style={{
                    left: drop.line.left,
                    top: drop.line.top,
                    width: drop.line.width,
                  }}
                />
              ) : null}
              <div
                className="rail-ghost"
                style={{
                  width: drag.width,
                  left: drag.x - drag.grabX,
                  top: drag.y - drag.grabY,
                  ["--ghost-ox" as string]: `${drag.grabX}px`,
                  ["--ghost-oy" as string]: `${drag.grabY}px`,
                }}
              >
                {drag.kind === "group" && !looseByKey.has(drag.key) ? (
                  <div
                    className={
                      "group-head" +
                      (isRemoteKey(drag.key) ? " remote-head" : "") +
                      (drag.collapsed ? " collapsed" : "") +
                      (folded ? " compact" : "")
                    }
                  >
                    <span className="group-toggle" aria-hidden>
                      <ChevronDown className="group-chevron" size={14} />
                    </span>
                    <span className="group-name">{drag.groupName}</span>
                  </div>
                ) : (
                  <ItemRow
                    day={day}
                    item={drag.kind === "item" ? drag.item : looseByKey.get(drag.key)!}
                    agents={agents}
                    compact={folded}
                    lead={
                      drag.kind === "item" &&
                      groups.some((g) => groupLead(g) === drag.item.id)
                    }
                    ghost
                  />
                )}
              </div>
            </>,
            document.body,
          )
        : null}
    </aside>
  );
}

export const Sidebar = memoHandlers(SidebarView);

/** Two rows of one bot that draw the same line. */
function sameItem(a: RailItem, b: RailItem): boolean {
  return (
    a.key === b.key &&
    a.name === b.name &&
    a.preview === b.preview &&
    a.ordinal === b.ordinal &&
    sameValue(a.agent, b.agent)
  );
}

// A working bot's preview and time change many times a second: only its own row draws again.
export const ItemRow = memoHandlers(ItemRowView, {
  item: sameItem,
  // A row reads the other bots for their names and faces; one that waits reads their state too.
  agents: (a, b, row) => (waitingList(row.item.agent).length ? a === b : sameMentionAgents(a, b)),
});

function GroupHead({
  group,
  agents,
  focused,
  compact,
  renaming,
  searching,
  dropInto,
  onToggle,
  onStartRename,
  onRename,
  onCancelRename,
  onContextMenu,
  onMenu,
  onNewBot,
  onPointerDown,
}: {
  group: Group;
  agents: AgentInfo[];
  focused?: boolean;
  /** The folded rail: the chevron, and the status dot when there is one. The name is on hover. */
  compact?: boolean;
  renaming: boolean;
  searching: boolean;
  dropInto?: boolean;
  onToggle: () => void;
  onStartRename: () => void;
  onRename: (name: string) => void;
  onCancelRename: () => void;
  onContextMenu: (e: MouseEvent) => void;
  onMenu: (e: MouseEvent) => void;
  onNewBot: () => void;
  onPointerDown?: (e: ReactPointerEvent<HTMLDivElement>) => void;
}) {
  const t = useT();
  // Search opens the rows, so the dot would only repeat what is already listed.
  const mark = searching ? null : collapsedGroupMark(group, agents);
  const markTitle = mark
    ? t("sidebar.groupFold", { working: mark.working, attention: mark.attention })
    : "";
  // A folded group says what is going on inside it, in words. The folded rail
  // has no room for words, so it keeps its dot.
  const summary = searching || compact ? null : groupSummary(group, agents);
  const summaryTitle = summary
    ? t("sidebar.groupFold", { working: summary.working, attention: summary.attention })
    : "";
  const count = groupCount(group, agents);
  // A finger gets one button; the new bot is the first thing in its menu.
  const mobile = useMobile();

  return (
    <div
      className={
        "group-head" +
        (!searching && group.collapsed ? " collapsed" : "") +
        (focused ? " focused" : "") +
        (dropInto ? " drop-into" : "") +
        (compact ? " compact" : "")
      }
      data-rail-group-head={group.id}
      title={compact ? group.name : group.path || undefined}
      onPointerDown={onPointerDown}
      onContextMenu={(e) => {
        e.preventDefault();
        e.stopPropagation();
        onContextMenu(e);
      }}
    >
      <button
        type="button"
        className="group-toggle"
        title={
          compact
            ? group.name
            : group.collapsed
              ? t("sidebar.expand")
              : t("sidebar.collapse")
        }
        aria-label={group.collapsed ? t("sidebar.expand") : t("sidebar.collapse")}
        onClick={onToggle}
      >
        <ChevronDown className="group-chevron" size={14} />
      </button>
      {renaming ? (
        <RenameField
          value={group.name}
          className="group-name-input"
          label={t("menu.rename")}
          onCommit={onRename}
          onCancel={onCancelRename}
        />
      ) : (
        <>
          <button
            type="button"
            className="group-name"
            onDoubleClick={(e) => {
              e.preventDefault();
              onStartRename();
            }}
          >
            <span className="group-name-text">{group.name}</span>
            {count && !compact ? (
              <span className="group-count" title={t("sidebar.groupBots", { n: count })}>
                {count}
              </span>
            ) : null}
            {compact && mark ? (
              <span
                className={"group-fold-dot is-" + mark.tone}
                title={markTitle}
                aria-label={markTitle}
                role="img"
              />
            ) : null}
            {summary ? (
              <span className="group-summary" title={summaryTitle} aria-label={summaryTitle} role="img">
                {summary.attention ? (
                  <span className="group-summary-item is-asking">
                    {t("sidebar.groupAsking", { n: summary.attention })}
                  </span>
                ) : null}
                {summary.working ? (
                  <span className="group-summary-item is-working">
                    <i aria-hidden />
                    {t("sidebar.groupWorking", { n: summary.working })}
                  </span>
                ) : null}
              </span>
            ) : null}
          </button>
          {mobile ? null : (
            <button
              type="button"
              className="group-more"
              title={t("sidebar.groupNewBot")}
              aria-label={t("sidebar.groupNewBot")}
              onPointerDown={(e) => e.stopPropagation()}
              onClick={(e) => {
                e.preventDefault();
                e.stopPropagation();
                onNewBot();
              }}
            >
              <Plus size={14} />
            </button>
          )}
          <button
            type="button"
            className="group-more"
            title={t("sidebar.groupMenu")}
            aria-label={t("sidebar.groupMenu")}
            onPointerDown={(e) => e.stopPropagation()}
            onClick={(e) => {
              e.preventDefault();
              e.stopPropagation();
              onMenu(e);
            }}
          >
            <Ellipsis size={14} />
          </button>
        </>
      )}
    </div>
  );
}

/** A router's head. It moves like a folder's; its rows are the router's, so nothing renames. */
function RemoteHead({
  section,
  compact,
  collapsed,
  onToggle,
  onPointerDown,
}: {
  section: RemoteSection;
  compact?: boolean;
  collapsed: boolean;
  onToggle: () => void;
  onPointerDown?: (e: ReactPointerEvent<HTMLDivElement>) => void;
}) {
  const t = useT();
  const connected = section.remote?.connected;
  const state =
    connected === undefined
      ? ""
      : connected
        ? t("sidebar.remoteConnected")
        : t("sidebar.remoteDisconnected");
  const label = state ? `${section.alias} · ${state}` : section.alias;
  return (
    <div
      className={
        "group-head remote-head" + (collapsed ? " collapsed" : "") + (compact ? " compact" : "")
      }
      data-rail-remote-head={section.alias}
      title={compact ? label : section.remote?.url || undefined}
      onPointerDown={onPointerDown}
    >
      <button
        type="button"
        className="group-toggle"
        title={compact ? label : collapsed ? t("sidebar.expand") : t("sidebar.collapse")}
        aria-label={collapsed ? t("sidebar.expand") : t("sidebar.collapse")}
        onClick={onToggle}
      >
        <ChevronDown className="group-chevron" size={14} />
      </button>
      <button type="button" className="group-name" onClick={onToggle}>
        <span className="group-name-text">{section.alias}</span>
        {connected === undefined ? null : (
          <span
            className={"remote-conn" + (connected ? " is-on" : "")}
            title={state}
            aria-label={state}
            role="img"
          />
        )}
      </button>
    </div>
  );
}

function SearchHitRow({
  hit,
  query,
  agent,
  groups,
  onOpen,
}: {
  hit: SearchHit;
  query: string;
  agent?: AgentInfo;
  groups: Group[];
  onOpen: () => void;
}) {
  const t = useT();
  const { locale } = useLocale();
  const ts = hit.ts || 0;
  const stamp = listStamp(ts, locale);
  const routine = hit.kind === "routine";
  const label = agent ? botLabel(agent, groups) : hit.title;
  const tag = routine ? t("search.routine") : hit.kind === "tool" ? t("search.tool") : "";
  return (
    <button
      type="button"
      className="search-hit"
      onMouseDown={(e) => {
        if (e.button === 0) e.preventDefault();
      }}
      onClick={onOpen}
    >
      <Avatar
        id={agent?.id ?? hit.bot ?? hit.id}
        name={label}
        src={agent?.avatar}
        shape={agent?.avatar_shape}
        color={agent?.avatar_color}
      />
      <span className="search-hit-text">
        <span className="search-hit-head">
          <span className="search-hit-title">{label}</span>
          {tag ? <span className="search-hit-kind">{tag}</span> : null}
          {stamp ? (
            <time className="rail-stamp" dateTime={new Date(ts).toISOString()}>
              {stamp}
            </time>
          ) : null}
        </span>
        <span className="search-hit-snippet">
          {routine ? <b className="search-hit-name">{hit.title}</b> : null}
          {matchRuns(hit.snippet, query).map((run, i) =>
            run.match ? <mark key={i}>{run.text}</mark> : run.text,
          )}
        </span>
      </span>
    </button>
  );
}

function ItemRowView({
  item,
  agents,
  compact,
  active,
  shown,
  unread,
  drafting,
  dragging,
  ghost,
  renaming,
  represents = [],
  lead = false,
  nest,
  day: _day,
  onSelect,
  onContextMenu,
  onPointerDown,
  onStartRename,
  onRename,
  onCancelRename,
}: {
  item: RailItem;
  agents: AgentInfo[];
  /** Routers this local bot stands in for. */
  represents?: string[];
  /** Leads its sidebar group: a star on the face. */
  lead?: boolean;
  /** A sub bot drawn under the bot that made it; `last` ends the tree line. */
  nest?: Nest;
  /** Today's date: a row drawn yesterday says its time anew. */
  day?: string;
  /** The folded rail: the face alone, the name on hover. */
  compact?: boolean;
  active?: boolean;
  /** On screen in the other split half: a lighter mark than `active`. */
  shown?: boolean;
  unread?: boolean;
  drafting?: boolean;
  dragging?: boolean;
  ghost?: boolean;
  renaming?: boolean;
  onSelect?: () => void;
  onContextMenu?: (e: MouseEvent) => void;
  onPointerDown?: (e: ReactPointerEvent<HTMLButtonElement>) => void;
  onStartRename?: () => void;
  onRename?: (name: string) => void;
  onCancelRename?: () => void;
}) {
  const a = item.agent;
  const t = useT();
  const { locale } = useLocale();
  const labelGroups = useLabelGroups();
  const gone = useGoneNames();
  const named = useMemo(() => withGoneNames(agents, gone), [agents, gone]);
  const ts = a?.last_ts || 0;
  const stamp = listStamp(ts, locale);
  // ItemRow re-renders on every pointermove while a drag is armed, so the scan
  // does not want to run per frame per visible row.
  const previewRuns = useMemo(
    () => mentionRuns(item.preview || "", named, labelGroups),
    [item.preview, named, labelGroups],
  );
  const remote = !!a?.remote;
  const online = isOnline(a);
  const watches = watchCount(a);
  // On the folded rail the star takes the corner the exited dot uses, and
  // greys out for it.
  const exited = a?.status === "exited";
  const waits = waitingList(a);
  // Out of its plan: the face sleeps, the row goes translucent, and the line
  // under the name says which AI and when it ends. Covered by another AI it
  // stays awake and keeps its usual line: only that AI's mark on its face
  // says so, and the tooltips of the mark and the line spell it out.
  const asleep = asleepOf(a);
  const covered = coveredOf(a);
  const restLine = asleep ? asleepLine(asleep, t) : "";
  const coverNote = covered ? coveredLine(covered, t) : undefined;
  const taskText = (a?.task ?? "").trim();
  // A sub bot made the group's lead drops the chip and the indent. Crew
  // makes it a plain bot (no `sub`) as it leads, so the rest goes with the
  // next list.
  const clears = !remote && !!a?.sub;
  const sub = clears && !lead;
  const maker = sub ? agents.find((x) => x.id === a?.sub?.made_by) : undefined;
  const subTitle = sub ? t("sidebar.subOf", { name: maker?.name || a?.sub?.made_by || "" }) : "";
  // While this bot is at the work, the line under the name is that work.
  // Asleep still says why. Idle, it is the last message again.
  const onTask =
    taskText.length > 0 &&
    !restLine &&
    (a?.status === "working" || a?.status === "blocked" || watches > 0);
  const face = (
    <Avatar
      id={item.id}
      name={item.name}
      src={a?.avatar}
      shape={a?.avatar_shape}
      color={a?.avatar_color}
      badge={(lead && compact && exited ? undefined : a?.status) || undefined}
      status={a?.status}
      asleep={!!asleep}
      waiting={restingOn(a).length > 0}
      overlay={
        remote ? (
          <span className={"badge remote-dot" + (online ? " is-on" : "")} />
        ) : covered && !(lead && compact) ? (
          // Which AI it is shows in the chat header, and an API key only in
          // the tooltip; here only that another one stands in.
          <span className="cover-chip" title={coverNote} aria-hidden>
            <ArrowRightLeft size={10} strokeWidth={2.6} />
          </span>
        ) : lead && compact ? (
          // The folded rail has no name to put the star beside.
          <span
            className={"lead-star" + (exited ? " is-exited" : "")}
            title={t("sidebar.groupLead")}
          >
            <Star size={14} />
          </span>
        ) : null
      }
    />
  );
  // For the folded rail's label: the row itself keeps it current (ClearLine).
  const clearSpanNow = clears && !restLine && !onTask ? clearSpan(a?.clears_at, Date.now()) : null;
  const clearText = clearSpanNow ? clearLineText(clearSpanNow, t) : "";
  const repLabel = represents.length
    ? t("sidebar.represents", { alias: represents.join(", ") })
    : "";
  // The words before the preview: a sub bot, a bot that waits for the user's
  // answer, a bot that stopped. They sit in the same place with the same shape.
  const waitsUser = !!a && !remote && !restLine && (a.asking || a.status === "blocked");
  const stopped = !!a && !remote && !restLine && !waitsUser && (a.status === "exited" || !!a.failed);
  const preview = restLine ? (
    <div className="agent-preview rest-line is-asleep">{restLine}</div>
  ) : onTask ? (
    <div className="agent-preview task-line" title={coverNote ? `${taskText}\n${coverNote}` : taskText}>
      <ListTodo size={12} />
      <span>{taskText}</span>
    </div>
  ) : clears && a?.clears_at ? (
    <ClearLine at={a.clears_at} />
  ) : item.preview ? (
    <div className="agent-preview" title={coverNote}>
      {/* The preview is this bot's chat, so its group is the one left off. */}
      <BotLabelProvider viewer={item.id}>
        <MentionRunsView runs={previewRuns} />
      </BotLabelProvider>
    </div>
  ) : null;
  const dot = unread && !compact;
  const hasLine = !!(sub || waitsUser || stopped || preview || dot);
  const line2 =
    hasLine || !compact ? (
      <div className={"rail-line2" + (hasLine ? "" : " is-marks")}>
        {sub ? (
          <span className="rail-word is-sub sub-chip" title={subTitle}>
            {t("sidebar.subChip")}
          </span>
        ) : null}
        {waitsUser ? (
          <span className="rail-word is-asking" title={t("sidebar.wordAskingTitle")}>
            {t("sidebar.wordAsking")}
          </span>
        ) : null}
        {stopped ? (
          <span className="rail-word is-stopped" title={t("sidebar.wordStoppedTitle")}>
            {t("sidebar.wordStopped")}
          </span>
        ) : null}
        {preview}
        {/* What else the row says about the bot, here and not beside the name:
            the name keeps its room whatever the rail's width. */}
        <span className="rail-marks">
          {!compact && drafting ? (
            <span className="draft-mark" title={t("sidebar.draft")} aria-label={t("sidebar.draft")}>
              <Ellipsis size={14} />
            </span>
          ) : null}
          {!compact && watches ? (
            <span className="watch-count" title={t("sidebar.watchCount", { count: watches })}>
              <Layers size={11} strokeWidth={2.4} />
              {watches}
            </span>
          ) : null}
          {!compact && represents.length ? (
            <span className="rep-mark" title={repLabel}>
              {represents.join(" · ")}
            </span>
          ) : null}
          {/* Mounted whatever the status, so a face folds out as its bot answers. */}
          {!compact && a ? <WaitTag ids={waits} failed={waitingFailed(a)} agents={agents} /> : null}
        </span>
        {dot ? <span className="unread-dot is-inline" aria-hidden /> : null}
      </div>
    ) : null;
  const inner = (
    <>
      {face}
      <div className="rail-row-text">
        {/* A double click anywhere on the name line edits it, not only on the letters. */}
        <div
          className="agent-name"
          onDoubleClick={
            onStartRename && !renaming
              ? (e) => {
                  e.preventDefault();
                  e.stopPropagation();
                  onStartRename();
                }
              : undefined
          }
        >
          <span className="agent-name-label">
            {lead ? (
              <span className="lead-mark" title={t("sidebar.groupLead")}>
                <Star size={14} />
              </span>
            ) : null}
            {renaming ? (
              <RenameField
                value={item.name}
                className="agent-name-input"
                label={t("menu.rename")}
                onCommit={(name) => onRename?.(name)}
                onCancel={() => onCancelRename?.()}
              />
            ) : (
              <span className="agent-name-text">{item.name}</span>
            )}
            {item.ordinal ? (
              <span className="name-ordinal">#{item.ordinal}</span>
            ) : null}
          </span>
          {stamp ? (
            <time className="rail-stamp" dateTime={new Date(ts).toISOString()}>
              {stamp}
            </time>
          ) : null}
        </div>
        {line2}
      </div>
      {/* The folded rail has no text column to put the dot under. */}
      {unread && compact ? <span className="unread-dot" aria-hidden /> : null}
    </>
  );
  const label = undot(
      (item.ordinal ? `${item.name} #${item.ordinal}` : item.name) +
      (remote ? ` · ${online ? t("sidebar.online") : t("sidebar.offline")}` : "") +
      (lead ? ` · ${t("sidebar.groupLead")}` : "") +
      (sub ? ` · ${subTitle}` : "") +
      (waitsUser ? ` · ${t("sidebar.wordAsking")}` : stopped ? ` · ${t("sidebar.wordStopped")}` : "") +
      (repLabel ? ` · ${repLabel}` : "") +
      (watches ? ` · ${t("sidebar.watchCount", { count: watches })}` : "") +
      (restLine ? ` · ${restLine}` : onTask ? ` · ${taskText}` : clearText ? ` · ${clearText}` : "") +
      (coverNote ? ` · ${coverNote}` : "") +
      (drafting ? ` · ${t("sidebar.draft")}` : ""),
  );
  if (ghost) {
    return (
      <div className={"rail-row" + (compact ? " compact" : "")} aria-hidden>
        {inner}
      </div>
    );
  }
  const rowClass =
    "rail-row" +
    (compact ? " compact" : "") +
    (active ? " active" : shown ? " in-split" : "") +
    (unread ? " unread" : "") +
    (dragging ? " dragging" : "") +
    (asleep ? " is-asleep" : "") +
    (online ? "" : " is-offline") +
    (nest ? " sub-nested" + (nest === "last" ? " sub-last" : "") : "");
  const rowTitle = compact ? label : remote ? `${a?.remote}/${item.name}` : undefined;
  const onRowContext = (e: MouseEvent) => {
    e.preventDefault();
    e.stopPropagation();
    onContextMenu?.(e);
  };
  // An input cannot sit inside the row button.
  if (renaming) {
    return (
      <div
        className={rowClass}
        data-rail-row={item.key}
        title={rowTitle}
        aria-label={compact ? label : undefined}
        onContextMenu={onRowContext}
      >
        {inner}
      </div>
    );
  }
  return (
    <button
      type="button"
      className={rowClass}
      data-rail-row={item.key}
      title={rowTitle}
      aria-label={compact ? label : undefined}
      onMouseDown={(e) => {
        if (e.button === 0) e.preventDefault();
      }}
      onClick={(e) => {
        // The second click of a double-click renames, so it must not pull the caret back.
        if (e.detail > 1) return;
        onSelect?.();
      }}
      onContextMenu={onRowContext}
      onPointerDown={onPointerDown}
      onDragStart={(e) => e.preventDefault()}
    >
      {inner}
    </button>
  );
}

/** The bot a rail drag carries, if it is one: a folder carries none. */
function dragBotId(d: RailDrag): string | null {
  if (d.kind === "item") return d.item.kind === "agent" ? d.item.id : null;
  return parseItemKey(d.key)?.id ?? null;
}

function chatAt(x: number, y: number): boolean {
  const r = document.querySelector("main")?.getBoundingClientRect();
  return !!r && x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
}
