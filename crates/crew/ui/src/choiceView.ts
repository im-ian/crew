import type { ChoiceField, ChoiceOption, ChoiceQuestion } from "./types";

export function shortLabels(options: ChoiceOption[]): boolean {
  return options.every((o) => (o.label || "").trim().length <= 3);
}

/** The badge a long option shows: A–Z, then 27, 28, … A later row never wears A again. */
export function optionBadge(i: number): string {
  return i < 26 ? String.fromCharCode(65 + i) : String(i + 1);
}

export function optionView(o: ChoiceOption, i: number, short: boolean) {
  const label = (o.label || "").trim() || optionBadge(i);
  const desc = (o.description || "").trim();
  const badge = short ? label : optionBadge(i);
  const title = short ? desc : label;
  const sub = !short && desc && desc !== label ? desc : null;
  return { badge, title, sub };
}

// The answered row is not rendered at its place in the question, so the badge uses that place.
export function answeredOptionView(options: ChoiceOption[], option: ChoiceOption) {
  const i = options.findIndex((item) => item.id === option.id);
  return optionView(option, i < 0 ? 0 : i, shortLabels(options));
}


// The letter after the options, skipping any a short label already uses as
// its badge, so a typed answer never looks like one of the options.
export function otherBadge(options: ChoiceOption[]): string {
  const short = shortLabels(options);
  const taken = new Set(options.map((o, i) => optionView(o, i, short).badge));
  for (let k = 0; k < 26; k++) {
    const letter = String.fromCharCode(65 + ((options.length + k) % 26));
    if (!taken.has(letter)) return letter;
  }
  return "+";
}

/**
 * Whether the user gave this question anything. What it still needs before
 * the card can go is [`missingOf`]'s.
 */
export function questionDone(
  q: ChoiceQuestion,
  picks: string[] = [],
  values: string[] = [],
  other = "",
): boolean {
  const picked = (q.options || []).length > 0 && (picks.length > 0 || other.trim() !== "");
  return picked || values.some((v) => v.trim() !== "");
}

/**
 * The text box beside a question's options that takes the user's own words.
 * It stands in for the typed-answer row, which would be a second place to
 * write the same thing. -1 when there is none: a day, a number or a secret
 * box cannot hold a free answer.
 */
export function freeField(q: ChoiceQuestion): number {
  if (!(q.options || []).length) return -1;
  return (q.fields || []).findIndex((f) => !f.secret && (!f.kind || f.kind === "text" || f.kind === "long"));
}

/** A question's part that is still to be filled: its options (`"pick"`), or a field by its place. */
export type Need = "pick" | number;

/**
 * What a question still needs before the card can go. An answer is required
 * unless the bot marked it optional: an option picked or typed (or a file
 * attached), and every field filled. `values` are as they would be sent, a
 * typed field's default already in.
 */
/**
 * Whether an input may stay empty. Marked `--required` or `--optional`, as
 * marked. Unmarked, an input beside options is extra (the pick answers the
 * question) and may stay empty; one on a question with no options has to be
 * filled. Older cards read the same way.
 */
export function fieldOptional(q: ChoiceQuestion, f: ChoiceField): boolean {
  if (f.required) return false;
  return !!f.optional || (q.options || []).length > 0;
}

export function missingOf(
  q: ChoiceQuestion,
  picks: string[] = [],
  values: string[] = [],
  other = "",
  files = 0,
): Need[] {
  const need: Need[] = [];
  // Words in the free box answer for themselves, as the typed-answer row does.
  const words = other.trim() || (values[freeField(q)] || "").trim();
  if ((q.options || []).length && !q.optional && !picks.length && !words && !files) need.push("pick");
  (q.fields || []).forEach((f, fi) => {
    if (!fieldOptional(q, f) && !(values[fi] || "").trim()) need.push(fi);
  });
  return need;
}

/**
 * Whether the card has both answers it needs and answers that may stay empty.
 * Only then are the needed ones marked; the optional ones always say so.
 */
export function marksRequired(questions: ChoiceQuestion[]): boolean {
  const optional = questions.flatMap((q) => [
    ...((q.options || []).length ? [!!q.optional] : []),
    ...(q.fields || []).map((f) => fieldOptional(q, f)),
  ]);
  return optional.includes(true) && optional.includes(false);
}

/** One question's answer as one line, for the summary card. Secrets stay hidden. */
export function answerSummary(
  q: ChoiceQuestion,
  picks: string[] = [],
  values: string[] = [],
  other = "",
): string {
  const parts = (q.options || [])
    .filter((o) => picks.includes(o.id))
    .map((o) => (o.label || "").trim() || o.id);
  if (other.trim()) parts.push(other.trim());
  (q.fields || []).forEach((f, fi) => {
    const v = (values[fi] || "").trim();
    if (!v) return;
    parts.push(`${f.label}: ${f.secret ? "••••••" : v}`);
  });
  return parts.join(", ");
}

/** What a card holds while it waits: every pick, field and typed answer, and the question in front. */
export type ChoiceDraft = {
  picks: string[][];
  values: string[][];
  others: string[];
  /** On a single pick, a typed answer kept while an option is chosen instead:
   * it stays in its row, and is not sent. */
  othersOff?: boolean[];
  /** Files attached to each question's answer. */
  files?: { id: string; name: string; path: string; image?: boolean; preview?: string; size?: number }[][];
  step: number;
};

/** The card as the bot sent it, before the user touched anything. */
export function blankDraft(questions: ChoiceQuestion[]): ChoiceDraft {
  return {
    picks: questions.map((q) => q.selected || []),
    values: questions.map((q) => (q.fields || []).map((f) => f.value || "")),
    others: questions.map((q) => q.other || ""),
    othersOff: questions.map(() => false),
    files: questions.map(() => []),
    step: 0,
  };
}

/** Whether the answers differ from the blank card. The step alone is not an answer. */
export function draftTouched(questions: ChoiceQuestion[], draft: ChoiceDraft): boolean {
  const blank = blankDraft(questions);
  const same = (a: string[] = [], b: string[] = []) =>
    a.length === b.length && a.every((v, i) => v === b[i]);
  return questions.some(
    (_, i) =>
      !same(draft.picks[i], blank.picks[i]) ||
      !same(draft.values[i], blank.values[i]) ||
      (draft.others[i] || "") !== blank.others[i] ||
      (draft.files?.[i] || []).length > 0,
  );
}

// Leaving the chat unmounts the card, so its draft waits here by card id.
// Memory only: a field can be a secret, and nothing typed should reach disk.
const drafts = new Map<string, ChoiceDraft>();

export function readChoiceDraft(id: string): ChoiceDraft | undefined {
  return drafts.get(id);
}

export function keepChoiceDraft(id: string, questions: ChoiceQuestion[], draft: ChoiceDraft) {
  if (draft.step === 0 && !draftTouched(questions, draft)) drafts.delete(id);
  else drafts.set(id, draft);
}

export function dropChoiceDraft(id: string) {
  drafts.delete(id);
}

/**
 * A question whose options give rows to compare by (`--field`), two or more
 * of them: the row keys in the order first seen, and each option's value per
 * key ("" where it has none). Null when the options are a plain list.
 */
export function compareRows(q: ChoiceQuestion): { keys: string[]; cell: (optionId: string, key: string) => string } | null {
  const options = q.options || [];
  if (options.filter((o) => (o.fields || []).length).length < 2) return null;
  if (options.some((o) => !!o.image)) return null;
  const keys: string[] = [];
  for (const o of options) for (const f of o.fields || []) if (!keys.includes(f.key)) keys.push(f.key);
  const cell = (optionId: string, key: string) =>
    (options.find((o) => o.id === optionId)?.fields || []).find((f) => f.key === key)?.value ?? "";
  return { keys, cell };
}

/** Two options are one click each, so "select all" only shows from three up. */
export function offersSelectAll(q: ChoiceQuestion): boolean {
  return !!q.multi && (q.options || []).length > 2;
}

/** Options select-all covers. One marked exclusive stands alone, so it is
 * left out. When every option stands alone, they are all covered. */
function selectable(options: ChoiceOption[]): ChoiceOption[] {
  const rest = options.filter((o) => !o.exclusive);
  return rest.length ? rest : options;
}

/** Whether every option select-all covers is picked. */
export function allPicked(options: ChoiceOption[], row: string[] = []): boolean {
  const set = selectable(options);
  return set.length > 0 && set.every((o) => row.includes(o.id));
}

/**
 * The picks after "select all": every option select-all covers, in their
 * order, or none once those are already on. An option marked exclusive stays
 * out. A typed "other" answer is not an option, so it stays.
 */
export function toggleAll(options: ChoiceOption[], row: string[] = []): string[] {
  const set = selectable(options);
  return allPicked(set, row) ? [] : set.map((o) => o.id);
}

/** The picks after tapping `id`. An exclusive option is kept alone. */
export function toggleOption(options: ChoiceOption[], row: string[], id: string, multi: boolean): string[] {
  if (!multi) return [id];
  const hit = options.find((o) => o.id === id);
  if (hit?.exclusive) return row.length === 1 && row[0] === id ? [] : [id];
  const alone = new Set(options.filter((o) => o.exclusive).map((o) => o.id));
  const rest = row.filter((x) => !alone.has(x));
  return rest.includes(id) ? rest.filter((x) => x !== id) : [...rest, id];
}

/**
 * The card a late answer's line is about, as its line names it: the first
 * question (the line reads "question → answer", one per question), cut short.
 * A card answered while `crew ask` still waited has no such line: the card
 * says it.
 */
export function answerLineTitle(text: string, max = 40): string {
  const first = (text.split("\n")[0] ?? "").split(" → ")[0].trim();
  return first.length > max ? `${first.slice(0, max - 1)}…` : first;
}