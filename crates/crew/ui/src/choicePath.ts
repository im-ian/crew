import type { ChoiceQuestion } from "./types";

/**
 * Which questions are on the user's path, as the daemon reads it
 * (`choice::shown_questions`): one with `when` conditions only when each
 * names an earlier question that is itself on the path and has one of its
 * options picked. In order, so a chain follows from its start. `picks` are
 * the option ids picked per question; a typed answer does not count.
 */
export function shownQuestions(questions: ChoiceQuestion[], picks: string[][]): boolean[] {
  const shown: boolean[] = [];
  questions.forEach((q) => {
    const holds = (q.when || []).every((c) => {
      const then = questions[c.q];
      if (!then || !shown[c.q]) return false;
      return pickedLabels(then, picks[c.q]).some((label) => c.any.includes(label));
    });
    shown.push(holds);
  });
  return shown;
}

/** The labels of the options picked, in the order picked. */
function pickedLabels(q: ChoiceQuestion, row: string[] = []): string[] {
  return row.flatMap((id) => (q.options || []).filter((o) => o.id === id).map((o) => o.label));
}

/**
 * `picks` with each question on the path that recommends an option answered
 * by it (a single pick by the first). In order, so a follow-up a
 * recommendation leads to is filled too; the rest stay as they were.
 */
export function recommendedPicks(questions: ChoiceQuestion[], picks: string[][]): string[][] {
  const next = questions.map((_, i) => picks[i] || []);
  questions.forEach((q, i) => {
    const ids = (q.options || []).filter((o) => o.recommended).map((o) => o.id);
    if (ids.length && shownQuestions(questions, next)[i]) next[i] = q.multi ? ids : ids.slice(0, 1);
  });
  return next;
}

/** The questions on the path, by their place in the card. */
export function pathOf(shown: boolean[]): number[] {
  return shown.flatMap((on, i) => (on ? [i] : []));
}

/**
 * Whether more questions may still come on the path: one off it whose every
 * condition either holds, or waits on a question not answered yet (nothing
 * picked or typed) that is on the path or may come on it. A question already
 * answered another way is taken as it stands.
 */
export function mayGrow(questions: ChoiceQuestion[], picks: string[][], others: string[] = []): boolean {
  const shown = shownQuestions(questions, picks);
  const may: boolean[] = [];
  questions.forEach((q, i) => {
    if (shown[i]) {
      may.push(true);
      return;
    }
    may.push(
      (q.when || []).every((c) => {
        const then = questions[c.q];
        if (!then || !may[c.q]) return false;
        if (!(picks[c.q] || []).length && !(others[c.q] || "").trim()) return true;
        return shown[c.q] && pickedLabels(then, picks[c.q]).some((label) => c.any.includes(label));
      }),
    );
  });
  return questions.some((_, i) => !shown[i] && may[i]);
}

/**
 * What a follow-up hangs on, to say so under its title: the earlier
 * question's number (from 1) and the label that led here, the first of its
 * labels that is picked (or the first it names). Null for a question asked
 * either way.
 */
export function followsFrom(
  questions: ChoiceQuestion[],
  picks: string[][],
  qi: number,
): { n: number; label: string } | null {
  const c = (questions[qi]?.when || [])[0];
  if (!c) return null;
  const then = questions[c.q];
  const picked = then ? pickedLabels(then, picks[c.q]) : [];
  const label = c.any.find((l) => picked.includes(l)) ?? c.any[0] ?? "";
  return { n: c.q + 1, label };
}
