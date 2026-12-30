// At any indent, for a fence inside a nested list item. A ``` line with
// another backtick on it is inline code, not a fence.
const FENCE_OPEN = /^[ \t]*(`{3,}(?!.*`)|~{3,})/;
const FENCE_CLOSE = /^[ \t]*(`{3,}|~{3,})\s*$/;

/** A balloon of nothing but link definitions draws nothing; its links resolve without it. */
const LINK_DEF = /^ {0,3}\[(?!\^)[^\]]+\]:[ \t]*\S/;

/** A rule alone would be an empty balloon; the gap between balloons already divides them. */
const RULE = /^ {0,3}([-*_])(?:[ \t]*\1){2,}[ \t]*$/;

/** A one-line heading stays with the paragraph under it. */
function isLabelLine(line: string): boolean {
  const t = line.trim();
  if (/^#{1,6}\s+\S/.test(t)) return true;
  if (/^\*\*[^*\n]+\*\*$/.test(t) || /^__[^_\n]+__$/.test(t)) return true;
  // "Format:" is a label. "Severity: bug" and "http://x" are not.
  return /^[^:\n]+:$/.test(t);
}

function isLabelBlock(lines: string[]): boolean {
  const kept = lines.map((line) => line.trim()).filter(Boolean);
  return kept.length > 0 && kept.every(isLabelLine);
}

/** Split one assistant turn into chat balloons, one per paragraph. */
export function splitBubbles(text: string): string[] {
  const parts: string[] = [];
  let lines: string[] = [];
  let fence = "";
  let gap = false;

  const flush = () => {
    const piece = lines.join("\n").trim();
    if (piece && !RULE.test(piece) && !piece.split("\n").every((l) => LINK_DEF.test(l))) {
      parts.push(piece);
    }
    lines = [];
  };

  for (const line of text.split("\n")) {
    if (fence) {
      // Only a bare run of the same mark at least as long as the opener
      // closes it, so a ```` block can show a ``` one.
      const close = FENCE_CLOSE.exec(line);
      if (close && close[1][0] === fence[0] && close[1].length >= fence.length) fence = "";
    } else if (!line.trim()) {
      gap = true;
    } else {
      const open = FENCE_OPEN.exec(line);
      // A fenced block is the answer to the line above it, so they share a balloon.
      // A heading does too: it is the name of the paragraph under it.
      if (gap && !open && !isLabelBlock(lines)) flush();
      gap = false;
      if (open) fence = open[1];
    }
    lines.push(line);
  }
  flush();
  // A message of nothing else still gets its balloon, to copy or reply to.
  return parts.length || !text.trim() ? parts : [text.trim()];
}

const IMAGE_LINE = /^!\[[^\]]*\]\((?:<[^>\n]+>|[^)\s]+)(?:\s+"[^"]*")?\)\s*$/;
const AV_LINE = /^\[[^\]]*\]\((?:<[^>\n]+>|[^)\s]+)\s+"(?:video|audio)"\)\s*$/;

/** A block the thread draws outside a balloon: pictures, video, and audio. */
export function isMediaBlock(text: string): boolean {
  const lines = text
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);
  return lines.length > 0 && lines.every((line) => IMAGE_LINE.test(line) || AV_LINE.test(line));
}

/** Neighbouring balloons of one kind. `at` counts within that kind, from the first one in the run. */
export type BubbleRun = { media: boolean; at: number; parts: string[] };

/** A bot reply's blocks in the order written: words, pictures, words. */
export function bubbleRuns(blocks: string[]): BubbleRun[] {
  const runs: BubbleRun[] = [];
  let media = 0;
  let words = 0;
  for (const block of blocks) {
    const isMedia = isMediaBlock(block);
    const at = isMedia ? media++ : words++;
    const last = runs[runs.length - 1];
    if (last && last.media === isMedia) last.parts.push(block);
    else runs.push({ media: isMedia, at, parts: [block] });
  }
  return runs;
}
