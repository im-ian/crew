import { useCallback, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { api } from "../api";
import { AiLogo } from "../aiLogo";
import { Check, ChevronDown, ChevronRight, Clock, Folder, KeyRound, RotateCcw } from "../icons";
import { useT } from "../LocaleContext";
import { useMobile } from "../mobile";
import { CLIS, cliLabel, effortOptions, effortsFor, modelRows } from "../options";
import type { AgentInfo, ChoiceCard, CliKind, ModelList, SpawnPick, SpawnSpec } from "../types";
import { Avatar } from "./Avatar";
import { BottomSheet } from "./BottomSheet";
import { MdBody } from "./MdBody";
import { Seg } from "./Seg";
import { idleChoiceLabel } from "./SubCleanup";

type Answer = (
  answers: string[][],
  values: string[][],
  others: string[],
  closed: boolean,
  attachments?: { path: string; name: string }[][],
  note?: string,
  spawn?: SpawnPick[],
) => void | Promise<void>;

type Value = { model: string; effort: string };
type Draft = { off: string[]; picks: Record<string, Value> };
type Bot = { id: string; spec: SpawnSpec; asked: Value };

// Leaving the chat unmounts the card, so what was set waits here by card id.
const drafts = new Map<string, Draft>();

/** Whether this card offers sub bots, and so is drawn as the spawn card. */
export function isSpawnCard(card: ChoiceCard): boolean {
  return !!card.questions?.[0]?.options.some((o) => o.spawn);
}

const NO_AGENTS: AgentInfo[] = [];

function Face({ id, name, shape, color, size }: { id: string; name: string; shape?: string; color?: string; size: number }) {
  return (
    <span className="spawn-face" style={{ "--s": `${size}px` } as CSSProperties}>
      <Avatar id={id} name={name} shape={shape as never} color={color} noTrack />
    </span>
  );
}

function ValueLine({ cli, value }: { cli: CliKind; value: Value }) {
  const t = useT();
  const hasEffort = CLIS.find((c) => c.value === cli)?.effort ?? false;
  return (
    <>
      <AiLogo cli={cli} size={13} />
      <span className="spawn-model">{value.model || t("spawn.defaultModel")}</span>
      {hasEffort ? <span className="spawn-effort">· {value.effort || t("effort.default")}</span> : null}
    </>
  );
}

function keyed(spec: SpawnSpec, value: Value): boolean {
  return !!spec.key && value.model === (spec.key.model ?? "") && value.effort === (spec.key.effort ?? "");
}

/**
 * The card where the user picks which sub bots to make, and each one's model
 * and effort. The answer is the plain card's option ids plus `spawn`.
 */
export function SpawnCard({
  card,
  agents,
  asker,
  onAnswer,
  onOpenAgent,
}: {
  card: ChoiceCard;
  agents: AgentInfo[];
  asker: string | null;
  onAnswer?: Answer;
  onOpenAgent?: (id: string) => void;
}) {
  const t = useT();
  const q = card.questions[0];
  const bots: Bot[] = q.options.flatMap((o) =>
    o.spawn ? [{ id: o.id, spec: o.spawn, asked: { model: o.spawn.model ?? "", effort: o.spawn.effort ?? "" } }] : [],
  );
  const noneId = q.options.find((o) => !o.spawn)?.id;
  const facts = q.spawn_facts;
  const one = bots.length === 1;
  const [draft, setDraft] = useState<Draft>(() => drafts.get(card.id) ?? { off: [], picks: {} });
  const [open, setOpen] = useState<string | null>(null);
  const [sent, setSent] = useState(false);
  const rows = useRef(new Map<string, HTMLElement>());
  const pending = card.state === "pending" && !sent;
  const who = agents.find((a) => a.id === asker);
  const bot = who?.name || asker || "";

  useEffect(() => {
    if (card.state === "pending") setSent(false);
    else drafts.delete(card.id);
  }, [card.state, card.id]);

  function keep(next: Draft) {
    drafts.set(card.id, next);
    setDraft(next);
  }
  const value = (b: Bot): Value => draft.picks[b.id] ?? b.asked;
  const isOn = (b: Bot) => !draft.off.includes(b.id);
  const chosen = bots.filter(isOn);

  async function send(ids: string[], spawn: SpawnPick[]) {
    setSent(true);
    setOpen(null);
    try {
      await onAnswer?.([ids], [[]], [""], false, undefined, undefined, spawn);
    } catch {
      setSent(false);
    }
  }
  function make() {
    const spawn = chosen.flatMap((b) => {
      const v = value(b);
      return v.model === b.asked.model && v.effort === b.asked.effort ? [] : [{ id: b.id, model: v.model, effort: v.effort }];
    });
    void send(chosen.map((b) => b.id), spawn);
  }

  const head = (title: string, sub: string) => (
    <div className="acct-head spawn-head">
      <Face id={asker ?? ""} name={bot} shape={who?.avatar_shape ?? undefined} color={who?.avatar_color ?? undefined} size={28} />
      <span className="acct-title">
        <b title={title}>{title}</b>
        <span title={sub}>{sub}</span>
      </span>
    </div>
  );

  if (!pending) {
    const picked = new Set(sent && card.state === "pending" ? chosen.map((b) => b.id) : (q.selected ?? []));
    const none = card.state === "closed" || !bots.some((b) => picked.has(b.id));
    const made = bots.filter((b) => b.spec.outcome?.kind === "made").length;
    const bad = bots.filter((b) => b.spec.outcome?.kind === "failed").length;
    const off = bots.length - bots.filter((b) => picked.has(b.id)).length;
    const settled = made + bad > 0;
    const title = none
      ? t("spawn.doneNone")
      : !settled
        ? t("spawn.doneSent")
        : made
          ? t("spawn.doneMade", { count: made })
          : t("spawn.doneFailed");
    const sub = none
      ? card.state === "closed"
        ? card.closed_by_bot?.reason || card.close_note || t("thread.choiceClosedLine")
        : t("spawn.carryOn")
      : [bad && made ? t("spawn.someFailed", { count: bad }) : "", off ? t("spawn.someOff", { count: off }) : ""]
          .filter(Boolean)
          .join(" ");
    return (
      <div className="choice-card acct spawn is-ended is-answered">
        {head(title, sub)}
        {none ? null : (
          <div className="spawn-ends">
            {bots.map((b) => {
              const end = b.spec.outcome;
              const face = (
                <Face id={end?.kind === "made" ? end.id : b.spec.name} name={b.spec.name} shape={b.spec.shape} color={b.spec.color} size={24} />
              );
              const got = (
                <span className="spawn-got">
                  <ValueLine cli={b.spec.cli as CliKind} value={q.spawn_picks?.find((p) => p.id === b.id) ?? b.asked} />
                </span>
              );
              if (end?.kind === "made") {
                return (
                  <button key={b.id} type="button" className="spawn-end" title={t("spawn.openChat")} onClick={() => onOpenAgent?.(end.id)}>
                    {face}
                    <b>{b.spec.name}</b>
                    {got}
                    <span className="spawn-st is-ok">{t("spawn.made")}</span>
                    <ChevronRight size={14} />
                  </button>
                );
              }
              if (end?.kind === "failed") {
                return (
                  <div key={b.id} className="spawn-end is-bad">
                    {face}
                    <b>{b.spec.name}</b>
                    <span className="spawn-why">{end.why}</span>
                    <span className="spawn-st is-bad">{t("spawn.failed")}</span>
                  </div>
                );
              }
              const skipped = end?.kind === "skipped" || !picked.has(b.id);
              return (
                <div key={b.id} className={"spawn-end" + (skipped ? " is-off" : "")}>
                  {face}
                  <b>{b.spec.name}</b>
                  {skipped ? <span className="spawn-got" /> : got}
                  <span className="spawn-st">{t(skipped ? "spawn.skipped" : "spawn.chosen")}</span>
                </div>
              );
            })}
          </div>
        )}
      </div>
    );
  }

  const taken = bots.filter((b) => b.spec.taken).map((b) => `'${b.spec.name}'`);
  return (
    <div className="choice-card acct spawn is-pending">
      {head(
        one ? t("spawn.askOne", { name: `'${bots[0].spec.name}'` }) : t("spawn.askMany", { count: bots.length }),
        facts?.group ? t("spawn.why", { bot, group: facts.group }) : t("spawn.whyNoGroup", { bot }),
      )}
      <div className="spawn-body">
        {bots.map((b) => {
          const v = value(b);
          const changed = v.model !== b.asked.model || v.effort !== b.asked.effort;
          const on = isOn(b);
          return (
            <div
              key={b.id}
              ref={(el) => {
                if (el) rows.current.set(b.id, el);
                else rows.current.delete(b.id);
              }}
              className={"spawn-row" + (on ? "" : " is-off") + (one ? " is-one" : "")}
            >
              {one ? null : (
                <button
                  type="button"
                  className="spawn-check"
                  role="checkbox"
                  aria-checked={on}
                  aria-label={b.spec.name}
                  disabled={!onAnswer}
                  onClick={() => keep({ ...draft, off: on ? [...draft.off, b.id] : draft.off.filter((id) => id !== b.id) })}
                >
                  <span className={"acct-check" + (on ? " is-on" : "")} aria-hidden="true">
                    {on ? <Check size={12} /> : null}
                  </span>
                </button>
              )}
              <button
                type="button"
                className="spawn-open"
                aria-haspopup="dialog"
                aria-expanded={open === b.id}
                title={b.spec.task}
                disabled={!onAnswer}
                onClick={() => setOpen(open === b.id ? null : b.id)}
              >
                <Face id={b.spec.name} name={b.spec.name} shape={b.spec.shape} color={b.spec.color} size={24} />
                <span className="spawn-words">
                  <b>{b.spec.name}</b>
                  <span className="spawn-task">{b.spec.task}</span>
                </span>
                {keyed(b.spec, v) ? (
                  <span className="spawn-key" role="img" aria-label={t("spawn.key")} title={t("spawn.key")}>
                    <KeyRound size={12} />
                  </span>
                ) : null}
                <span className={"spawn-chip" + (changed ? " is-changed" : "")}>
                  <ValueLine cli={b.spec.cli as CliKind} value={v} />
                  <ChevronDown size={13} />
                </span>
              </button>
              {open === b.id ? (
                <Picker
                  bot={b}
                  value={v}
                  anchor={rows.current.get(b.id)}
                  onChange={(next) => keep({ ...draft, picks: { ...draft.picks, [b.id]: next } })}
                  onClose={() => setOpen(null)}
                />
              ) : null}
            </div>
          );
        })}
      </div>
      {facts ? (
        <ul className="spawn-facts">
          <li>
            <Folder size={13} />
            <span>{facts.folder ? t("spawn.folder", { folder: facts.folder }) : t("spawn.ownFolder")}</span>
          </li>
          <li>
            <Clock size={13} />
            <span>{t(facts.keep_chat ? "spawn.restKeep" : "spawn.restDrop", { span: idleChoiceLabel(facts.idle_min, t) })}</span>
          </li>
          {taken.length ? <li className="spawn-warn">{t("spawn.taken", { names: taken.join(", ") })}</li> : null}
          {(facts.more ?? []).map((row, i) => (
            <li key={i}>
              <MdBody className="md" text={row} agents={NO_AGENTS} />
            </li>
          ))}
        </ul>
      ) : null}
      <div className="spawn-foot">
        <span className="spawn-note">{t(one ? "spawn.planOne" : chosen.length ? "spawn.planMany" : "spawn.pickOne")}</span>
        <button type="button" className="ghost sm" disabled={!onAnswer || !noneId} onClick={() => noneId && void send([noneId], [])}>
          {t("spawn.no")}
        </button>
        <button type="button" className="acct-send" disabled={!onAnswer || !chosen.length} onClick={make}>
          {one || !chosen.length ? t("spawn.make") : t("spawn.makeMany", { count: chosen.length })}
        </button>
      </div>
    </div>
  );
}

/** One bot's model and effort: a sheet on a phone, else a panel by its row. */
function Picker({
  bot,
  value,
  anchor,
  onChange,
  onClose,
}: {
  bot: Bot;
  value: Value;
  anchor?: HTMLElement;
  onChange: (next: Value) => void;
  onClose: () => void;
}) {
  const t = useT();
  const mobile = useMobile();
  const cli = bot.spec.cli as CliKind;
  const [list, setList] = useState<ModelList>();
  const [failed, setFailed] = useState(false);
  const panel = useRef<HTMLDivElement>(null);
  const [place, setPlace] = useState<CSSProperties>({ visibility: "hidden" });

  const load = useCallback(() => {
    setFailed(false);
    api
      .listModels(cli)
      .then(setList)
      .catch(() => setFailed(true));
  }, [cli]);
  useEffect(load, [load]);

  // Outside the card, which cuts what overflows it. Below the row, or above
  // when the window has more room there.
  useLayoutEffect(() => {
    if (mobile || !anchor) return;
    const fit = () => {
      const row = anchor.getBoundingClientRect();
      const height = panel.current?.scrollHeight ?? 0;
      const width = Math.min(336, window.innerWidth - 16);
      const below = window.innerHeight - row.bottom - 12;
      const above = row.top - 12;
      const up = height > below && above > below;
      setPlace({
        width,
        left: Math.max(8, Math.min(row.right - width, window.innerWidth - width - 8)),
        maxHeight: up ? above : below,
        ...(up ? { bottom: window.innerHeight - row.top + 4 } : { top: row.bottom + 4 }),
      });
    };
    fit();
    window.addEventListener("resize", fit);
    window.addEventListener("scroll", fit, true);
    return () => {
      window.removeEventListener("resize", fit);
      window.removeEventListener("scroll", fit, true);
    };
  }, [mobile, anchor, list, failed, value.model, value.effort]);

  useEffect(() => {
    if (mobile) return;
    function onKey(e: KeyboardEvent) {
      if (e.key !== "Escape" || e.isComposing) return;
      e.preventDefault();
      e.stopPropagation();
      onClose();
    }
    function onPointer(e: PointerEvent) {
      const at = e.target as Node;
      if (!panel.current?.contains(at) && !anchor?.contains(at)) onClose();
    }
    document.addEventListener("keydown", onKey, true);
    document.addEventListener("pointerdown", onPointer);
    return () => {
      document.removeEventListener("keydown", onKey, true);
      document.removeEventListener("pointerdown", onPointer);
    };
  }, [mobile, anchor, onClose]);

  const rows = modelRows(list, value.model, t);
  // The offered model stays pickable when the CLI's list does not have it.
  if (bot.asked.model && !rows.some((r) => r.value === bot.asked.model)) rows.push({ value: bot.asked.model, label: bot.asked.model });
  const hasEffort = CLIS.find((c) => c.value === cli)?.effort ?? false;
  const efforts = effortOptions(effortsFor(cli, list, value.model), value.effort, t);
  const changed = value.model !== bot.asked.model || value.effort !== bot.asked.effort;
  const inner: ReactNode = (
    <>
      <div className="spawn-about">
        {mobile ? null : <b>{bot.spec.name}</b>}
        <p>{bot.spec.task}</p>
        {keyed(bot.spec, value) ? (
          <p className="spawn-keyline">
            <KeyRound size={12} />
            {t("spawn.key")}
          </p>
        ) : null}
      </div>
      <span className="spawn-lab">{t("spawn.models", { ai: cliLabel(cli, t) })}</span>
      <div className="spawn-models" role="radiogroup" aria-label={t("spawn.models", { ai: cliLabel(cli, t) })}>
        {rows.map((r) => (
          <button
            key={r.value || "default"}
            type="button"
            role="radio"
            aria-checked={value.model === r.value}
            className={"model-pick-row" + (value.model === r.value ? " on" : "")}
            onClick={() => onChange({ ...value, model: r.value })}
          >
            <span className="model-pick-label">{r.value ? r.label : t("spawn.defaultModel")}</span>
            {r.value === bot.asked.model ? <span className="spawn-asked">{t("spawn.offered")}</span> : null}
            {r.hint ? <span className="model-pick-hint">{r.hint}</span> : null}
          </button>
        ))}
        {failed ? (
          <div className="spawn-nolist">
            <span>{t("spawn.noList")}</span>
            <button type="button" className="ghost sm" onClick={load}>
              {t("spawn.reload")}
            </button>
          </div>
        ) : null}
      </div>
      {hasEffort ? (
        <>
          <span className="spawn-lab">{t("spawn.effort")}</span>
          <div className="spawn-eff">
            <Seg sheet={false} value={value.effort} options={efforts} onChange={(effort) => onChange({ ...value, effort })} />
          </div>
        </>
      ) : null}
      {changed ? (
        <button type="button" className="spawn-undo" onClick={() => onChange(bot.asked)}>
          <RotateCcw size={13} />
          {t("spawn.reset")}
        </button>
      ) : null}
    </>
  );

  if (mobile) {
    return (
      <BottomSheet open title={bot.spec.name} onClose={onClose}>
        <div className="spawn-insheet">{inner}</div>
      </BottomSheet>
    );
  }
  return createPortal(
    <div ref={panel} className="spawn-pop" role="dialog" aria-label={bot.spec.name} style={place} onClick={(e) => e.stopPropagation()}>
      {inner}
    </div>,
    document.body,
  );
}
