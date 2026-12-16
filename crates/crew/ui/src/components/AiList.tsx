import { useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { addAi, dropIndex, moveAi, removeAi, takesKey, type AiChoice } from "../aiList";
import { ChevronDown, ChevronUp, GripVertical, Plus, X } from "../icons";
import { useT } from "../LocaleContext";
import { CLIS, cliLabel } from "../options";
import type { AiStanding } from "../types";
import { ModelPicker } from "./ModelPicker";
import { Select } from "./Select";
import { Seg } from "./Seg";
import { pressWokeWindow } from "../press";

type Props = {
  list: AiChoice[];
  active: boolean;
  onChange: (list: AiChoice[]) => void;
  /** The names of the secrets an API key may be picked from. */
  keys?: string[];
  /** How each row stands, in the list's order. */
  standings?: AiStanding[];
  /** Opens Settings › Secrets, where a new key is added. */
  onNewKey?: () => void;
};

const NEW_KEY = "\u0000new";

type Drag = {
  from: number;
  to: number;
  /** Each row's vertical middle when the drag began, in the list's order. */
  mids: number[];
};

/**
 * The default AI as a list: the top one starts a new bot, and a turn whose
 * own AI is out of its limit runs on the others, top to bottom. A row moves
 * by its handle or by the arrows beside it.
 */
export function AiList({ list, active, onChange, keys = [], standings = [], onNewKey }: Props) {
  const t = useT();
  const rows = useRef<(HTMLDivElement | null)[]>([]);
  const [drag, setDrag] = useState<Drag | null>(null);
  // While a row is dragged the list shows where it would land.
  // Keyed by the place each row had before the drag, so the row being
  // dragged keeps its element and the pointer it holds.
  const order = list.map((_, i) => i);
  const shown = drag ? moveAi(order, drag.from, drag.to) : order;

  function change(index: number, next: Partial<AiChoice>) {
    onChange(list.map((ai, i) => (i === index ? { ...ai, ...next } : ai)));
  }

  function grab(e: ReactPointerEvent<HTMLButtonElement>, index: number) {
    // The press that brings the window to the front is not a drag.
    if (e.button !== 0 || pressWokeWindow()) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    const mids = rows.current.slice(0, list.length).map((row) => {
      const box = row?.getBoundingClientRect();
      return box ? box.top + box.height / 2 : 0;
    });
    setDrag({ from: index, to: index, mids });
  }

  function slide(e: ReactPointerEvent<HTMLButtonElement>) {
    if (!drag) return;
    // The button is up and its release went elsewhere: nothing moves.
    if ((e.buttons & 1) === 0) {
      setDrag(null);
      return;
    }
    const to = dropIndex(drag.mids, e.clientY, drag.from);
    if (to !== drag.to) setDrag({ ...drag, to });
  }

  function release() {
    if (!drag) return;
    if (drag.to !== drag.from) onChange(moveAi(list, drag.from, drag.to));
    setDrag(null);
  }

  return (
    <div className="ai-list">
      {shown.map((at, i) => {
        const ai = list[at];
        return (
        <div
          key={at}
          ref={(el) => {
            rows.current[i] = el;
          }}
          className={"ai-item" + (ai.key ? " api" : "") + (skipped(standings[at]) ? " skip" : "")}
        >
        <div className={"ai-row" + (drag?.from === at ? " dragging" : "")}>
          <button
            type="button"
            className="ai-row-btn ai-grip"
            title={t("settings.ai.drag")}
            aria-label={t("settings.ai.drag")}
            disabled={list.length < 2}
            onPointerDown={(e) => grab(e, at)}
            onPointerMove={slide}
            onPointerUp={release}
            onPointerCancel={() => setDrag(null)}
            onLostPointerCapture={() => setDrag(null)}
            onDragStart={(e) => e.preventDefault()}
          >
            <GripVertical size={14} />
          </button>
          <div className="ai-pick">
            <ModelPicker
              cli={ai.cli}
              model={ai.model}
              effort={ai.effort}
              active={active}
              command={ai.cmd}
              onCli={(cli) => change(at, { cli, model: "", effort: "", cmd: "", key: undefined })}
              onModel={(model) => change(at, { model })}
              onEffort={(effort) => change(at, { effort })}
              onCommand={(cmd) => change(at, { cmd })}
            />
          </div>
          <button
            type="button"
            className="ai-row-btn"
            title={t("settings.ai.up")}
            aria-label={t("settings.ai.up")}
            disabled={at === 0}
            onClick={() => onChange(moveAi(list, at, at - 1))}
          >
            <ChevronUp size={14} />
          </button>
          <button
            type="button"
            className="ai-row-btn"
            title={t("settings.ai.down")}
            aria-label={t("settings.ai.down")}
            disabled={at === list.length - 1}
            onClick={() => onChange(moveAi(list, at, at + 1))}
          >
            <ChevronDown size={14} />
          </button>
          <button
            type="button"
            className="ai-row-btn"
            title={t("settings.ai.remove")}
            aria-label={t("settings.ai.remove")}
            disabled={list.length < 2}
            onClick={() => onChange(removeAi(list, at))}
          >
            <X size={14} />
          </button>
        </div>
        {takesKey(ai.cli) && !ai.cmd ? (
          <div className="ai-sub">
            <Seg
              value={ai.key === undefined ? "login" : "key"}
              title={t("settings.ai.mode")}
              sheet={false}
              options={[
                { value: "login", label: t("settings.ai.mode.login") },
                { value: "key", label: t("settings.ai.mode.key") },
              ]}
              onChange={(mode) => change(at, { key: mode === "key" ? keys[0] ?? "" : undefined })}
            />
            {ai.key !== undefined ? (
              <KeyRow
                ai={ai}
                keys={keys}
                state={standings[at] ?? "ok"}
                first={at === 0}
                onPick={(key) => change(at, { key })}
                onNewKey={onNewKey}
              />
            ) : null}
          </div>
        ) : null}
        </div>
        );
      })}
      <button
        type="button"
        className="ghost settings-action"
        onClick={() => onChange(addAi(list, CLIS.map((c) => c.value)))}
      >
        <Plus size={14} />
        {t("settings.ai.add")}
      </button>
    </div>
  );
}

/** A row that is set aside for now: its key was refused, or has no balance or limit. */
function skipped(state: AiStanding | undefined): boolean {
  return state === "rejected" || state === "no_balance";
}

type KeyRowProps = {
  ai: AiChoice;
  keys: string[];
  state: AiStanding;
  /** The top row: the AI a new bot starts on. */
  first: boolean;
  onPick: (key: string) => void;
  onNewKey?: () => void;
};

/** The API key an AI runs on: which secret, and what the provider last said of it. */
function KeyRow({ ai, keys, state, first, onPick, onNewKey }: KeyRowProps) {
  const t = useT();
  const key = ai.key ?? "";
  // A key that is no longer kept stays shown, so it can be told apart from none.
  const names = key && !keys.includes(key) ? [key, ...keys] : keys;
  const options = [
    ...(key ? [] : [{ value: "", label: t("settings.ai.key.pick") }]),
    ...names.map((name) => ({ value: name, label: name })),
    ...(onNewKey ? [{ value: NEW_KEY, label: t("settings.ai.key.new") }] : []),
  ];
  const note =
    state === "rejected"
      ? t("settings.ai.key.rejected")
      : state === "no_balance"
        ? t("settings.ai.key.noBalance")
        : state === "limit"
          ? t("settings.ai.key.limit")
          : key
            ? t(first ? "settings.ai.key.noteFirst" : "settings.ai.key.note")
            : t("settings.ai.key.none", { ai: cliLabel(ai.cli, t) });
  return (
    <>
      <div className="ai-key">
        <Select
          value={key}
          options={options}
          ariaLabel={t("settings.ai.key")}
          title={t("settings.ai.key")}
          searchable={false}
          onChange={(value) => (value === NEW_KEY ? onNewKey?.() : onPick(value))}
        />
        {state === "ok" ? null : (
          <span className="chip bad">
            {t(
              state === "rejected"
                ? "settings.ai.state.rejected"
                : state === "no_balance"
                  ? "settings.ai.state.noBalance"
                  : "settings.ai.state.limit",
            )}
          </span>
        )}
      </div>
      <p className={"ai-key-note" + (state === "ok" ? "" : " bad")}>{note}</p>
    </>
  );
}
