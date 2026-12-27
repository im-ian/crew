/** The skill a crew note says a bot saved or changed with `crew skill`. A
 * removed one has nothing to open. */
export function skillNoteName(text: string): string | null {
  const line = text.trim();
  const ko = line.match(/^스킬 \/(.+?)(?:을|를|을\(를\)) (?:저장했|고쳤)어요\.$/);
  if (ko?.[1]) return ko[1];
  const en = line.match(/^(?:Saved|Changed) the skill \/(.+)\.$/);
  return en?.[1] ?? null;
}
