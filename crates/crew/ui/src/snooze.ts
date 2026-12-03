// When a question card put off comes back: the ready-made times, and the
// words for one (on the card and to the bot).
import { addDays, isoDay, readShortDay, readTime } from "./answerKinds";

export type SnoozeChoice = { key: "hour" | "evening" | "morning"; until: number; when: string; at: string };

const pad = (n: number) => String(n).padStart(2, "0");
const hhmm = (d: Date) => `${pad(d.getHours())}:${pad(d.getMinutes())}`;

/** `오늘 오후 3:10`, `내일 오전 9:00`, `12월 4일 (금) 오전 10:00`. */
export function snoozeWords(until: Date, now: Date, locale: string): string {
  const day = isoDay(until);
  const time = readTime(hhmm(until), locale);
  if (day === isoDay(now)) return locale === "ko" ? `오늘 ${time}` : `today ${time}`;
  if (day === isoDay(addDays(now, 1))) return locale === "ko" ? `내일 ${time}` : `tomorrow ${time}`;
  return `${readShortDay(day, locale)} ${time}`;
}

/** In an hour; this evening at six, while before five; tomorrow at nine. */
export function snoozeChoices(now: Date, locale: string): SnoozeChoice[] {
  const hour = new Date(now.getTime() + 60 * 60 * 1000);
  hour.setSeconds(0, 0);
  const evening = new Date(now);
  evening.setHours(18, 0, 0, 0);
  const morning = addDays(now, 1);
  morning.setHours(9, 0, 0, 0);
  const at = (d: Date) => (isoDay(d) === isoDay(now) ? readTime(hhmm(d), locale) : `${readShortDay(isoDay(d), locale)} ${readTime(hhmm(d), locale)}`);
  const out: SnoozeChoice[] = [{ key: "hour", until: hour.getTime(), when: snoozeWords(hour, now, locale), at: at(hour) }];
  if (now.getHours() < 17) out.push({ key: "evening", until: evening.getTime(), when: snoozeWords(evening, now, locale), at: at(evening) });
  out.push({ key: "morning", until: morning.getTime(), when: snoozeWords(morning, now, locale), at: at(morning) });
  return out;
}

/** A day and a time picked by hand, as a moment. */
export function snoozeAt(day: string, time: string): Date {
  const [y, m, d] = day.split("-").map(Number);
  const [h, min] = time.split(":").map(Number);
  return new Date(y, m - 1, d, h, min, 0, 0);
}

/** Put off, and its time not come yet. */
export function isSnoozed(card: { state: string; snoozed_until?: number | null }, now = Date.now()): boolean {
  return card.state === "pending" && !!card.snoozed_until && card.snoozed_until > now;
}
