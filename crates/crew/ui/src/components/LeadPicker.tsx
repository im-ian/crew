import { useEffect, useId, useState, type KeyboardEvent } from "react";
import { Check, ChevronDown, Plus, Star } from "../icons";
import { aiLine } from "../leadBot";
import { useT } from "../LocaleContext";
import { useMobile } from "../mobile";
import { usePopover } from "../usePopover";
import type { AgentInfo } from "../types";
import { Avatar } from "./Avatar";
import { BottomSheet } from "./BottomSheet";

/** Who is to lead a group: one of its bots, a new bot made in it, or none. */
export type LeadChoice = { kind: "bot"; id: string } | { kind: "new" } | { kind: "none" };

export const choiceKey = (c: LeadChoice): string => (c.kind === "bot" ? `bot:${c.id}` : c.kind);

type Props = {
  /** The group's bots on this PC, in its order. */
  bots: AgentInfo[];
  /** The bot that leads the group now, if any. */
  current: string | null;
  value: LeadChoice;
  active: boolean;
  id?: string;
  /** The id of the words that name the field (the section's title). */
  labelledBy?: string;
  onChange: (next: LeadChoice) => void;
};

/**
 * The lead of a group, picked from its bots, a new bot, or none. The closed
 * field shows the pick; the list opens under it on a computer and as a sheet
 * on a phone. Each bot shows its face, its name, whether it leads now and
 * which AI it runs; the pick has a check. ↑ ↓ move, Enter picks, Escape
 * closes.
 */
export function LeadPicker({ bots, current, value, active, id, labelledBy, onChange }: Props) {
  const t = useT();
  const listId = useId();
  const optionId = (key: string) => `${listId}-${key.replace(/[^A-Za-z0-9_-]/g, "_")}`;
  const mobile = useMobile();
  const { open: popOpen, setOpen: setPopOpen, rootRef } = usePopover(active);
  const [sheet, setSheet] = useState(false);
  const open = mobile ? sheet : popOpen;
  const setOpen = mobile ? setSheet : setPopOpen;
  const choices: LeadChoice[] = [
    ...bots.map((b) => ({ kind: "bot", id: b.id }) as LeadChoice),
    { kind: "new" },
    { kind: "none" },
  ];
  const [cursor, setCursor] = useState(choiceKey(value));

  useEffect(() => {
    if (!active) setSheet(false);
  }, [active]);
  useEffect(() => {
    if (open) setCursor(choiceKey(value));
  }, [open, value]);

  function pick(next: LeadChoice) {
    onChange(next);
    setOpen(false);
  }

  function onKey(e: KeyboardEvent<HTMLButtonElement>) {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp" && !(e.key === "Enter" && open)) return;
    e.preventDefault();
    if (!open) {
      setOpen(true);
      return;
    }
    const at = choices.findIndex((c) => choiceKey(c) === cursor);
    if (e.key === "Enter") {
      const chosen = choices[at];
      if (chosen) pick(chosen);
      return;
    }
    const step = e.key === "ArrowDown" ? 1 : -1;
    const next = choices[(at + step + choices.length) % choices.length];
    setCursor(choiceKey(next));
  }

  const chosenBot = value.kind === "bot" ? bots.find((b) => b.id === value.id) ?? null : null;

  function face(bot: AgentInfo, lead: boolean, small = false) {
    return (
      <span className={"lead-pick-face" + (small ? " sm" : "")}>
        <Avatar
          className="lead-pick-avatar"
          id={bot.id}
          name={bot.name}
          src={bot.avatar}
          shape={bot.avatar_shape}
          color={bot.avatar_color}
          noTrack
        />
        {lead ? (
          <span className="lead-star" aria-hidden="true">
            <Star size={small ? 11 : 12} />
          </span>
        ) : null}
      </span>
    );
  }

  const row = (choice: LeadChoice) => {
    const key = choiceKey(choice);
    const on = key === choiceKey(value);
    const cls = "lead-pick-row" + (on ? " on" : "") + (key === cursor ? " is-active" : "");
    const common = {
      id: optionId(key),
      type: "button" as const,
      role: "option",
      "aria-selected": on,
      className: cls,
      onMouseEnter: () => setCursor(key),
      onClick: () => pick(choice),
    };
    if (choice.kind === "bot") {
      const bot = bots.find((b) => b.id === choice.id);
      if (!bot) return null;
      const now = bot.id === current;
      return (
        <button key={key} {...common}>
          <span className="lead-pick-check">{on ? <Check size={14} /> : null}</span>
          {face(bot, now)}
          <span className="lead-pick-main">
            <span className="lead-pick-name">{bot.name}</span>
            <span className="lead-pick-desc">
              {t(now ? "groupSettings.leadNow" : "groupSettings.leadMember", { ai: aiLine(bot, t) })}
            </span>
          </span>
        </button>
      );
    }
    if (choice.kind === "new") {
      return (
        <button key={key} {...common} className={cls + " is-new"}>
          <span className="lead-pick-check">{on ? <Check size={14} /> : null}</span>
          <span className="lead-pick-plus" aria-hidden="true">
            <Plus size={14} />
          </span>
          <span className="lead-pick-main">
            <span className="lead-pick-name">{t("groupSettings.leadNew")}</span>
          </span>
        </button>
      );
    }
    return (
      <button key={key} {...common} className={cls + " is-none"}>
        <span className="lead-pick-check">{on ? <Check size={14} /> : null}</span>
        <span className="lead-pick-main">
          <span className="lead-pick-name">{t("groupSettings.leadNone")}</span>
        </span>
      </button>
    );
  };

  const list = (
    <div className="lead-pick-list" id={listId} role="listbox" aria-label={t("groupSettings.leadPick")}>
      {bots.map((b) => row({ kind: "bot", id: b.id }))}
      {bots.length ? <div className="lead-pick-sep" aria-hidden="true" /> : null}
      {row({ kind: "new" })}
      {row({ kind: "none" })}
    </div>
  );

  return (
    <div className={"lead-pick" + (open ? " open" : "")} ref={rootRef}>
      <button
        type="button"
        id={id}
        className="textin model-pick-hit lead-pick-hit"
        aria-haspopup={mobile ? "dialog" : "listbox"}
        aria-expanded={open}
        aria-labelledby={labelledBy && id ? `${labelledBy} ${id}` : undefined}
        aria-controls={open && !mobile ? listId : undefined}
        aria-activedescendant={open && !mobile ? optionId(cursor) : undefined}
        onClick={(e) => {
          e.stopPropagation();
          setOpen((v) => !v);
        }}
        onKeyDown={onKey}
      >
        {chosenBot ? (
          <>
            {face(chosenBot, chosenBot.id === current, true)}
            <span className="model-pick-name lead-pick-hit-name">{chosenBot.name}</span>
            <span className="model-pick-meta">{aiLine(chosenBot, t)}</span>
          </>
        ) : value.kind === "bot" ? (
          // Its bot is not in the list yet (just made, or on another PC).
          <span className="model-pick-name lead-pick-hit-name">{value.id}</span>
        ) : value.kind === "new" ? (
          <>
            <span className="lead-pick-plus sm" aria-hidden="true">
              <Plus size={12} />
            </span>
            <span className="model-pick-name lead-pick-hit-name">{t("groupSettings.leadNew")}</span>
          </>
        ) : (
          <span className="model-pick-name lead-pick-hit-none">{t("groupSettings.leadNoneNow")}</span>
        )}
        <ChevronDown size={14} />
      </button>
      {mobile ? (
        <BottomSheet open={sheet} title={t("groupSettings.lead")} onClose={() => setSheet(false)} className="lead-pick-sheet">
          {list}
        </BottomSheet>
      ) : open ? (
        <div className="model-pick-card lead-pick-card">{list}</div>
      ) : null}
    </div>
  );
}
