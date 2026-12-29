import { createContext, useContext, useState } from "react";
import { ChevronDown } from "../icons";
import { useT } from "../LocaleContext";
import { pictureKey, type RegionGroup } from "../regionNotes";
import { knownFileSrc } from "../transport";

/** Counts for attached pictures that were only marked, keyed by `pictureKey`. */
export const RegionBadgeContext = createContext<ReadonlyMap<string, number>>(new Map());

const FOLDED = 3;

function thumbSrc(group: RegionGroup): string | null {
  if (group.src === "url") return group.ref;
  if (group.src === "path") return knownFileSrc(group.ref);
  return null;
}

/**
 * The numbered notes under a sent picture. Four or more start folded to three,
 * and opening them shows every line in full. One picture has no thumbnail.
 */
export function RegionNotes({ groups, beforeComment }: { groups: RegionGroup[]; beforeComment?: boolean }) {
  const t = useT();
  const [open, setOpen] = useState<boolean[]>([]);
  const several = groups.length > 1;
  return (
    <div className={"region-notes" + (beforeComment ? " has-after" : "")}>
      {groups.map((group, index) => {
        const expanded = group.boxes.length >= 4 && !!open[index];
        const shown = expanded || group.boxes.length < 4 ? group.boxes : group.boxes.slice(0, FOLDED);
        const src = several ? thumbSrc(group) : null;
        return (
          <div key={group.key} className={"region-note-group" + (expanded ? " is-open" : "")}>
            {src ? <img className="region-note-thumb" src={src} alt="" draggable={false} /> : null}
            <ol>
              {shown.map((box) => {
                const text = box.text.trim();
                return (
                  <li key={box.n}>
                    <span className={"region-n" + (text ? "" : " is-empty")}>{box.n}</span>
                    <span className={"region-note-text" + (text ? "" : " is-none")}>
                      {text || t("thread.regionMarked")}
                    </span>
                  </li>
                );
              })}
            </ol>
            {group.boxes.length >= 4 ? (
              <button
                type="button"
                className="region-fold"
                aria-expanded={expanded}
                onClick={() =>
                  setOpen((prev) => {
                    const next = prev.slice();
                    next[index] = !prev[index];
                    return next;
                  })
                }
              >
                <ChevronDown size={14} />
                {expanded
                  ? t("thread.regionLess")
                  : t("thread.regionMore", { n: group.boxes.length - FOLDED })}
              </button>
            ) : null}
          </div>
        );
      })}
    </div>
  );
}

/** "영역 n개" on an attached picture whose boxes have no words. */
export function RegionMark({
  path,
  literal,
  place,
}: {
  path: string | null;
  literal?: string | null;
  place: "above" | "corner";
}) {
  const badges = useContext(RegionBadgeContext);
  const t = useT();
  if (!badges.size) return null;
  const count =
    (path ? badges.get(pictureKey(path)) : undefined) ??
    (literal ? badges.get(pictureKey(literal)) : undefined);
  if (!count) return null;
  return (
    <span className={"region-count is-" + place}>
      <span>{t("thread.pictureRegions", { n: count })}</span>
    </span>
  );
}
