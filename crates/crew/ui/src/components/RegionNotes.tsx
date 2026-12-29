import { createContext, useContext, useState } from "react";
import { ChevronDown } from "../icons";
import { useT } from "../LocaleContext";
import { pictureKey, type RegionGroup } from "../regionNotes";
import { knownFileSrc } from "../transport";
import type { SentMark } from "../sentMarks";
import { MediaPreview } from "./MediaPreview";

/** Counts for attached pictures that were only marked, keyed by `pictureKey`. */
export const RegionBadgeContext = createContext<ReadonlyMap<string, number>>(new Map());

/** The chat whose sent areas a picture in this balloon reads. Empty outside a chat row. */
export const MarksAgentContext = createContext<string | null>(null);

/**
 * The original picture, with its sent areas. The marked copy stands in only
 * when the original no longer loads, and then the areas are not drawn again.
 */
export function SentPreviewOpen({
  path,
  marked,
  name,
  agent,
  focus,
  onClose,
}: {
  path: string;
  marked?: string;
  name: string;
  agent?: string | null;
  focus?: SentMark | null;
  onClose: () => void;
}) {
  const [copy, setCopy] = useState(false);
  // A web address is already something the page can load. A file is not.
  const address = (ref: string) => (/^https?:\/\//i.test(ref) ? ref : knownFileSrc(ref));
  const markedSrc = marked ? address(marked) : "";
  const originalSrc = path ? address(path) : "";
  const useCopy = copy || !originalSrc;
  const src = useCopy ? markedSrc : originalSrc;
  if (!src) return null;
  return (
    <MediaPreview
      shots={[{ src, alt: name, kind: "image", path: useCopy ? undefined : path }]}
      start={0}
      onClose={onClose}
      sent={!useCopy && agent ? { agent, focus } : undefined}
      onImageError={() => {
        if (!useCopy && markedSrc) setCopy(true);
      }}
    />
  );
}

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
export function RegionNotes({
  groups,
  beforeComment,
  agent,
  messageId,
}: {
  groups: RegionGroup[];
  beforeComment?: boolean;
  agent?: string | null;
  /** The row these notes were sent in, so opening one does not show another row's box. */
  messageId?: string;
}) {
  const t = useT();
  const [open, setOpen] = useState<boolean[]>([]);
  const [focus, setFocus] = useState<{ group: RegionGroup; at: number } | null>(null);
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
                    <button
                      type="button"
                      className="region-row"
                      onClick={() => setFocus({ group, at: group.boxes.indexOf(box) })}
                    >
                      <span className={"region-n" + (text ? "" : " is-empty")}>{box.n}</span>
                      <span className={"region-note-text" + (text ? "" : " is-none")}>
                        {text || t("thread.regionMarked")}
                      </span>
                    </button>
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
      {focus && focus.group.src !== "name" ? (
        <SentPreviewOpen
          path={focus.group.ref}
          marked={focus.group.marked}
          name=""
          agent={agent}
          focus={messageId ? { id: messageId, at: focus.at } : undefined}
          onClose={() => setFocus(null)}
        />
      ) : null}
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
  const agent = useContext(MarksAgentContext);
  const t = useT();
  const [open, setOpen] = useState(false);
  if (!badges.size) return null;
  const count =
    (path ? badges.get(pictureKey(path)) : undefined) ??
    (literal ? badges.get(pictureKey(literal)) : undefined);
  if (!count) return null;
  const label = t("thread.pictureRegions", { n: count });
  const src = path ? (/^https?:\/\//i.test(path) ? path : knownFileSrc(path)) : "";
  return (
    <span className={"region-count is-" + place}>
      {agent && src ? (
        <button type="button" onClick={() => setOpen(true)}>
          {label}
        </button>
      ) : (
        <span>{label}</span>
      )}
      {open && agent && src ? (
        <MediaPreview
          shots={[{ src, alt: "", kind: "image", path: path ?? undefined }]}
          start={0}
          onClose={() => setOpen(false)}
          sent={{ agent }}
        />
      ) : null}
    </span>
  );
}
