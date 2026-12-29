import type { AgentInfo, Group, Kind } from "./types";

export const UNGROUPED_ID = "__ungrouped";

export type RailLayout = {
  groups: Group[];
  ungrouped: string[];
  /**
   * Top-level keys, top to bottom: folder ids and loose `agent:` keys.
   * Absent means every folder, then every loose bot.
   */
  order?: string[];
};

export function itemKey(kind: Kind, id: string): string {
  return `${kind}:${id}`;
}

export function parseItemKey(key: string): { kind: Kind; id: string } | null {
  const i = key.indexOf(":");
  if (i <= 0) return null;
  const kind = key.slice(0, i);
  const id = key.slice(i + 1);
  if (kind !== "agent" || !id) return null;
  return { kind, id };
}

export function normalizeGroups(raw: unknown): RailLayout {
  if (!Array.isArray(raw)) return { groups: [], ungrouped: [] };
  const out: Group[] = [];
  const seen = new Set<string>();
  const ungrouped: string[] = [];
  const order: string[] = [];
  const looseSeen = new Set<string>();
  for (const row of raw) {
    if (!row || typeof row !== "object") continue;
    const g = row as Partial<Group>;
    const id = typeof g.id === "string" ? g.id.trim() : "";
    const items = Array.isArray(g.items)
      ? g.items.filter((k): k is string => typeof k === "string" && !!parseItemKey(k))
      : [];
    if (id === UNGROUPED_ID) {
      for (const key of uniqueKeys(items)) {
        if (looseSeen.has(key)) continue;
        looseSeen.add(key);
        ungrouped.push(key);
        order.push(key);
      }
      continue;
    }
    const name = typeof g.name === "string" ? g.name.trim() : "";
    if (!id || !name || seen.has(id)) continue;
    seen.add(id);
    const path = typeof g.path === "string" ? g.path.trim() : "";
    const next: Group = {
      id,
      name,
      collapsed: !!g.collapsed,
      items: uniqueKeys(items),
    };
    if (path) next.path = path;
    if (g.worktree === "on" || g.worktree === "off") next.worktree = g.worktree;
    const lead = typeof g.lead === "string" ? g.lead.trim() : "";
    if (lead && next.items.includes(itemKey("agent", lead))) next.lead = lead;
    out.push(next);
    order.push(id);
  }
  return applyOrder(out, order);
}

/** Last path segment. A trailing slash is the picker's, not part of the name. */
export function folderName(path: string): string {
  const trimmed = path.trim().replace(/[\\/]+$/, "");
  const cut = Math.max(trimmed.lastIndexOf("/"), trimmed.lastIndexOf("\\"));
  return (cut >= 0 ? trimmed.slice(cut + 1) : trimmed).trim();
}

/** Working folder a group gives its bots. Blank is the same as none. */
export function groupCwd(
  group: { path?: string | null } | null | undefined,
): string | null {
  const path = group?.path?.trim() ?? "";
  return path || null;
}

export type GroupWorktree = "on" | "off";

/** How this group separates working folders. A group with no value yet reads as on. */
export function groupWorktree(group: Group | null | undefined): GroupWorktree {
  return group?.worktree === "off" ? "off" : "on";
}

/** Set whether a group's bots use a worktree. */
export function setGroupWorktree(
  layout: RailLayout,
  id: string,
  choice: GroupWorktree,
): RailLayout {
  return {
    groups: layout.groups.map((g) => {
      if (g.id !== id) return g;
      return { ...g, worktree: choice };
    }),
    ungrouped: layout.ungrouped,
    ...(layout.order ? { order: layout.order } : {}),
  };
}

/** Give a group a working folder, or take it away with a blank one. */
export function setGroupFolder(layout: RailLayout, id: string, path: string): RailLayout {
  const folder = path.trim();
  return {
    groups: layout.groups.map((g) => {
      if (g.id !== id) return g;
      if (folder) return { ...g, path: folder };
      const { path: _gone, ...rest } = g;
      return rest;
    }),
    ungrouped: layout.ungrouped,
    ...(layout.order ? { order: layout.order } : {}),
  };
}

function persistedGroup(g: Group): Group {
  let next = g;
  const path = groupCwd(g);
  if (!path && g.path != null) {
    const { path: _gone, ...rest } = next;
    next = rest;
  } else if (path) {
    next = { ...next, path };
  }
  if (next.worktree === "on" || next.worktree === "off") return next;
  if (next.worktree == null) return next;
  const { worktree: _gone, ...rest } = next;
  return rest;
}

/** The bot that leads `group`, while it still sits there. */
export function groupLead(group: Group): string | null {
  const lead = group.lead;
  if (!lead || !group.items.includes(itemKey("agent", lead))) return null;
  return lead;
}

/** The group bot `id` leads, when moving it to the group `to` takes it out
    of there and so leaves that group with no lead. `to` is null for out of
    every group, or into a group made for it. */
export function leadLeft(groups: Group[], kind: Kind, id: string, to: string | null): Group | null {
  if (kind !== "agent") return null;
  const from = groups.find((g) => g.items.includes(itemKey("agent", id)));
  if (!from || from.id === to || groupLead(from) !== id) return null;
  return from;
}

/** Make `botId` lead its group, or clear the lead with null. A bot outside
    the group cannot lead it. */
export function setGroupLead(
  layout: RailLayout,
  groupId: string,
  botId: string | null,
): RailLayout {
  return {
    groups: layout.groups.map((g) => {
      if (g.id !== groupId) return g;
      if (botId && g.items.includes(itemKey("agent", botId))) return { ...g, lead: botId };
      const { lead: _gone, ...rest } = g;
      return rest;
    }),
    ungrouped: layout.ungrouped,
    ...(layout.order ? { order: layout.order } : {}),
  };
}

/** Clear each lead that moved out of its group or was deleted. Groups that
    keep theirs are returned as they were. */
export function settleLeads(layout: RailLayout): RailLayout {
  if (!layout.groups.some((g) => g.lead != null && groupLead(g) == null)) return layout;
  return {
    groups: layout.groups.map((g) => {
      if (g.lead == null || groupLead(g) != null) return g;
      const { lead: _gone, ...rest } = g;
      return rest;
    }),
    ungrouped: layout.ungrouped,
    ...(layout.order ? { order: layout.order } : {}),
  };
}

export function toPersist(layout: RailLayout): Group[] {
  const byId = new Map(
    layout.groups.filter((g) => g.id !== UNGROUPED_ID).map((g) => [g.id, g]),
  );
  const out: Group[] = [];
  let bucket: string[] = [];
  const flush = () => {
    if (!bucket.length) return;
    out.push({
      id: UNGROUPED_ID,
      name: "",
      collapsed: false,
      items: bucket,
    });
    bucket = [];
  };
  for (const key of orderedSlots(layout)) {
    const group = byId.get(key);
    if (group) {
      flush();
      out.push(persistedGroup(group));
    } else if (parseItemKey(key)) {
      bucket.push(key);
    }
  }
  flush();
  return out;
}

/** Folders a bot just wrote. Folders the window already has stay as they are,
    so this poll cannot undo a rename or a drag that is still only local. */
export function adoptNewGroups(local: RailLayout, remoteRaw: unknown): RailLayout | null {
  const remote = normalizeGroups(remoteRaw);
  const known = new Set(local.groups.map((g) => g.id));
  const fresh = remote.groups.filter((g) => g.id !== UNGROUPED_ID && !known.has(g.id));
  if (fresh.length === 0) return null;
  const taken = new Set<string>();
  const ordered = [...fresh]
    .reverse()
    .map((g) => {
      const items = uniqueKeys(g.items.filter((k) => !taken.has(k)));
      for (const key of items) taken.add(key);
      return { ...g, items };
    })
    .reverse();
  const keys = new Set(ordered.flatMap((g) => g.items));
  const groups = [
    ...local.groups
      .filter((g) => g.id !== UNGROUPED_ID)
      .map((g) => ({ ...g, items: g.items.filter((k) => !keys.has(k)) })),
    ...ordered,
  ];
  const ungrouped = local.ungrouped.filter((k) => !keys.has(k));
  if (!local.order) return { groups, ungrouped };
  const ids = new Set(groups.map((g) => g.id));
  const loose = new Set(ungrouped);
  const order = local.order.filter((k) => ids.has(k) || loose.has(k));
  for (const g of ordered) {
    if (!order.includes(g.id)) order.push(g.id);
  }
  return applyOrder(groups, order);
}

/**
 * Bots the daemon moved between folders the window already has (`crew agent
 * add --group`, `crew group join|leave`): the file says where they are now.
 * Only bots the list has move, so a bot is never placed before it exists
 * (the next prune would drop it and write that back), and a folder the window
 * lacks is `adoptNewGroups`' to take. A bot the file has loose and the window
 * has nowhere is shown loose already. Read the file only after the window's
 * own writes have landed, or this undoes a drag still on its way.
 */
export function adoptMovedBots(
  local: RailLayout,
  remoteRaw: unknown,
  known: ReadonlySet<string>,
): RailLayout | null {
  const remote = normalizeGroups(remoteRaw);
  const there = new Map<string, string | null>();
  for (const g of remote.groups) for (const k of g.items) there.set(k, g.id);
  for (const k of remote.ungrouped) if (!there.has(k)) there.set(k, null);
  const here = new Map<string, string | null>();
  for (const g of local.groups) for (const k of g.items) here.set(k, g.id);
  for (const k of local.ungrouped) if (!here.has(k)) here.set(k, null);
  const folders = new Set(local.groups.map((g) => g.id));
  const moves: [string, string | null][] = [];
  for (const [key, to] of there) {
    const item = parseItemKey(key);
    if (!item || !known.has(item.id)) continue;
    if (to !== null && !folders.has(to)) continue;
    const from = here.get(key);
    if (from === to || (to === null && from === undefined)) continue;
    moves.push([key, to]);
  }
  if (moves.length === 0) return null;
  const moved = new Set(moves.map(([key]) => key));
  const groups = local.groups.map((g) => {
    const items = g.items.filter((k) => !moved.has(k));
    for (const [key, to] of moves) if (to === g.id) items.push(key);
    return { ...g, items };
  });
  const slots = orderedSlots(local).filter((k) => !moved.has(k));
  for (const [key, to] of moves) if (to === null) slots.push(key);
  return settleLeads(applyOrder(groups, slots));
}

/**
 * Leads changed outside the window since it last read or wrote the file
 * (`crew group lead`, a lead handing on, the group settings' lead, which go
 * through the daemon): the file's lead stands, as the daemon's merge of a
 * window save keeps it. A group whose lead the window changed too keeps the
 * window's. A lead whose bot the window does not have in that group yet
 * waits for it, so the lead is never dropped as a stray. A lead taken in
 * sits first in its group; with none, the order stays.
 */
export function adoptLeads(local: RailLayout, remoteRaw: unknown, base: Group[] | null): RailLayout | null {
  if (!base) return null;
  const remote = normalizeGroups(remoteRaw);
  const was = new Map(base.map((g) => [g.id, g.lead ?? null]));
  const there = new Map(remote.groups.map((g) => [g.id, g.lead ?? null]));
  let changed = false;
  const groups = local.groups.map((g) => {
    if (!was.has(g.id) || !there.has(g.id)) return g;
    const before = was.get(g.id) ?? null;
    const now = there.get(g.id) ?? null;
    const mine = g.lead ?? null;
    if (now === before || mine !== before) return g;
    if (now && !g.items.includes(itemKey("agent", now))) return g;
    changed = true;
    if (now) {
      // The lead sits first, as the daemon put it.
      const key = itemKey("agent", now);
      return { ...g, lead: now, items: [key, ...g.items.filter((k) => k !== key)] };
    }
    const { lead: _gone, ...rest } = g;
    return rest;
  });
  if (!changed) return null;
  return { groups, ungrouped: local.ungrouped, ...(local.order ? { order: local.order } : {}) };
}

export function uniqueGroupName(groups: Group[], base = "새 그룹"): string {
  const taken = new Set(groups.map((g) => g.name));
  if (!taken.has(base)) return base;
  let n = 2;
  while (taken.has(`${base} ${n}`)) n += 1;
  return `${base} ${n}`;
}

export function newGroupId(existing: string[]): string {
  const taken = new Set(existing);
  let id = "g" + Date.now().toString(16);
  if (!taken.has(id)) return id;
  id = id + "-" + Math.random().toString(16).slice(2, 8);
  return taken.has(id) ? id + "-x" : id;
}

export function groupIdOf(groups: Group[], kind: Kind, id: string): string | null {
  const key = itemKey(kind, id);
  const found = groups.find((g) => g.items.includes(key));
  return found ? found.id : null;
}

/**
 * The focused group: where ⌘⇧N puts a new bot. A click on a group's head pins
 * it; otherwise it is the group of the open chat, and none for a loose bot.
 */
export function focusedGroupId(
  groups: Group[],
  pinned: string | null,
  kind: Kind,
  id: string | null,
): string | null {
  if (pinned && groups.some((g) => g.id === pinned)) return pinned;
  return id ? groupIdOf(groups, kind, id) : null;
}

/**
 * The layout without bots that are gone. `keep` are bots being made right now:
 * their group already holds them, and they are not in the list yet.
 */
export function pruneLayout(
  layout: RailLayout,
  agents: AgentInfo[],
  keep: ReadonlySet<string> = new Set(),
): RailLayout {
  const valid = validKeys(agents);
  for (const k of keep) valid.add(k);
  const groups = layout.groups
    .filter((g) => g.id !== UNGROUPED_ID)
    .map((g) => ({
      ...g,
      items: g.items.filter((k) => valid.has(k)),
    }));
  const ungrouped = layout.ungrouped.filter((k) => valid.has(k));
  if (!layout.order) return settleLeads({ groups, ungrouped });
  return settleLeads(
    applyOrder(groups, orderedSlots({ groups, ungrouped, order: layout.order })),
  );
}

export function layoutChanged(a: RailLayout, b: RailLayout): boolean {
  return JSON.stringify(a) !== JSON.stringify(b);
}

export function visibleUngroupedKeys(
  groups: Group[],
  ungrouped: string[],
  agents: AgentInfo[],
): string[] {
  const grouped = new Set(groups.flatMap((g) => g.items));
  const present: { key: string; name: string }[] = [];
  for (const a of agents) {
    const key = itemKey("agent", a.id);
    if (!grouped.has(key)) present.push({ key, name: a.name || a.id });
  }
  const byKey = new Map(present.map((p) => [p.key, p]));
  const out: string[] = [];
  const seen = new Set<string>();
  for (const k of ungrouped) {
    if (!byKey.has(k) || seen.has(k)) continue;
    out.push(k);
    seen.add(k);
  }
  const rest = present.filter((p) => !seen.has(p.key));
  rest.sort((a, b) => a.name.localeCompare(b.name, "ko"));
  for (const p of rest) out.push(p.key);
  return out;
}

/**
 * Top-level keys as saved: folder ids and loose bot keys.
 * A missing folder or bot is appended, folders first when `order` is absent.
 */
export function orderedSlots(layout: RailLayout): string[] {
  const groupIds = layout.groups
    .filter((g) => g.id !== UNGROUPED_ID)
    .map((g) => g.id);
  const loose = layout.ungrouped.filter((k) => parseItemKey(k));
  const known = new Set<string>([...groupIds, ...loose]);
  const seen = new Set<string>();
  const out: string[] = [];
  for (const key of layout.order ?? [...groupIds, ...loose]) {
    if (!known.has(key) || seen.has(key)) continue;
    seen.add(key);
    out.push(key);
  }
  for (const id of groupIds) {
    if (seen.has(id)) continue;
    seen.add(id);
    out.push(id);
  }
  for (const key of loose) {
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(key);
  }
  return out;
}

/** What putting a group away takes with it: its bots on this PC, their routines, and how many are at work. */
export function archiveSummary(
  group: Group | null | undefined,
  agents: readonly AgentInfo[],
): { bots: number; routines: number; working: number } {
  const keys = new Set(group?.items ?? []);
  const mine = agents.filter((a) => keys.has(itemKey("agent", a.id)) && !a.remote);
  return {
    bots: mine.length,
    routines: mine.reduce((n, a) => n + (a.routines?.length ?? 0), 0),
    working: mine.filter((a) => a.status === "working" || a.status === "blocked").length,
  };
}

/** The layout without the groups in `ids`: their place in the order goes with them. */
export function withoutGroups(layout: RailLayout, ids: ReadonlySet<string>): RailLayout {
  const groups = layout.groups.filter((g) => g.id === UNGROUPED_ID || !ids.has(g.id));
  const slots = orderedSlots(layout).filter((k) => !ids.has(k));
  return applyOrder(groups, slots);
}

/** The layout without bot `id`, in a folder or loose. */
export function withoutBot(layout: RailLayout, id: string): RailLayout {
  const key = itemKey("agent", id);
  const groups = layout.groups.map((g) => ({ ...g, items: g.items.filter((k) => k !== key) }));
  const slots = orderedSlots(layout).filter((k) => k !== key);
  return settleLeads(applyOrder(groups, slots));
}

/**
 * The layout with bot `id` back at place `slot`: among folder `group`'s bots,
 * or with no folder among `slots`, the rail's top level as it is shown. A
 * place that is gone, or none, is last.
 */
export function withBotBack(
  layout: RailLayout,
  id: string,
  group: string | null | undefined,
  slots: readonly string[],
  slot: number | null | undefined,
): RailLayout {
  const key = itemKey("agent", id);
  const base = withoutBot(layout, id);
  const put = (keys: readonly string[]) => {
    const out = keys.filter((k) => k !== key);
    out.splice(slot == null || slot < 0 ? out.length : Math.min(slot, out.length), 0, key);
    return out;
  };
  if (group && base.groups.some((g) => g.id === group)) {
    const groups = base.groups.map((g) => (g.id === group ? { ...g, items: put(g.items) } : g));
    return applyOrder(groups, orderedSlots(base));
  }
  return applyOrder(base.groups, put(slots));
}

/**
 * The layout with folder `id` at place `slot` among `slots`, the rail's top
 * level as it is shown. A place that is gone, or none, is the bottom.
 */
export function withGroupAt(
  layout: RailLayout,
  id: string,
  slots: readonly string[],
  slot: number | null | undefined,
): RailLayout {
  if (!layout.groups.some((g) => g.id === id)) return layout;
  const rest = slots.filter((k) => k !== id);
  const at = slot == null || slot < 0 ? rest.length : Math.min(slot, rest.length);
  rest.splice(at, 0, id);
  return applyOrder(layout.groups, rest);
}

/** The rail's top level, including loose bots that are not saved yet. */
export function railSlots(
  groups: Group[],
  ungrouped: string[],
  agents: AgentInfo[],
  order?: string[],
): string[] {
  return orderedSlots({
    groups,
    ungrouped: visibleUngroupedKeys(groups, ungrouped, agents),
    order,
  });
}

/**
 * Drop `order` when it is just folders then loose bots, so an old layout
 * still compares equal after a save.
 */
export function applyOrder(groups: Group[], order: string[]): RailLayout {
  const rank = new Map(order.map((key, i) => [key, i]));
  const nextGroups = groups
    .filter((g) => g.id !== UNGROUPED_ID)
    .slice()
    .sort((a, b) => (rank.get(a.id) ?? order.length) - (rank.get(b.id) ?? order.length));
  const loose = order.filter((key) => parseItemKey(key));
  const plain = [...nextGroups.map((g) => g.id), ...loose];
  const mixed =
    plain.length !== order.length || plain.some((key, i) => key !== order[i]);
  return mixed
    ? { groups: nextGroups, ungrouped: loose, order }
    : { groups: nextGroups, ungrouped: loose };
}

function insertAt(keys: string[], key: string, before: string | null): string[] {
  const rest = keys.filter((k) => k !== key);
  const at = before == null ? -1 : rest.indexOf(before);
  if (at < 0) rest.push(key);
  else rest.splice(at, 0, key);
  return rest;
}

/** Sidebar order for keyboard next/prev. A collapsed group shows only its lead. */
export function railOrder(
  groups: Group[],
  ungrouped: string[],
  agents: AgentInfo[],
  order?: string[],
): { kind: Kind; id: string }[] {
  const valid = validKeys(agents);
  const byGroup = new Map(
    groups.filter((g) => g.id !== UNGROUPED_ID).map((g) => [g.id, g]),
  );
  const out: { kind: Kind; id: string }[] = [];
  const used = new Set<string>();
  for (const slot of railSlots(groups, ungrouped, agents, order)) {
    const group = byGroup.get(slot);
    if (group) {
      if (group.collapsed) {
        const lead = groupLead(group);
        const key = lead ? itemKey("agent", lead) : null;
        if (!key || !valid.has(key) || used.has(key)) continue;
        used.add(key);
        out.push({ kind: "agent", id: lead! });
        continue;
      }
      for (const key of group.items) {
        if (!valid.has(key) || used.has(key)) continue;
        used.add(key);
        const parsed = parseItemKey(key);
        if (parsed) out.push(parsed);
      }
      continue;
    }
    if (!valid.has(slot) || used.has(slot)) continue;
    used.add(slot);
    const parsed = parseItemKey(slot);
    if (parsed) out.push(parsed);
  }
  return out;
}

/** First bot a reopened window can land on.
 *  The sidebar's first visible row. A collapsed folder hides its bots, so
 *  they are not that row. When every folder is collapsed and nothing is
 *  loose, the first bot in folder order still opens a chat. */
export function firstOpenAgent(
  groups: Group[],
  ungrouped: string[],
  agents: AgentInfo[],
  order?: string[],
): string | null {
  const shown = railOrder(groups, ungrouped, agents, order)[0];
  if (shown) return shown.id;
  const valid = validKeys(agents);
  for (const g of groups) {
    if (g.id === UNGROUPED_ID) continue;
    for (const key of g.items) {
      if (!valid.has(key)) continue;
      const parsed = parseItemKey(key);
      if (parsed) return parsed.id;
    }
  }
  return null;
}

/** True when inserting `id` before `beforeId` (or at the end) would change `ids`. */
export function groupOrderChanges(
  ids: string[],
  id: string,
  beforeId: string | null,
): boolean {
  const from = ids.indexOf(id);
  if (from < 0) return false;
  const rest = ids.filter((key) => key !== id);
  const to = beforeId == null ? rest.length : rest.indexOf(beforeId);
  if (to < 0) return false;
  return to !== from;
}

/**
 * Move a folder before `beforeId`. That is another folder, a loose bot, or
 * null for the bottom of the whole list.
 */
export function moveGroup(
  layout: RailLayout,
  groupId: string,
  beforeId: string | null,
): RailLayout {
  const slots = orderedSlots(layout);
  if (!groupOrderChanges(slots, groupId, beforeId)) return layout;
  return applyOrder(
    layout.groups,
    insertAt(slots, groupId, beforeId),
  );
}

export function moveItem(
  layout: RailLayout,
  key: string,
  destGroupId: string | null,
  beforeKey: string | null | undefined,
  ungroupedVisual: string[],
): RailLayout {
  const parsed = parseItemKey(key);
  if (!parsed) return layout;
  if (beforeKey === key) return layout;
  if (
    destGroupId &&
    destGroupId !== UNGROUPED_ID &&
    !layout.groups.some((g) => g.id === destGroupId)
  ) {
    return layout;
  }
  const groups = layout.groups
    .filter((g) => g.id !== UNGROUPED_ID)
    .map((g) => ({
      ...g,
      items: g.items.filter((k) => k !== key),
    }));
  if (!destGroupId) {
    const loose = uniqueKeys(ungroupedVisual.filter((k) => k !== key));
    const slots = orderedSlots({
      groups,
      ungrouped: loose,
      order: layout.order?.filter((k) => k !== key),
    });
    return applyOrder(groups, insertAt(slots, key, beforeKey ?? null));
  }
  const placed = groups.map((g) => {
    if (g.id !== destGroupId) return g;
    const items = [...g.items];
    const idx = beforeKey ? items.indexOf(beforeKey) : -1;
    if (idx < 0) items.push(key);
    else items.splice(idx, 0, key);
    return { ...g, items };
  });
  return applyOrder(
    placed,
    orderedSlots({
      groups: placed,
      ungrouped: uniqueKeys(ungroupedVisual.filter((k) => k !== key)),
      order: layout.order?.filter((k) => k !== key),
    }),
  );
}

export function validKeys(agents: AgentInfo[]): Set<string> {
  const keys = new Set<string>();
  for (const a of agents) keys.add(itemKey("agent", a.id));
  return keys;
}

export function uniqueKeys(items: string[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const k of items) {
    if (seen.has(k)) continue;
    seen.add(k);
    out.push(k);
  }
  return out;
}
