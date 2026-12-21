import { useCallback, useRef, useState, type ReactNode } from "react";
import {
  checkNumber,
  datetimeAnswer,
  isEmail,
  isUrl,
  nights,
  num,
  readDay,
  readShortDay,
  readTime,
  snap,
  splitDatetime,
  splitRange,
  today,
  type FieldKind,
} from "../answerKinds";
import { ChevronDown } from "../icons";
import { useLocale, useT } from "../LocaleContext";
import { isWindows } from "../hostOs";
import { isWeb } from "../web";
import type { AgentInfo, ChoiceField, Group } from "../types";
import { BotField, FileField, FolderField, OrderField } from "./AnswerPicks";
import { Calendar } from "./Calendar";
import { PickerLayer } from "./PickerLayer";
import { Slider } from "./Slider";
import { TimeColumns } from "./TimeColumns";

/** The kinds this component draws; the rest stay a line of text. */
export const DRAWN: FieldKind[] = ["date", "time", "datetime", "daterange", "number", "slider", "long", "url", "email", "order", "file", "folder", "bot"];

export function drawsKind(f: ChoiceField): boolean {
  return !f.secret && !!f.kind && DRAWN.includes(f.kind);
}

/**
 * One answer field of a question card, by its kind. It keeps the value as
 * the bot reads it (`2026-12-20`, `15:30`, `2026-12-01T22:00:00+09:00`,
 * `a/b`, a number) and shows it the way a person does.
 */
export function AnswerField({
  field,
  value,
  labelId,
  disabled,
  onChange,
  onEnter,
  agents = [],
  groups = [],
  onOpenFile,
}: {
  field: ChoiceField;
  value: string;
  labelId: string;
  disabled?: boolean;
  onChange: (next: string) => void;
  onEnter?: () => void;
  /** The roster a bot field picks from, and the groups. */
  agents?: AgentInfo[];
  groups?: readonly Group[];
  onOpenFile?: (path: string) => void;
}) {
  switch (field.kind) {
    case "order":
      return <OrderField field={field} value={value} disabled={disabled} onChange={onChange} />;
    case "file":
      return <FileField field={field} value={value} disabled={disabled} onChange={onChange} onOpen={onOpenFile} />;
    case "folder":
      return <FolderField field={field} id={`${labelId}-folder`} value={value} onChange={onChange} />;
    case "bot":
      return <BotField field={field} value={value} disabled={disabled} agents={agents} groups={groups} onChange={onChange} />;
    case "date":
    case "time":
    case "datetime":
    case "daterange":
      return <WhenField field={field} value={value} labelId={labelId} disabled={disabled} onChange={onChange} />;
    case "number":
      return <NumberField field={field} value={value} labelId={labelId} disabled={disabled} onChange={onChange} onEnter={onEnter} />;
    case "slider":
      return <SliderField field={field} value={value} disabled={disabled} onChange={onChange} />;
    case "long":
      return <LongField field={field} value={value} labelId={labelId} disabled={disabled} onChange={onChange} />;
    case "url":
    case "email":
      return <CheckedField field={field} value={value} labelId={labelId} disabled={disabled} onChange={onChange} onEnter={onEnter} />;
    default:
      return null;
  }
}

function Say({ children, bad }: { children: ReactNode; bad?: boolean }) {
  if (!children) return null;
  return <p className={"answer-say" + (bad ? " is-bad" : "")}>{children}</p>;
}

const CalIcon = () => (
  <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <rect width="18" height="18" x="3" y="4" rx="2" />
    <path d="M16 2v4M8 2v4M3 10h18" />
  </svg>
);
const ClockIcon = () => (
  <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <circle cx="12" cy="12" r="10" />
    <path d="M12 6v6l4 2" />
  </svg>
);

/** A day, a time, both, or a range: a field that reads in words and opens Crew's picker. */
function WhenField({
  field,
  value,
  labelId,
  disabled,
  onChange,
}: {
  field: ChoiceField;
  value: string;
  labelId: string;
  disabled?: boolean;
  onChange: (next: string) => void;
}) {
  const t = useT();
  const { locale } = useLocale();
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLButtonElement | null>(null);
  const close = useCallback(() => setOpen(false), []);
  const kind = field.kind;
  const step = field.step || 5;

  let shown = "";
  let sub = "";
  if (kind === "date") shown = readDay(value, locale);
  if (kind === "time") shown = readTime(value, locale);
  if (kind === "datetime") {
    const { day, time } = splitDatetime(value);
    if (day) {
      shown = `${readDay(day, locale)} ${readTime(time, locale)}`;
      sub = t(
        isWeb() ? "picker.localTime.web" : isWindows() ? "picker.localTime.win" : "picker.localTime",
      );
    }
  }
  const range = kind === "daterange" ? splitRange(value) : { a: "", b: "" };
  if (kind === "daterange" && range.a) {
    shown = range.b ? `${readShortDay(range.a, locale)} – ${readShortDay(range.b, locale)}` : `${readShortDay(range.a, locale)} – …`;
    if (range.b) sub = t("picker.nights", { nights: nights(range.a, range.b), days: nights(range.a, range.b) + 1 });
  }
  const bounds =
    (kind === "date" || kind === "daterange") && (field.min || field.max)
      ? t("picker.within", { min: field.min ? readShortDay(field.min, locale) : "", max: field.max ? readShortDay(field.max, locale) : "" })
      : "";
  const placeholder =
    kind === "time" ? t("picker.pickTime") : kind === "datetime" ? t("picker.pickDatetime") : kind === "daterange" ? t("picker.pickRange") : t("picker.pickDate");

  const dt = kind === "datetime" ? splitDatetime(value || field.default || "") : { day: "", time: "" };

  return (
    <>
      <button
        ref={anchor}
        type="button"
        className="answer-trigger"
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-labelledby={labelId}
        aria-describedby={shown ? undefined : undefined}
        disabled={disabled}
        onClick={() => setOpen((o) => !o)}
      >
        {kind === "time" ? <ClockIcon /> : <CalIcon />}
        <span className={"answer-trigger-value" + (shown ? "" : " is-empty")}>{shown || placeholder}</span>
        <ChevronDown size={14} />
      </button>
      <Say>{[sub, bounds].filter(Boolean).join(" · ")}</Say>
      {open ? (
        <PickerLayer anchor={anchor} title={field.label} wide={kind === "datetime"} onClose={close}>
          {kind === "date" ? (
            <Calendar
              value={value}
              min={field.min}
              max={field.max}
              onPick={(p) => {
                if ("day" in p) {
                  onChange(p.day);
                  close();
                }
              }}
            />
          ) : kind === "daterange" ? (
            <Calendar
              range
              a={range.a}
              b={range.b}
              min={field.min}
              max={field.max}
              onPick={(p) => {
                if ("a" in p) {
                  onChange(p.b ? `${p.a}/${p.b}` : `${p.a}/`);
                  if (p.done) window.setTimeout(close, 250);
                }
              }}
            />
          ) : kind === "time" ? (
            <>
              <TimeColumns value={value || field.default || "09:00"} step={step} onPick={onChange} />
              <DoneRow onDone={close} />
            </>
          ) : (
            <>
              <div className="picker-both">
                <Calendar
                  value={dt.day}
                  min={field.min?.slice(0, 10)}
                  max={field.max?.slice(0, 10)}
                  onPick={(p) => {
                    if ("day" in p) onChange(datetimeAnswer(p.day, dt.time || "09:00"));
                  }}
                />
                <TimeColumns value={dt.time || "09:00"} step={step} onPick={(hhmm) => onChange(datetimeAnswer(dt.day || today(), hhmm))} />
              </div>
              <DoneRow onDone={close} />
            </>
          )}
        </PickerLayer>
      ) : null}
    </>
  );
}

function DoneRow({ onDone }: { onDone: () => void }) {
  const t = useT();
  return (
    <div className="picker-foot">
      <button type="button" className="primary sm" onClick={onDone}>
        {t("picker.ok")}
      </button>
    </div>
  );
}

/** − value unit +: only a number gets in, and its bounds are said under it. */
function NumberField({
  field,
  value,
  labelId,
  disabled,
  onChange,
  onEnter,
}: {
  field: ChoiceField;
  value: string;
  labelId: string;
  disabled?: boolean;
  onChange: (next: string) => void;
  onEnter?: () => void;
}) {
  const t = useT();
  const min = num(field.min);
  const max = num(field.max);
  const step = field.step && field.step > 0 ? field.step : 1;
  const state = checkNumber(value, min, max);
  const bad = state === "nan" || state === "low" || state === "high";
  const n = Number(value);
  const bump = (by: number) => {
    const base = state === "ok" ? n : (min ?? 0);
    const next = snap(base + by * step, min ?? -Infinity, max ?? Infinity, step);
    onChange(String(Number.isFinite(next) ? next : base + by * step));
  };
  const range =
    min !== undefined || max !== undefined ? `${min ?? ""}~${max ?? ""}${field.unit ?? ""}` : "";
  return (
    <>
      <div className={"answer-num" + (bad ? " is-bad" : "")}>
        <button type="button" aria-label={t("picker.less")} disabled={disabled || (state === "ok" && min !== undefined && n <= min)} onClick={() => bump(-1)}>
          −
        </button>
        <input
          inputMode="decimal"
          value={value}
          disabled={disabled}
          aria-labelledby={labelId}
          aria-invalid={bad}
          onBeforeInput={(e) => {
            const data = (e.nativeEvent as InputEvent).data;
            if (data && /[^0-9.\-]/.test(data)) e.preventDefault();
          }}
          onChange={(e) => onChange(e.target.value.replace(/[^0-9.\-]/g, ""))}
          onKeyDown={(e) => {
            if (e.key === "ArrowUp" || e.key === "ArrowDown") {
              e.preventDefault();
              bump(e.key === "ArrowUp" ? 1 : -1);
            }
            if (e.key === "Enter" && !e.nativeEvent.isComposing) {
              e.preventDefault();
              onEnter?.();
            }
          }}
        />
        {field.unit ? <span className="answer-num-unit">{field.unit}</span> : null}
        <button type="button" aria-label={t("picker.more")} disabled={disabled || (state === "ok" && max !== undefined && n >= max)} onClick={() => bump(1)}>
          +
        </button>
      </div>
      <Say bad={bad}>{bad ? (state === "nan" ? t("picker.notNumber") : t("picker.outOfRange", { range })) : range}</Say>
    </>
  );
}

function SliderField({
  field,
  value,
  disabled,
  onChange,
}: {
  field: ChoiceField;
  value: string;
  disabled?: boolean;
  onChange: (next: string) => void;
}) {
  const min = num(field.min) ?? 0;
  const max = num(field.max) ?? 100;
  const step = field.step && field.step > 0 ? field.step : 1;
  const start = num(value) ?? num(field.default) ?? min;
  const ticks = field.ticks && (max - min) / step <= 20 ? Math.floor((max - min) / step) + 1 : 0;
  return (
    <div className="answer-slider">
      <div className="answer-slider-now">
        <output>{start}</output>
        {field.unit ? <span>{field.unit}</span> : null}
      </div>
      <Slider min={min} max={max} step={step} value={start} label={field.label} unit={field.unit} disabled={disabled} onChange={(n) => onChange(String(n))} />
      {ticks ? (
        <div className="answer-ticks" aria-hidden="true">
          {Array.from({ length: ticks }, (_, i) => (
            <i key={i} />
          ))}
        </div>
      ) : null}
      <div className="answer-slider-ends">
        <span>{field.left || `${min}${field.unit ?? ""}`}</span>
        <span>{field.right || `${max}${field.unit ?? ""}`}</span>
      </div>
    </div>
  );
}

/** Lines of text: the box grows with them, then scrolls. */
function LongField({
  field,
  value,
  labelId,
  disabled,
  onChange,
}: {
  field: ChoiceField;
  value: string;
  labelId: string;
  disabled?: boolean;
  onChange: (next: string) => void;
}) {
  const t = useT();
  const box = useRef<HTMLTextAreaElement | null>(null);
  const grow = (el: HTMLTextAreaElement | null) => {
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight + 2, 240)}px`;
  };
  return (
    <>
      <textarea
        ref={(el) => {
          box.current = el;
          grow(el);
        }}
        className="textin answer-long"
        rows={3}
        // Return breaks the line here everywhere; the card's button goes on.
        enterKeyHint="enter"
        value={value}
        disabled={disabled}
        aria-labelledby={labelId}
        placeholder={field.default ?? ""}
        onChange={(e) => {
          onChange(e.target.value);
          grow(e.target);
        }}
      />
      <div className="answer-count">{t("picker.chars", { count: value.length })}</div>
    </>
  );
}

/** An address or an email: checked when the field is left, said under it. */
function CheckedField({
  field,
  value,
  labelId,
  disabled,
  onChange,
  onEnter,
}: {
  field: ChoiceField;
  value: string;
  labelId: string;
  disabled?: boolean;
  onChange: (next: string) => void;
  onEnter?: () => void;
}) {
  const t = useT();
  const [left, setLeft] = useState(false);
  const url = field.kind === "url";
  const ok = !value.trim() || (url ? isUrl(value) : isEmail(value));
  const bad = left && !ok;
  return (
    <>
      <input
        className={"textin answer-line" + (bad ? " is-bad" : "")}
        type={url ? "url" : "email"}
        inputMode={url ? "url" : "email"}
        spellCheck={false}
        autoCapitalize="off"
        value={value}
        disabled={disabled}
        placeholder={url ? "https://" : "name@example.com"}
        aria-labelledby={labelId}
        aria-invalid={bad}
        onChange={(e) => onChange(e.target.value)}
        onBlur={() => setLeft(true)}
        onKeyDown={(e) => {
          if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
          e.preventDefault();
          setLeft(true);
          if (ok) onEnter?.();
        }}
      />
      <Say bad={bad}>{bad ? (url ? t("picker.badUrl") : t("picker.badEmail")) : ""}</Say>
    </>
  );
}

/** Whether a field's value can be sent: a half-typed address or a stray number holds the card. */
export function fieldReady(f: ChoiceField, value: string): boolean {
  const v = (value || "").trim();
  if (!v) return true;
  switch (f.kind) {
    case "number":
      return checkNumber(v, num(f.min), num(f.max)) === "ok";
    case "url":
      return isUrl(v);
    case "email":
      return isEmail(v);
    case "daterange":
      return !!splitRange(v).b;
    default:
      return true;
  }
}
