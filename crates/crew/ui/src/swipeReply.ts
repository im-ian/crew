import { TYPE_TO_QUOTE_BLOCK } from "./typeToQuote";

/**
 * Swiping a balloon sideways: right answers it, left bookmarks it or takes
 * the bookmark off. The phone's finger (mobile.ts) and
 * a PC trackpad (wheelSwipe.ts) read the gesture their own way; what counts
 * as sideways, how far the balloon goes and how it looks are here.
 */

/** How far a balloon is pulled sideways before letting go does anything. */
export const REPLY_PX = 60;
/** The furthest a balloon goes, however far the pull does. */
export const SWIPE_MAX = 96;
/** Room between the arrow and the balloon it trails. */
const ARROW_GAP = 6;
const ARROW_PX = 30;

/**
 * What a move of `dx, dy` from where it started is doing. A swipe is clearly
 * sideways, either way; anything else is the page's scroll. Undecided until
 * it has moved.
 */
export function swipeIntent(dx: number, dy: number): "undecided" | "swipe" | "scroll" {
  const ax = Math.abs(dx);
  const ay = Math.abs(dy);
  if (ax < 10 && ay < 10) return "undecided";
  return ax > ay * 1.5 ? "swipe" : "scroll";
}

/** Where the balloon sits, signed the way it is pulled: with the pull up to REPLY_PX, then dragging behind it. */
export function swipeOffset(dx: number): number {
  const d = Math.abs(dx);
  const o = d <= REPLY_PX ? d : REPLY_PX + (d - REPLY_PX) * 0.35;
  return Math.sign(dx) * Math.min(o, SWIPE_MAX);
}

/** Letting go of a pull this far acts on the balloon. */
export function swipeArmed(dx: number): boolean {
  return Math.abs(dx) >= REPLY_PX;
}

export type SwipeRow = {
  row: HTMLElement;
  bubble: HTMLElement;
  reply: HTMLElement;
  /** Null where a balloon takes no bookmark: it does not go left then. */
  bookmark: HTMLElement | null;
};

/** A balloon row that can be answered: it carries its own reply button. */
export function replyRow(el: EventTarget | null): SwipeRow | null {
  if (!(el instanceof Element)) return null;
  const row = el.closest<HTMLElement>(".bubble-row");
  if (!row) return null;
  const reply = row.querySelector<HTMLElement>(":scope > .msg-actions .reply-btn");
  const bubble = row.querySelector<HTMLElement>(":scope > .bubble, :scope > .dots-clip, :scope > .msg-media");
  const bookmark = row.querySelector<HTMLElement>(":scope > .msg-actions .bookmark-btn");
  return reply && bubble ? { row, bubble, reply, bookmark } : null;
}

/** These take a sideways move for themselves whether or not they scroll. */
const OWN_SIDEWAYS = ".choice-stack, .md-gallery, [data-no-rail-swipe], input, textarea, [contenteditable='true']";

/**
 * Whether a sideways move on `el` belongs to something else: a table, code,
 * a formula or chips that scroll sideways, a card stack, a picture grid. A box
 * that can scroll keeps the whole gesture, at its end too.
 */
export function keepsSideways(el: Element): boolean {
  const own = el.closest(OWN_SIDEWAYS);
  // A chat's picture group has its buttons and does not scroll: it is swiped as a balloon.
  if (own && !(own.matches(".md-gallery") && own.closest(".media-row"))) return true;
  for (let n: Element | null = el; n; n = n.parentElement) {
    if (n.scrollWidth <= n.clientWidth + 1) continue;
    const x = getComputedStyle(n).overflowX;
    if (x === "auto" || x === "scroll") return true;
  }
  return false;
}

/** A dialog, menu or picture over the chat, or a message being edited. */
const COVERED = `${TYPE_TO_QUOTE_BLOCK}, [role='alertdialog'], .reply-bar.is-editing`;

/** Nothing swipes now: a layer is open, or text is selected. */
export function swipeBlocked(doc: Document): boolean {
  return !!doc.getSelection()?.toString() || !!doc.querySelector(COVERED);
}

/** What letting go does: the arrow's drawing. */
const SVG = {
  reply:
    '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 17 4 12 9 7"/><path d="M20 18v-2a4 4 0 0 0-4-4H4"/></svg>',
  // Both bookmark drawings are filled or hollow by the stylesheet, as the
  // pull gets far enough; taking one off shows its cross then.
  add:
    '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m19 21-7-4-7 4V5a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2v16z"/></svg>',
  remove:
    '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m19 21-7-4-7 4V5a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2v16z"/><path class="x" d="m14.5 7.5-5 5"/><path class="x" d="m9.5 7.5 5 5"/></svg>',
};

export type Pull = {
  /** The row it pulls is still the one on screen. */
  alive: () => boolean;
  /** Show the balloon pulled `dx`. */
  move: (dx: number) => void;
  /** Spring back; with `fire`, a pull far enough acts. Once. */
  settle: (fire: boolean) => void;
};

/** What a row's last pull still has to tidy, dropped when a new one takes it. */
const tidying = new WeakMap<HTMLElement, number>();

/** How far the balloon can go each way: to the chat's edges, or to the bot's face beside it. */
function room(row: HTMLElement, bubble: HTMLElement): { left: number; right: number } {
  const clip = (row.closest(".thread") ?? row.ownerDocument.documentElement).getBoundingClientRect();
  if (!clip.width) return { left: SWIPE_MAX, right: SWIPE_MAX };
  const b = bubble.getBoundingClientRect();
  const face = row.closest(".row")?.querySelector(":scope > .avatar")?.getBoundingClientRect();
  // A face above or below this balloon is not in its way.
  const edge = face && face.width && face.bottom > b.top && face.top < b.bottom ? face.right : clip.left;
  return { left: Math.max(0, b.left - edge - 1), right: Math.max(0, clip.right - b.right - 1) };
}

/** The `left` an arrow can have in `row` and still be wholly inside the chat. */
function arrowReach(row: HTMLElement): { min: number; max: number } {
  const clip = (row.closest(".thread") ?? row.ownerDocument.documentElement).getBoundingClientRect();
  if (!clip.width) return { min: -Infinity, max: Infinity };
  const from = row.getBoundingClientRect().left;
  // Two pixels for the armed arrow, which is drawn a little larger.
  return { min: clip.left - from + 2, max: clip.right - from - ARROW_PX - 2 };
}

/**
 * Start pulling a balloon: it follows, an icon for what that side does shows
 * where it left and fills once the pull is far enough. `inside` (a PC) keeps the balloon within
 * the chat's edges and off the bot's face. Without it (a finger) the balloon
 * goes the whole way, past the screen's edge as in a messenger, and the arrow
 * stays on screen. `.thread` clips sideways, so the chat does not scroll.
 */
export function startPull({ row, bubble, reply, bookmark }: SwipeRow, inside: boolean): Pull {
  const doc = row.ownerDocument;
  window.clearTimeout(tidying.get(row));
  row.querySelectorAll(":scope > .swipe-reply").forEach((old) => old.remove());
  // The marks on the balloon's corners go where it goes.
  const riders = [bubble, ...row.querySelectorAll<HTMLElement>(":scope > .bookmark-mark, :scope > .rate-mark")];
  const slide = (transition: string, transform: string) =>
    riders.forEach((el) => Object.assign(el.style, { transition, transform }));
  slide("none", "");
  const limit = inside ? room(row, bubble) : { left: SWIPE_MAX, right: SWIPE_MAX };
  const reach = inside ? null : arrowReach(row);
  const icon = doc.createElement("span");
  icon.className = "swipe-reply";
  row.appendChild(icon);
  row.classList.add("is-swiping");
  let armed = false;
  let done = false;
  // Which way it is pulled now: letting go does that one thing.
  let act: keyof typeof SVG | null = null;
  const alive = () => bubble.isConnected && bubble.parentElement === row;
  const settle = (fire: boolean) => {
    if (done) return;
    done = true;
    watch.disconnect();
    const still = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    slide(still ? "none" : "transform 0.32s cubic-bezier(0.2, 1.4, 0.4, 1)", "");
    const press = act === "reply" ? reply : bookmark;
    const acts = fire && armed && alive() && !!press?.isConnected;
    if (acts && act === "add") {
      // The circle shows the save itself. It goes home with the balloon's end,
      // no further than the chat's edge; at once where motion is reduced.
      const home = bubble.offsetLeft + bubble.offsetWidth + ARROW_GAP;
      icon.classList.add("is-saved");
      icon.style.translate = `${Math.min(home, arrowReach(row).max) - (parseFloat(icon.style.left) || 0)}px 0`;
      press!.dataset.swiped = "";
    } else icon.style.opacity = "0";
    row.classList.remove("is-swiping");
    tidying.set(
      row,
      window.setTimeout(() => {
        icon.remove();
        riders.forEach((el) => (el.style.transition = ""));
      }, 340),
    );
    if (acts) press!.click();
  };
  // A reply still being written can swap its balloon out from under the pull.
  const watch = new MutationObserver(() => {
    if (!alive()) settle(false);
  });
  watch.observe(row, { childList: true });
  return {
    alive,
    settle,
    move(dx) {
      if (done) return;
      if (!alive()) return settle(false);
      const left = dx < 0;
      if (left && !bookmark) dx = 0;
      const next = !left ? "reply" : bookmark?.dataset.on === "true" ? "remove" : "add";
      if (next !== act) {
        act = next;
        icon.innerHTML = SVG[next];
        icon.dataset.act = next;
        armed = false;
        icon.classList.remove("is-armed");
      }
      const free = swipeOffset(dx);
      const off = Math.max(-limit.left, Math.min(limit.right, free));
      slide("none", off ? `translateX(${off}px)` : "");
      // The arrow trails the edge the balloon left behind.
      const x = dx > 0 ? bubble.offsetLeft + off - ARROW_GAP - ARROW_PX : bubble.offsetLeft + bubble.offsetWidth + off + ARROW_GAP;
      icon.style.left = `${reach ? Math.max(reach.min, Math.min(reach.max, x)) : x}px`;
      icon.style.opacity = String(Math.min(1, Math.abs(dx) / REPLY_PX));
      const now = swipeArmed(dx);
      if (now !== armed) {
        armed = now;
        icon.classList.toggle("is-armed", armed);
        if (armed) navigator.vibrate?.(8);
      }
    },
  };
}
