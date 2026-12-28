// A line with skills picked into it. It reads `/name` where each stands, and
// the message keeps which of those were picked. Inside the window a picked one
// is marked instead, so trimming, quoting and markdown leave it in place.
import type { SkillUse } from "./types";

// Noncharacters: no text someone types or pastes holds them.
const OPEN = "\uFDD0";
const CLOSE = "\uFDD1";

/** What stands for one picked skill. Odd parts of a split are the names. */
export const SKILL_MARK = /\uFDD0([^\uFDD0\uFDD1]*)\uFDD1/;
const MARKS = new RegExp(SKILL_MARK.source, "g");
const AT = new RegExp(SKILL_MARK.source, "y");

export function skillMark(name: string): string {
  return OPEN + name + CLOSE;
}

/** The mark that starts at `i` of `text`, if one does. */
export function skillAt(text: string, i: number): { name: string; length: number } | null {
  AT.lastIndex = i;
  const m = AT.exec(text);
  return m ? { name: m[1], length: m[0].length } : null;
}

/** The words with each mark as the `/name` it reads. */
export function plainSkills(marked: string): string {
  return marked.replace(MARKS, "/$1");
}

/** The text of one picked skill; `nth` counts the marks from the start of the line. */
export type SkillBodyOf = (name: string, nth: number) => string | undefined;

/** The words the bot will hear, as far as the window knows them. */
export function heardSkills(marked: string, bodyOf: SkillBodyOf): string {
  let nth = 0;
  return marked.replace(MARKS, (_, name: string) => bodyOf(name, nth++) ?? "/" + name);
}

/** A marked line as it is sent: its words, and where each picked `/name` is, in characters. */
export function unmarkSkills(
  marked: string,
  bodyOf: SkillBodyOf = () => undefined,
): { text: string; skills: SkillUse[] } {
  const skills: SkillUse[] = [];
  let text = "";
  let at = 0;
  marked.split(SKILL_MARK).forEach((part, i) => {
    if (i % 2) {
      const body = bodyOf(part, skills.length);
      skills.push({ name: part, at, ...(body ? { body } : null) });
    }
    const words = i % 2 ? "/" + part : part;
    text += words;
    at += Array.from(words).length;
  });
  return { text, skills };
}

/** A sent line with each picked `/name` marked. One a mask has moved is the next in order. */
export function markSkills(text: string, skills: readonly SkillUse[] | undefined): string {
  if (!skills?.length) return text;
  let out = "";
  let end = 0;
  for (const { name, at } of skills) {
    const token = "/" + name;
    // `at` counts characters; the string counts UTF-16 units.
    let start = Array.from(text).slice(0, at).join("").length;
    if (start < end || !text.startsWith(token, start)) start = text.indexOf(token, end);
    if (start < 0) continue;
    out += text.slice(end, start) + skillMark(name);
    end = start + token.length;
  }
  return out + text.slice(end);
}
