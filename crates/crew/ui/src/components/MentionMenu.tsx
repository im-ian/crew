import { Fragment, useEffect, useRef, type CSSProperties } from "react";
import { useBotLabel, useLabelGroups } from "../BotLabelContext";
import { useT } from "../LocaleContext";
import { asleepOf, restTag } from "../rest";
import { groupLead } from "../groups";
import { Hash, Star } from "../icons";
import type { Nest } from "../subBots";
import type { AgentInfo, Group } from "../types";
import { Avatar } from "./Avatar";

/**
 * The bots `@` offers, or the groups `#` does. A mouse pick keeps the caret
 * in the box it was typed in. The first `near` bots share the open chat's
 * group; a labelled line sets the others apart, and each half is named.
 * A bot that leads its group wears the sidebar's star before its name.
 * A sub bot wears the sidebar's "서브" tag, and `nests` tucks it under its maker.
 */
export function MentionMenu({
  bots,
  groups = [],
  near = 0,
  nests,
  active,
  onPick,
  onPickGroup,
  className,
  style,
}: {
  bots: AgentInfo[];
  /** Rows after the bots, for `#`. */
  groups?: Group[];
  near?: number;
  /** Parallel to `bots`: a sub bot sitting under the bot that made it. */
  nests?: readonly (Nest | undefined)[];
  active: number;
  onPick: (agent: AgentInfo) => void;
  onPickGroup?: (group: Group) => void;
  className?: string;
  style?: CSSProperties;
}) {
  const labelOf = useBotLabel();
  const labelGroups = useLabelGroups();
  const t = useT();
  const leads = new Set<string>();
  for (const g of labelGroups) {
    const lead = groupLead(g);
    if (lead) leads.add(lead);
  }
  // Both halves are there, so each gets its label.
  const split = near > 0 && near < bots.length;
  const menuRef = useRef<HTMLDivElement>(null);
  // The labels make the list taller than the menu, so the arrow keys bring
  // the row they land on into view.
  useEffect(() => {
    menuRef.current
      ?.querySelector<HTMLElement>(".mention-item.active")
      ?.scrollIntoView?.({ block: "nearest" });
  }, [active, bots, groups]);
  return (
    <div
      ref={menuRef}
      className={"mention-menu" + (className ? " " + className : "")}
      role="listbox"
      style={style}
    >
      {bots.map((a, i) => {
        const nest = nests?.[i];
        const maker = a.sub ? bots.find((b) => b.id === a.sub?.made_by) : undefined;
        return (
          <Fragment key={a.id}>
            {split && i === 0 ? (
              <div className="mention-head" role="presentation">
                {t("mention.sameGroup")}
              </div>
            ) : null}
            {split && i === near ? (
              <div className="mention-head mention-sep" role="presentation">
                {t("mention.otherGroups")}
              </div>
            ) : null}
            <button
              type="button"
              role="option"
              aria-selected={i === active}
              className={
                "mention-item" +
                (i === active ? " active" : "") +
                (asleepOf(a) ? " is-asleep" : "") +
                (nest ? " sub-nested" + (nest === "last" ? " sub-last" : "") : "")
              }
              onMouseDown={(e) => {
                e.preventDefault();
                onPick(a);
              }}
            >
              <Avatar
                noTrack
                className="mention-avatar"
                id={a.id}
                name={a.name || a.id}
                src={a.avatar}
                shape={a.avatar_shape}
                color={a.avatar_color}
                asleep={!!asleepOf(a)}
              />
              {leads.has(a.id) ? (
                <span className="lead-mark mention-lead" aria-hidden>
                  <Star size={14} />
                </span>
              ) : null}
              <span className="mention-name">{labelOf(a)}</span>
              {a.sub ? (
                <span
                  className="sub-chip"
                  title={maker ? t("sidebar.subOf", { name: labelOf(maker) }) : undefined}
                >
                  {t("sidebar.subChip")}
                </span>
              ) : null}
              {(a.task || "").trim() ? (
                <span className="mention-task" title={(a.task || "").trim()}>
                  {(a.task || "").trim()}
                </span>
              ) : null}
              {leads.has(a.id) ? <span className="sr-only">{t("sidebar.groupLead")}</span> : null}
              {restTag(a, t) ? (
                <span className={"mention-rest" + (asleepOf(a) ? "" : " is-covered")}>{restTag(a, t)}</span>
              ) : null}
            </button>
          </Fragment>
        );
      })}
      {groups.map((g, gi) => {
        const i = bots.length + gi;
        return (
          <button
            key={g.id}
            type="button"
            role="option"
            aria-selected={i === active}
            className={"mention-item" + (i === active ? " active" : "")}
            onMouseDown={(e) => {
              e.preventDefault();
              onPickGroup?.(g);
            }}
          >
            <span className="mention-avatar group-face" aria-hidden>
              <Hash size={13} strokeWidth={2.25} />
            </span>
            <span className="mention-name">{g.name}</span>
          </button>
        );
      })}
    </div>
  );
}
