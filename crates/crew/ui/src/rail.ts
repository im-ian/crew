/**
 * Anything the rail lists. `kind` is required so an `AgentInfo` cannot be
 * handed straight in — this writes `ordinal` onto what it is given, and React
 * state is not ours to write to.
 */
export type Named = { id: string; name: string; kind: string; ordinal?: number };

/**
 * macOS passes the same name around in more than one spelling: a Korean name
 * typed on the keyboard is NFC, one that arrived through a path is NFD, and
 * the two render identically. A trailing space likewise.
 */
function nameKey(name: string): string {
  return name.normalize("NFC").trim();
}

/**
 * Two bots may share a name on purpose, and the rail is where that stops being
 * readable — three rows reading 춘식이 with nothing to tell them apart.
 *
 * Only names that repeat are numbered, so the common case stays clean.
 * Every row shares one numbering space.
 *
 * Order comes from the id under numeric collation rather than list order, so
 * regrouping or dragging a row does not renumber the others — and `bot-10`
 * lands after `bot-2` instead of between `bot` and it, which is where a plain
 * string compare puts it and where adding an eleventh bot would shift every
 * row after the first under the reader.
 */
export function numberDuplicateNames<T extends Named>(items: T[]): void {
  const byName = new Map<string, T[]>();
  for (const item of items) {
    const key = nameKey(item.name);
    const group = byName.get(key);
    if (group) group.push(item);
    else byName.set(key, [item]);
  }
  for (const group of byName.values()) {
    if (group.length < 2) {
      // "Set only when another item shares this name" has to hold both ways,
      // or a renamed bot keeps a number nothing else answers to.
      for (const item of group) delete item.ordinal;
      continue;
    }
    group
      .slice()
      .sort((a, b) => a.id.localeCompare(b.id, undefined, { numeric: true }))
      .forEach((item, i) => {
        item.ordinal = i + 1;
      });
  }
}

/**
 * The number each of those bots carries, by id; a lone name has none. Takes
 * one numbering space at a time: the local list, or one router's section.
 */
export function duplicateOrdinals(
  agents: readonly { id: string; name?: string }[],
): Map<string, number> {
  const items: Named[] = agents.map((a) => ({ id: a.id, name: a.name || a.id, kind: "agent" }));
  numberDuplicateNames(items);
  return new Map(items.flatMap((i) => (i.ordinal ? [[i.id, i.ordinal]] : [])));
}

/** Width of the rail when it shows only faces. */
export const RAIL_FOLDED = 72;

/**
 * Dragging the rail edge below this folds the rail to its faces, and dragging
 * a folded rail past it opens it again. It sits between the folded width and
 * the open floor, so the edge has to travel before the rail jumps either way.
 */
export const RAIL_FOLD_AT = 124;

export function foldsAt(px: number): boolean {
  return Number.isFinite(px) && px < RAIL_FOLD_AT;
}
