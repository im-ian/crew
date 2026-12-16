import { createContext, useContext } from "react";
import { useEnterBreaksLine } from "./composerEnter";

/**
 * The waiting card answer an Enter in the empty message box sends now (see
 * `enterOnWaiting`), by its line's id. Null when there is none.
 */
export const AnswerEnterContext = createContext<string | null>(null);

/**
 * Whether the card drawn from this answer line should say that Enter sends it
 * now. A phone's return breaks the line instead, so it says nothing there.
 */
export function useAnswerEnter(answerRow: string | null | undefined): boolean {
  const target = useContext(AnswerEnterContext);
  const phone = useEnterBreaksLine();
  return !phone && !!answerRow && answerRow === target;
}
