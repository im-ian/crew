// The one line a folded answered card says about its answer.
import { pathOf, shownQuestions } from "./choicePath";
import { answerSummary, questionDone } from "./choiceView";
import type { ChoiceQuestion } from "./types";

/** Longest answer quoted on the line, in characters, before an ellipsis. */
const QUOTE_MAX = 24;

/** 으로 after a final consonant other than ㄹ, 로 after a vowel or ㄹ. */
export function koWith(word: string): string {
  const w = word.trim();
  const last = w.charCodeAt(w.length - 1);
  if (!(last >= 0xac00 && last <= 0xd7a3)) return "(으)로";
  const tail = (last - 0xac00) % 28;
  return tail === 0 || tail === 8 ? "로" : "으로";
}

function clip(text: string): string {
  const t = text.replace(/\s+/g, " ").trim();
  return t.length > QUOTE_MAX ? t.slice(0, QUOTE_MAX - 1).trimEnd() + "…" : t;
}

export type FoldLine =
  | { key: "thread.choiceFoldOne"; vars: { answer: string; with: string } }
  | { key: "thread.choiceFoldNone"; vars: Record<string, never> }
  | { key: "thread.choiceFoldAll"; vars: { n: number } }
  | { key: "thread.choiceFoldSome"; vars: { n: number; m: number } };

/**
 * One question: what was answered, quoted. Several: how many were answered
 * of those on the path the picks took (a follow-up that never came up is not
 * counted, an optional one left empty is).
 */
export function foldLine(questions: ChoiceQuestion[], readAnswer: (q: ChoiceQuestion) => string): FoldLine {
  const picks = questions.map((q) => q.selected || []);
  const path = pathOf(shownQuestions(questions, picks));
  const done = (q: ChoiceQuestion) =>
    questionDone(q, q.selected || [], (q.fields || []).map((f) => f.value || ""), q.other || "");
  if (path.length <= 1) {
    const q = questions[path[0] ?? 0];
    const said = q && done(q) ? readAnswer(q) : "";
    if (!said.trim()) return { key: "thread.choiceFoldNone", vars: {} };
    const answer = clip(said);
    return { key: "thread.choiceFoldOne", vars: { answer, with: koWith(answer.replace(/…$/, "")) } };
  }
  const n = path.filter((i) => done(questions[i])).length;
  return n === path.length
    ? { key: "thread.choiceFoldAll", vars: { n } }
    : { key: "thread.choiceFoldSome", vars: { n, m: path.length } };
}

/** The plain answer of an answered question: picks, typed text and fields. */
export function plainAnswer(q: ChoiceQuestion): string {
  return answerSummary(q, q.selected || [], (q.fields || []).map((f) => f.value || ""), q.other || "");
}
