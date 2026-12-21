export type FaceLine = {
  id: string;
  role: string;
  from: string;
  queued?: boolean;
  peer?: string | null;
  kind?: string | null;
};

/**
 * A 1:1 room shows the bot once, on its latest line.
 * While it is working, that spot is the typing row under the lines so far.
 */
export function threadFaceId(
  messages: readonly FaceLine[],
  agentId: string | null,
  typingId: string | null,
): string | null {
  if (!agentId) return null;
  if (typingId) return typingId;
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i];
    if (m.queued || m.peer || m.kind) continue;
    if (m.role === "assistant" && m.from === agentId) return m.id;
  }
  return null;
}

/**
 * Lines that follow another line from the same bot. On a phone a bot's
 * name line shows once for its run of lines, not on every one of them.
 * A null is a row that is not a line (a tool run, a side-chat note): it
 * ends the run.
 */
export function sameSpeakerIds(
  lines: readonly ({ id: string; from: string } | null)[],
): Set<string> {
  const ids = new Set<string>();
  let prev: string | null = null;
  for (const m of lines) {
    if (m && m.from === prev) ids.add(m.id);
    prev = m ? m.from : null;
  }
  return ids;
}
