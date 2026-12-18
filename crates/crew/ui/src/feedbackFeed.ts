// How the 피드백 tab lays the marks out as a timeline: grouped by day, and a
// reply's quote with its pictures taken out of the text.
import type { FeedbackMark } from "./api";
import { isPictureHref } from "./markdown";

export type QuotePicture = { alt: string; href: string };

/** The quote as words, plus the pictures it names. The daemon keeps only the
 *  first 160 characters, so a picture may be cut off: that one shows as its
 *  alt text, or nothing when even the alt is gone. */
export function parseQuote(quote: string | undefined): { text: string; pictures: QuotePicture[] } {
  const pictures: QuotePicture[] = [];
  let text = (quote ?? "").replace(/!\[([^\]]*)\]\(([^)\s]*)\)/g, (_all, alt: string, href: string) => {
    if (href && isPictureHref(href)) {
      pictures.push({ alt, href });
      return " ";
    }
    return ` ${alt} `;
  });
  // A picture cut by the 160 characters: `![alt](/path/to` or `![al`.
  text = text.replace(/!\[([^\]]*)\](?:\([^)]*)?$/, " $1 ").replace(/!\[[^\]]*$/, " ");
  return { text: text.replace(/\s+/g, " ").trim(), pictures };
}

export type Day = { key: string; kind: "today" | "yesterday" | "date"; date: Date; marks: FeedbackMark[] };

const dayKey = (d: Date) => `${d.getFullYear()}-${d.getMonth()}-${d.getDate()}`;

/** Marks newest first, in one group for each calendar day. */
export function groupByDay(marks: readonly FeedbackMark[], now: Date): Day[] {
  const today = dayKey(now);
  const yesterday = dayKey(new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1));
  const days: Day[] = [];
  for (const m of [...marks].sort((a, b) => b.ts - a.ts)) {
    const date = new Date(m.ts);
    const key = dayKey(date);
    let day = days[days.length - 1];
    if (!day || day.key !== key) {
      day = { key, kind: key === today ? "today" : key === yesterday ? "yesterday" : "date", date, marks: [] };
      days.push(day);
    }
    day.marks.push(m);
  }
  return days;
}

/** "12월 16일(수)" in Korean, "Wed, Dec 16" in English. */
export function dateLabel(date: Date, locale: string): string {
  return date
    .toLocaleDateString(locale, { month: "long", day: "numeric", weekday: "short" })
    .replace(/\s+\(/, "(");
}
