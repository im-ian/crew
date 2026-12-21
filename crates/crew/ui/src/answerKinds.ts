// What a typed answer field works out without the screen: how a date or a
// time reads, what the bot gets, and whether a number, address or email is
// right. Dates are local calendar days (`YYYY-MM-DD`), times `HH:MM`.
import type { ChoiceField } from "./types";

export type FieldKind = NonNullable<ChoiceField["kind"]>;

const pad = (n: number) => String(n).padStart(2, "0");

/** `2026-12-20` → that local day at midnight. */
export function dayOf(iso: string): Date {
  const [y, m, d] = iso.split("-").map(Number);
  return new Date(y, (m || 1) - 1, d || 1);
}

/** A local day as `YYYY-MM-DD`. */
export function isoDay(d: Date): string {
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

export function addDays(d: Date, n: number): Date {
  const x = new Date(d);
  x.setDate(x.getDate() + n);
  return x;
}

export function isDay(s: string): boolean {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(s)) return false;
  return isoDay(dayOf(s)) === s;
}

export function isTime(s: string): boolean {
  const m = /^(\d{2}):(\d{2})$/.exec(s);
  return !!m && Number(m[1]) < 24 && Number(m[2]) < 60;
}

const KO_DAYS = "일월화수목금토";
const EN_DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const EN_MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

export function weekdays(locale: string): string[] {
  return locale === "ko" ? [...KO_DAYS] : EN_DAYS;
}

/** The calendar's title: `2026년 12월` / `Dec 2026`. */
export function monthTitle(year: number, month: number, locale: string): string {
  return locale === "ko" ? `${year}년 ${month + 1}월` : `${EN_MONTHS[month]} ${year}`;
}

/** `2026년 12월 20일 (일)` / `Sun, Dec 20, 2026`. */
export function readDay(iso: string, locale: string): string {
  if (!isDay(iso)) return "";
  const d = dayOf(iso);
  if (locale === "ko") return `${d.getFullYear()}년 ${d.getMonth() + 1}월 ${d.getDate()}일 (${KO_DAYS[d.getDay()]})`;
  return `${EN_DAYS[d.getDay()]}, ${EN_MONTHS[d.getMonth()]} ${d.getDate()}, ${d.getFullYear()}`;
}

/** `12월 20일 (일)` / `Sun, Dec 20`: a range's ends. */
export function readShortDay(iso: string, locale: string): string {
  if (!isDay(iso)) return "";
  const d = dayOf(iso);
  if (locale === "ko") return `${d.getMonth() + 1}월 ${d.getDate()}일 (${KO_DAYS[d.getDay()]})`;
  return `${EN_DAYS[d.getDay()]}, ${EN_MONTHS[d.getMonth()]} ${d.getDate()}`;
}

/** `오후 3:30` / `3:30 PM`. */
export function readTime(hhmm: string, locale: string): string {
  if (!isTime(hhmm)) return "";
  const [h, m] = hhmm.split(":").map(Number);
  const h12 = h % 12 || 12;
  return locale === "ko" ? `${h < 12 ? "오전" : "오후"} ${h12}:${pad(m)}` : `${h12}:${pad(m)} ${h < 12 ? "AM" : "PM"}`;
}

/** The full day for a screen reader: `2026년 12월 20일 일요일`. */
export function speakDay(d: Date, locale: string): string {
  if (locale === "ko") return `${d.getFullYear()}년 ${d.getMonth() + 1}월 ${d.getDate()}일 ${KO_DAYS[d.getDay()]}요일`;
  return d.toLocaleDateString("en-US", { weekday: "long", year: "numeric", month: "long", day: "numeric" });
}

/** Nights between two days: 12-24 → 12-27 is 3. */
export function nights(a: string, b: string): number {
  return Math.round((dayOf(b).getTime() - dayOf(a).getTime()) / 864e5);
}

/** The offset of the clock this page is running on, at that moment: `+09:00`. */
export function offsetAt(day: string, hhmm: string): string {
  const [h, m] = hhmm.split(":").map(Number);
  const at = dayOf(day);
  at.setHours(h, m);
  const off = -at.getTimezoneOffset();
  const sign = off >= 0 ? "+" : "-";
  const a = Math.abs(off);
  return `${sign}${pad(Math.floor(a / 60))}:${pad(a % 60)}`;
}

/** A date and time as the bot gets it: `2026-12-01T22:00:00+09:00`. */
export function datetimeAnswer(day: string, hhmm: string): string {
  if (!isDay(day) || !isTime(hhmm)) return "";
  return `${day}T${hhmm}:00${offsetAt(day, hhmm)}`;
}

/** Back from an answer (or a `YYYY-MM-DDTHH:MM` default) to its day and time. */
export function splitDatetime(v: string): { day: string; time: string } {
  const m = /^(\d{4}-\d{2}-\d{2})T(\d{2}:\d{2})/.exec(v || "");
  return m ? { day: m[1], time: m[2] } : { day: "", time: "" };
}

/** A range as the bot gets it, `a/b`, and back. */
export function splitRange(v: string): { a: string; b: string } {
  const [a = "", b = ""] = (v || "").split("/");
  return { a: isDay(a) ? a : "", b: isDay(b) ? b : "" };
}

/**
 * What a person types for a time: `15:30`, `3:30`, `오후 3:30`, `3시 30분`,
 * `3:30 pm`. Rounded to the step. Null when it is not a time.
 */
export function parseTyped(text: string, step = 1): string | null {
  const v = text.trim().toLowerCase().replace(/\s+/g, "");
  const m = /^(오전|오후|am|pm)?(\d{1,2})(?::|시)?(\d{1,2})?분?(am|pm)?$/.exec(v);
  if (!m) return null;
  let h = Number(m[2]);
  let min = Number(m[3] || 0);
  const half = m[1] || m[4];
  if (half === "오후" || half === "pm") {
    if (h > 12) return null;
    if (h < 12) h += 12;
  }
  if ((half === "오전" || half === "am") && h === 12) h = 0;
  if (h > 23 || min > 59) return null;
  const s = Math.max(1, step);
  min = Math.round(min / s) * s;
  if (min >= 60) {
    min = 0;
    h = (h + 1) % 24;
  }
  return `${pad(h)}:${pad(min)}`;
}

/** Minutes a time column offers. */
export function minuteSteps(step = 5): number[] {
  const s = Math.min(60, Math.max(1, Math.round(step)));
  return Array.from({ length: Math.ceil(60 / s) }, (_, i) => i * s).filter((m) => m < 60);
}

/** A number the field accepts, or why not. */
export function checkNumber(text: string, min?: number, max?: number): "ok" | "empty" | "nan" | "low" | "high" {
  const v = text.trim();
  if (!v) return "empty";
  if (!/^-?\d+(\.\d+)?$/.test(v)) return "nan";
  const n = Number(v);
  if (min !== undefined && n < min) return "low";
  if (max !== undefined && n > max) return "high";
  return "ok";
}

/** Keeps a value on its step from `min`, inside the bounds. */
export function snap(n: number, min: number, max: number, step: number): number {
  const s = step > 0 ? step : 1;
  const v = Math.round((n - min) / s) * s + min;
  const clamped = Math.min(max, Math.max(min, v));
  // Floating steps (0.1) round back to the step's own decimals.
  const dec = (String(s).split(".")[1] || "").length;
  return Number(clamped.toFixed(dec));
}

export function isUrl(v: string): boolean {
  return /^https?:\/\/[^\s/$.?#][^\s]*\.[^\s]+$/i.test(v.trim()) || /^https?:\/\/localhost(:\d+)?(\/\S*)?$/i.test(v.trim());
}

export function isEmail(v: string): boolean {
  return /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(v.trim());
}

/** A number bound from a field (`min`, `max` come as strings). */
export function num(v?: string | null): number | undefined {
  if (v === undefined || v === null || v === "") return undefined;
  const n = Number(v);
  return Number.isFinite(n) ? n : undefined;
}

/** Today, local. The calendar rings it. */
export function today(): string {
  return isoDay(new Date());
}

/** How an answered field reads on the card, in place of the field. */
export function readAnswer(f: ChoiceField, value: string, locale: string): string {
  const v = (value || "").trim();
  if (!v) return "";
  switch (f.kind) {
    case "date":
      return readDay(v, locale) || v;
    case "time":
      return readTime(v, locale) || v;
    case "datetime": {
      const { day, time } = splitDatetime(v);
      return day ? `${readDay(day, locale)} ${readTime(time, locale)}` : v;
    }
    case "daterange": {
      const { a, b } = splitRange(v);
      return a && b ? `${readShortDay(a, locale)} – ${readShortDay(b, locale)}` : v;
    }
    case "number":
    case "slider":
      return f.unit ? `${v}${locale === "ko" ? "" : " "}${f.unit}` : v;
    case "order":
      return v.split("\n").map((x, i) => `${i + 1}. ${x}`).join("  ");
    case "file":
      return v.split("\n").map((p) => p.split("/").pop() || p).join(", ");
    case "bot":
      return v.split(", ").map((s) => /\((.*)\)$/.exec(s)?.[1] ?? s).join(", ");
    default:
      return v;
  }
}

/**
 * What a field answers when left as it opened: a slider sits on its default
 * (or its low end), a field with a default gives that. Nothing otherwise.
 */
export function defaultAnswer(f: ChoiceField): string {
  const d = (f.default ?? "").trim();
  switch (f.kind) {
    case "slider":
      return String(num(d) ?? num(f.min) ?? 0);
    case "number":
      return num(d) !== undefined ? String(num(d)) : "";
    case "date":
      return isDay(d) ? d : "";
    case "time":
      return isTime(d) ? d : "";
    case "datetime": {
      const { day, time } = splitDatetime(d);
      return datetimeAnswer(day, time);
    }
    case "long":
    case "url":
    case "email":
      return d;
    // Left as given, the items are the order.
    case "order":
      return (f.items || []).join("\n");
    default:
      return "";
  }
}

/** A field's answer as sent: what was typed or picked, else its default. */
export function fieldAnswer(f: ChoiceField, v: string): string {
  const typed = (v || "").trim();
  if (typed || !f.kind || f.kind === "text") return f.kind === "long" ? (v || "").replace(/\s+$/, "") : typed || v || "";
  return defaultAnswer(f);
}
