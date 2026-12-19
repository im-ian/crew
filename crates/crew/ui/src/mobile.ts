import { useSyncExternalStore } from "react";

/**
 * A phone layout: one column, the rail a drawer, side panels and dialogs as
 * full-width sheets. A narrow window, or a short touch screen such as a
 * phone on its side, whatever its width. The same query as the phone
 * `@media` block in styles.css, so script and style switch together.
 */
export const MOBILE_QUERY = "(max-width: 640px), (hover: none) and (max-height: 500px)";

function query(): MediaQueryList | null {
  return typeof window !== "undefined" && typeof window.matchMedia === "function"
    ? window.matchMedia(MOBILE_QUERY)
    : null;
}

export function isMobile(): boolean {
  return !!query()?.matches;
}

function subscribe(cb: () => void): () => void {
  const q = query();
  q?.addEventListener("change", cb);
  return () => q?.removeEventListener("change", cb);
}

export function useMobile(): boolean {
  return useSyncExternalStore(subscribe, isMobile, () => false);
}

/** A screen worked by finger: no hover, so no mouse to drag with and no keyboard shortcuts at hand. */
export const TOUCH_QUERY = "(hover: none)";

function touchQuery(): MediaQueryList | null {
  return typeof window !== "undefined" && typeof window.matchMedia === "function"
    ? window.matchMedia(TOUCH_QUERY)
    : null;
}

export function isTouch(): boolean {
  return !!touchQuery()?.matches;
}

export function useTouch(): boolean {
  return useSyncExternalStore(
    (cb) => {
      const q = touchQuery();
      q?.addEventListener("change", cb);
      return () => q?.removeEventListener("change", cb);
    },
    isTouch,
    () => false,
  );
}

/** How much of the screen a keyboard takes before it counts as up. */
export const KEYBOARD_PX = 120;

/**
 * Whether the on-screen keyboard is up: something takes text, and the
 * visible height is well short of the tallest seen at this width (the
 * screen without a keyboard).
 */
export function keyboardOpen(height: number, tallest: number, typing: boolean): boolean {
  return typing && tallest - height > KEYBOARD_PX;
}

function takesText(el: Element | null): boolean {
  if (!el) return false;
  if (el instanceof HTMLTextAreaElement) return true;
  if (el instanceof HTMLInputElement) return !["button", "checkbox", "radio", "range", "submit", "file", "color"].includes(el.type);
  return el instanceof HTMLElement && el.isContentEditable;
}

/**
 * How long after a keyboard goes iOS may still be moving the view back. It
 * can put the visual viewport's offset back to 0 with no `scroll` event, so
 * the values are read again over that time rather than only on events.
 */
export const SETTLE_MS = [0, 120, 360, 720];

/**
 * Back from another app, iOS can take longer to put the view right, so the
 * values are read again for longer.
 */
export const RESUME_MS = [...SETTLE_MS, 1200, 2000];

/**
 * No keyboard leaves less than this share of the screen showing, in portrait
 * or on its side. iOS 26 can report the visual viewport far shorter than that
 * while the keyboard is up (WebKit 265578, 300523); the app was then a sliver
 * under the header with the composer cut off.
 */
export const KEYBOARD_MIN_RATIO = 0.3;
/** What a reading below that is replaced with: about the top half of the screen. */
export const KEYBOARD_FALLBACK = 0.45;

/** A visible height no real keyboard leaves, given the tallest screen seen. */
export function implausiblyShort(viewport: number, tallest: number): boolean {
  return tallest > 0 && viewport < tallest * KEYBOARD_MIN_RATIO;
}

/**
 * How tall a home-screen app is: the whole screen, held the way the app's
 * width says (it is as wide as the screen's long side on its side, the short
 * side upright). No browser bar shows there, and index.html draws under the
 * status bar. iOS can still report the window and the visual viewport short
 * of that after coming back from another app, most of all on its side
 * (WebKit 301108, 301994): the app then stopped above a band of the page's
 * background. 0 when the width is neither, as in a split screen.
 */
export function standaloneHeight(width: number, screenW: number, screenH: number): number {
  if (!(width > 0 && screenW > 0 && screenH > 0)) return 0;
  const long = Math.max(screenW, screenH);
  const short = Math.min(screenW, screenH);
  if (Math.abs(width - long) <= 2) return short;
  if (Math.abs(width - short) <= 2) return long;
  return 0;
}

/**
 * The height the phone layout fills. While the keyboard is up it is what the
 * visual viewport leaves showing. Otherwise it is the largest of the visual
 * viewport, the window, and the tallest screen already seen at this width.
 * Coming back to the tab, or closing the keyboard, can leave both live
 * numbers stuck at the old keyboard height while the field is still focused
 * (WebKit 218983, 237961). The remembered screen is then the floor, so the
 * app does not stop short of the bottom.
 */
export function appHeight(
  viewport: number,
  windowHeight: number,
  keyboard: boolean,
  remembered = 0,
): number {
  if (keyboard) return implausiblyShort(viewport, remembered) ? Math.round(remembered * KEYBOARD_FALLBACK) : viewport;
  const floor = Math.max(windowHeight > 0 ? windowHeight : 0, remembered > 0 ? remembered : 0);
  if (!(floor > 0)) return viewport;
  return Math.max(viewport, floor);
}

/**
 * Keeps `--vvh` and `--vv-top` on the root in step with the visual viewport,
 * so the phone layout sizes itself to what the keyboard leaves showing, and
 * marks the root `kb-open` while the keyboard is up: the home indicator is
 * under the keyboard then, so nothing has to keep clear of it.
 *
 * When the keyboard goes, or the phone unfolds or turns, the page is put
 * back at the top: iOS can leave the layout scrolled or the old offset in
 * place, and correct it only after the resize with no further event. The
 * app then stayed pushed down, so a tap landed off the control it showed.
 * A page pinched in pans on its own, so it is not followed.
 *
 * A tab switch is the same kind of silence. The keyboard is dismissed, but
 * the field can keep focus, and for a while after the page is shown again
 * both the visual viewport and the window still report the keyboard height.
 * The follow-up reads used to return without looking whenever a field was
 * focused, so that short height stayed and the app sat above an empty band.
 */
export function watchViewport(
  root: HTMLElement = document.documentElement,
  standalone: boolean = root.classList.contains?.("is-standalone") ?? false,
): () => void {
  const vv = window.visualViewport;
  if (!vv) return () => {};
  let width = 0;
  let tallest = 0;
  let wasOpen = false;
  let widthChanged = false;
  // True only after the view has shrunk below the screen while a field is
  // taking text. A focused field by itself is not a keyboard: returning to
  // the tab leaves the focus and a stale short viewport behind.
  let keyboardLive = false;
  let seenHeight = 0;
  // The window was blurred or hidden. A later focus is a return, not a tap.
  let away = false;
  // A return or a keyboard closing wants the page scrolled back up. An
  // address-bar resize must not steal that, and must not scroll on its own.
  let wantScroll = false;
  let lowSample = false;
  let timers: number[] = [];
  const read = () => {
    const zoomed = Math.abs((vv.scale || 1) - 1) > 0.01;
    const top = zoomed ? 0 : Math.max(0, Math.round(vv.offsetTop));
    const typing = takesText(document.activeElement);
    // Turning or unfolding makes a new screen, with a new tallest. The first
    // measurement only records the width: iOS has not left an old offset yet.
    const nextWidth = Math.round(vv.width);
    if (nextWidth !== width) {
      if (width !== 0) widthChanged = true;
      width = nextWidth;
      tallest = 0;
      keyboardLive = false;
    }
    const heightChanged = seenHeight !== 0 && Math.abs(vv.height - seenHeight) > 1;
    seenHeight = vv.height;
    if (!keyboardLive) tallest = Math.max(tallest, vv.height, window.innerHeight || 0);
    const short = tallest > 0 && tallest - vv.height > KEYBOARD_PX;
    // Grown back to the screen: the keyboard is gone. A shrink while hidden
    // is the browser putting the tab away, not a keyboard.
    if (keyboardLive && !short) keyboardLive = false;
    if (heightChanged && document.visibilityState !== "hidden" && typing && short) keyboardLive = true;
    // Still follow the view while it closes, after the field has let go.
    // A tab return clears this first, so a stuck short view is not a keyboard.
    const open = keyboardLive && short;
    // A reading no keyboard explains is replaced (appHeight) and read again:
    // iOS corrects it later without an event.
    // A home-screen app fills the screen whatever iOS reports. Not folded
    // into the tallest: a keyboard is still told by the live numbers.
    const screenH = standalone ? standaloneHeight(nextWidth, window.screen?.width ?? 0, window.screen?.height ?? 0) : 0;
    const floor = Math.max(tallest, screenH);
    lowSample = open && implausiblyShort(vv.height, floor);
    root.style.setProperty(
      "--vvh",
      `${Math.round(appHeight(vv.height, window.innerHeight, open, floor))}px`,
    );
    root.style.setProperty("--vv-top", `${top}px`);
    root.classList.toggle("kb-open", open);
    return open;
  };
  // Read again while the browser settles. The height is read even if a field
  // is still focused; only the scroll-to-top waits for the field to let go.
  const settle = (times: readonly number[] = SETTLE_MS, scroll = true) => {
    if (scroll) wantScroll = true;
    for (const t of timers) window.clearTimeout(t);
    const last = times[times.length - 1];
    timers = times.map((ms) =>
      window.setTimeout(() => {
        const typing = takesText(document.activeElement);
        if (wantScroll && !typing && window.scrollY !== 0) window.scrollTo(0, 0);
        // The view never grew back after the keyboard: it is stuck, not closing.
        if (ms === last && !typing) keyboardLive = false;
        wasOpen = read();
        if (ms === last) wantScroll = false;
      }, ms),
    );
  };
  const apply = () => {
    const open = read();
    // A new width (unfold, turn) keeps the old offset until iOS lets it go.
    // Read again for as long as coming back from another app.
    const unfold = widthChanged;
    widthChanged = false;
    if (unfold) settle(RESUME_MS);
    else if (wasOpen && !open) settle();
    wasOpen = open;
    if (lowSample && !unfold) settle(SETTLE_MS, false);
    return unfold;
  };
  const onFocusIn = () => apply();
  const onFocusOut = () => {
    // Leave the keyboard marked while the view closes, so the height follows
    // it down. The settle's last read drops the mark if the view never grows.
    // A width change already scheduled the longer reread. Don't replace it
    // with the shorter one used when a keyboard goes.
    if (!apply()) settle();
  };
  // Back from another tab, the background, or the page cache. The numbers
  // we wake up with are the old ones: don't treat that sample as a keyboard,
  // then keep reading, because the correction often comes with no event.
  const onShown = () => {
    if (document.visibilityState === "hidden") {
      away = true;
      keyboardLive = false;
      return;
    }
    away = false;
    keyboardLive = false;
    seenHeight = vv.height;
    apply();
    settle(RESUME_MS);
  };
  const onFocus = () => {
    if (document.visibilityState === "hidden" || !away) return;
    onShown();
  };
  const onLeave = () => {
    away = true;
  };
  // The address bar hides and shows without a visual-viewport event on some
  // phones. Read again for a while; don't scroll the chat for it.
  const onWindowResize = () => {
    apply();
    if (wantScroll || keyboardLive) return;
    settle(RESUME_MS, false);
  };
  apply();
  vv.addEventListener("resize", apply);
  vv.addEventListener("scroll", apply);
  window.addEventListener("scroll", apply);
  window.addEventListener("resize", onWindowResize);
  window.addEventListener("focus", onFocus);
  window.addEventListener("blur", onLeave);
  window.addEventListener("pagehide", onLeave);
  document.addEventListener("focusin", onFocusIn);
  document.addEventListener("focusout", onFocusOut);
  document.addEventListener("visibilitychange", onShown);
  window.addEventListener("pageshow", onShown);
  return () => {
    for (const t of timers) window.clearTimeout(t);
    vv.removeEventListener("resize", apply);
    vv.removeEventListener("scroll", apply);
    window.removeEventListener("scroll", apply);
    window.removeEventListener("resize", onWindowResize);
    window.removeEventListener("focus", onFocus);
    window.removeEventListener("blur", onLeave);
    window.removeEventListener("pagehide", onLeave);
    document.removeEventListener("focusin", onFocusIn);
    document.removeEventListener("focusout", onFocusOut);
    document.removeEventListener("visibilitychange", onShown);
    window.removeEventListener("pageshow", onShown);
    root.style.removeProperty("--vvh");
    root.style.removeProperty("--vv-top");
    root.classList.remove("kb-open");
  };
}

/** From this far in from the left edge, a swipe right opens the rail. */
export const EDGE_PX = 24;
/** A finger that moves this far has picked a direction: sideways or a scroll. */
export const AXIS_PX = 8;
/** A release faster than this (px per ms) goes the way it was moving, however far it got. */
export const FLING_PX_MS = 0.35;

/** Which way a moved finger is going, once it is past `AXIS_PX`. */
export function dragAxis(dx: number, dy: number): "x" | "y" | null {
  if (Math.hypot(dx, dy) < AXIS_PX) return null;
  return Math.abs(dx) > Math.abs(dy) ? "x" : "y";
}

/**
 * How open the rail is while a finger drags it, 0 shut to 1 open. `open`
 * starts shut at the left edge, `close` starts open on the rail.
 */
export function railDragOpen(kind: "open" | "close", dx: number, width: number): number {
  const p = (kind === "open" ? 0 : 1) + dx / Math.max(1, width);
  return Math.min(1, Math.max(0, p));
}

/**
 * Where the rail goes when the finger lets go: a quick flick goes its way;
 * otherwise it stays open when it was past half.
 */
export function railSettle(open: number, velocity: number): boolean {
  if (velocity >= FLING_PX_MS) return true;
  if (velocity <= -FLING_PX_MS) return false;
  return open >= 0.5;
}

/**
 * Where a rail swipe may not start: the panels and sheets over the chat, and
 * anything that marks itself `data-no-rail-swipe` (its own sideways gesture).
 */
export const RAIL_SWIPE_SKIP = ".peek-room, [data-no-rail-swipe], input[type='range']";

/**
 * Whether a sideways drag that starts on `el` belongs to something that
 * scrolls sideways: a code block, a table, the chips, the settings tabs. It
 * does while that box can still scroll the way the finger goes (`dir` 1 is
 * right, -1 left); at its end the drag moves the rail.
 */
export function canScrollToward(el: Element | null, dir: 1 | -1, stop: Element | null): boolean {
  for (let n = el; n && n !== stop; n = n.parentElement) {
    if (!(n instanceof HTMLElement) || n.scrollWidth <= n.clientWidth + 1) continue;
    const x = getComputedStyle(n).overflowX;
    if (x !== "auto" && x !== "scroll") continue;
    // A drag right shows what is to the left, and the other way round.
    if (dir === 1 ? n.scrollLeft > 0 : n.scrollLeft + n.clientWidth < n.scrollWidth - 1) return true;
  }
  return false;
}

type RailDrag = {
  /** The page's `.app`; its rail is `> aside`, its shade `> .rail-scrim`. */
  app: () => HTMLElement | null;
  isOpen: () => boolean;
  setOpen: (open: boolean) => void;
  /** Something sits over the chat (a dialog, a sheet, a picture): no swipe. */
  covered?: () => boolean;
};

/**
 * The phone's rail follows a finger: a drag right from the left edge pulls
 * it out, a drag left on the open rail or its shade pushes it back. Letting
 * go past half, or with a flick, finishes the move; otherwise it slides back.
 * A drag that goes up or down first is a scroll and is left alone.
 */
export function installRailDrag({ app, isOpen, setOpen, covered }: RailDrag, doc: Document = document): () => void {
  let d: {
    kind: "open" | "close";
    x: number;
    y: number;
    axis: "x" | "y" | null;
    width: number;
    open: number;
    last: { x: number; t: number };
    prev: { x: number; t: number };
  } | null = null;
  const parts = () => {
    const root = app();
    return {
      root,
      rail: root?.querySelector<HTMLElement>(":scope > aside") ?? null,
      scrim: root?.querySelector<HTMLElement>(":scope > .rail-scrim") ?? null,
    };
  };
  const paint = (open: number) => {
    const { root, rail, scrim } = parts();
    if (!root || !rail) return;
    root.classList.add("rail-dragging");
    rail.style.transform = `translateX(${(open - 1) * 102}%)`;
    if (scrim) scrim.style.opacity = String(open);
  };
  const release = (open: boolean | null) => {
    const { root, rail, scrim } = parts();
    if (root && open !== null) root.classList.toggle("rail-open", open);
    rail?.style.removeProperty("transform");
    scrim?.style.removeProperty("opacity");
    root?.classList.remove("rail-dragging");
  };
  const onStart = (e: TouchEvent) => {
    // A second finger lands mid-drag: the drag is over, and the rail goes back
    // to where it was instead of staying half out under the inline styles.
    if (d?.axis === "x") release(null);
    d = null;
    const t = e.touches[0];
    if (!t || e.touches.length !== 1 || covered?.()) return;
    const { root, rail } = parts();
    if (!root || !rail || !(e.target instanceof Element)) return;
    if (e.target.closest(RAIL_SWIPE_SKIP)) return;
    const open = isOpen();
    let kind: "open" | "close";
    if (open && (rail.contains(e.target) || e.target.closest(".rail-scrim"))) kind = "close";
    else if (!open && t.clientX <= EDGE_PX && root.contains(e.target)) kind = "open";
    else return;
    const now = { x: t.clientX, t: e.timeStamp };
    d = { kind, x: t.clientX, y: t.clientY, axis: null, width: rail.offsetWidth, open: open ? 1 : 0, last: now, prev: now };
  };
  const onMove = (e: TouchEvent) => {
    const t = e.touches[0];
    if (!d || !t) return;
    const dx = t.clientX - d.x;
    const dy = t.clientY - d.y;
    if (d.axis === null) {
      d.axis = dragAxis(dx, dy);
      if (d.axis === null) return;
      const dir = dx >= 0 ? 1 : -1;
      // Up or down is a scroll; the wrong way, or a box that scrolls that way, is not ours.
      if (
        d.axis === "y" ||
        (d.kind === "open" ? dx <= 0 : dx >= 0) ||
        (e.target instanceof Element && canScrollToward(e.target, dir, parts().root))
      ) {
        d = null;
        return;
      }
    }
    if (e.cancelable) e.preventDefault();
    d.prev = d.last;
    d.last = { x: t.clientX, t: e.timeStamp };
    d.open = railDragOpen(d.kind, dx, d.width);
    paint(d.open);
  };
  const onEnd = (e: TouchEvent) => {
    const drag = d;
    d = null;
    if (!drag || drag.axis !== "x") return;
    const t = e.changedTouches[0];
    const x = t ? t.clientX : drag.last.x;
    const from = t && e.timeStamp - drag.last.t > 4 ? drag.last : drag.prev;
    const v = (x - from.x) / Math.max(1, e.timeStamp - from.t);
    const open = railSettle(drag.open, v);
    release(open);
    if (open !== isOpen()) setOpen(open);
  };
  const onCancel = () => {
    const drag = d;
    d = null;
    if (drag?.axis === "x") release(null);
  };
  doc.addEventListener("touchstart", onStart, { passive: true });
  doc.addEventListener("touchmove", onMove, { passive: false });
  doc.addEventListener("touchend", onEnd, { passive: true });
  doc.addEventListener("touchcancel", onCancel, { passive: true });
  return () => {
    doc.removeEventListener("touchstart", onStart);
    doc.removeEventListener("touchmove", onMove);
    doc.removeEventListener("touchend", onEnd);
    doc.removeEventListener("touchcancel", onCancel);
  };
}

export const LONG_PRESS_MS = 480;
/** A finger that moves this far is scrolling, not holding. */
export const LONG_PRESS_SLOP = 10;
/**
 * Where a held finger opens a menu: the rail's rows, the routine list and a
 * file. The rest of a message is left to the system: holding it selects its text.
 */
export const LONG_PRESS_TARGETS = "aside, .routine, [data-file]";

/** A `contextmenu` this file sent for a held finger, not a right click. */
export function isLongPress(e: Event): boolean {
  return !!(e as Event & { crewLongPress?: boolean }).crewLongPress;
}

export function longPressTarget(el: EventTarget | null): Element | null {
  if (!(el instanceof Element)) return null;
  if (el.closest("input, textarea, [contenteditable='true']")) return null;
  return el.closest(LONG_PRESS_TARGETS) ? el : null;
}

/**
 * A held finger opens the same menu a right click does: a `contextmenu` at
 * the finger, on the element under it. Android sends its own on a long
 * press; the first of the two wins and the other is dropped. The tap that
 * ends a hold that opened a menu is not also a click.
 */
export function installLongPress(doc: Document = document): () => void {
  let timer = 0;
  let sx = 0;
  let sy = 0;
  let target: Element | null = null;
  let firedAt = 0;
  let held = false;
  const clear = () => {
    window.clearTimeout(timer);
    timer = 0;
  };
  const open = (el: Element) => {
    held = true;
    firedAt = Date.now();
    const ev = new MouseEvent("contextmenu", {
      bubbles: true,
      cancelable: true,
      clientX: sx,
      clientY: sy,
      view: window,
    });
    (ev as MouseEvent & { crewLongPress?: boolean }).crewLongPress = true;
    el.dispatchEvent(ev);
    navigator.vibrate?.(8);
  };
  const onStart = (e: TouchEvent) => {
    clear();
    held = false;
    if (e.touches.length !== 1) return;
    target = longPressTarget(e.target);
    if (!target) return;
    sx = e.touches[0].clientX;
    sy = e.touches[0].clientY;
    const el = target;
    timer = window.setTimeout(() => {
      timer = 0;
      open(el);
    }, LONG_PRESS_MS);
  };
  const onMove = (e: TouchEvent) => {
    const t = e.touches[0];
    if (timer && t && Math.hypot(t.clientX - sx, t.clientY - sy) > LONG_PRESS_SLOP) clear();
  };
  const onEnd = (e: TouchEvent) => {
    clear();
    if (held) {
      held = false;
      if (e.cancelable) e.preventDefault();
    }
  };
  const onNative = (e: MouseEvent) => {
    if ((e as MouseEvent & { crewLongPress?: boolean }).crewLongPress) return;
    if (Date.now() - firedAt < 1000) {
      // Ours already opened the menu.
      e.preventDefault();
      e.stopPropagation();
      return;
    }
    if (timer) {
      // The platform's came first: let it open the menu, and skip ours.
      clear();
      held = true;
      firedAt = Date.now();
    }
  };
  doc.addEventListener("touchstart", onStart, { passive: true });
  doc.addEventListener("touchmove", onMove, { passive: true });
  doc.addEventListener("touchend", onEnd, { passive: false });
  doc.addEventListener("touchcancel", clear);
  doc.addEventListener("contextmenu", onNative, true);
  return () => {
    clear();
    doc.removeEventListener("touchstart", onStart);
    doc.removeEventListener("touchmove", onMove);
    doc.removeEventListener("touchend", onEnd);
    doc.removeEventListener("touchcancel", clear);
    doc.removeEventListener("contextmenu", onNative, true);
  };
}

/** How far a balloon is pulled left before letting go starts a reply. */
export const REPLY_PX = 60;
/** The furthest a balloon goes, however far the finger does. */
export const SWIPE_MAX = 96;

/**
 * What a finger that moved `dx, dy` from where it landed is doing. A swipe
 * is clearly sideways and to the left; up, down or right is the page's
 * (scrolling, or the rail's edge swipe). Undecided until it has moved.
 */
export function swipeIntent(dx: number, dy: number): "undecided" | "swipe" | "scroll" {
  const ax = Math.abs(dx);
  const ay = Math.abs(dy);
  if (ax < 10 && ay < 10) return "undecided";
  return dx < 0 && ax > ay * 1.5 ? "swipe" : "scroll";
}

/** Where the balloon sits: with the finger up to REPLY_PX, then dragging behind it. */
export function swipeOffset(dx: number): number {
  const d = Math.max(0, -dx);
  const o = d <= REPLY_PX ? d : REPLY_PX + (d - REPLY_PX) * 0.35;
  return -Math.min(o, SWIPE_MAX);
}

const REPLY_SVG =
  '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 17 4 12 9 7"/><path d="M20 18v-2a4 4 0 0 0-4-4H4"/></svg>';

/** A balloon row that can be answered: it carries its own reply button. */
function replyRow(el: EventTarget | null): { row: HTMLElement; bubble: HTMLElement; reply: HTMLElement } | null {
  if (!(el instanceof Element)) return null;
  const row = el.closest<HTMLElement>(".bubble-row");
  if (!row) return null;
  const reply = row.querySelector<HTMLElement>(":scope > .msg-actions .reply-btn");
  const bubble = row.querySelector<HTMLElement>(":scope > .bubble, :scope > .dots-clip");
  return reply && bubble ? { row, bubble, reply } : null;
}

/** A table or code block that scrolls sideways keeps the finger for itself. */
function scrollsSideways(el: Element): boolean {
  const box = el.closest<HTMLElement>(".md-table, pre");
  return !!box && box.scrollWidth > box.clientWidth + 1;
}

/**
 * Swipe a balloon right to left to answer it, as in a messenger: it follows
 * the finger, a reply arrow shows behind it and grows once the pull is far
 * enough, and letting go there starts the reply (the row's own reply
 * button). Less, and it springs back. One listener for the whole page.
 */
export function installSwipeReply(doc: Document = document): () => void {
  let drag: {
    row: HTMLElement;
    bubble: HTMLElement;
    reply: HTMLElement;
    x: number;
    y: number;
    mode: "undecided" | "swipe" | "scroll";
    armed: boolean;
    icon: HTMLElement | null;
  } | null = null;
  const settle = (fire: boolean) => {
    const d = drag;
    drag = null;
    if (!d || d.mode !== "swipe") return;
    d.bubble.style.transition = "transform 0.32s cubic-bezier(0.2, 1.4, 0.4, 1)";
    d.bubble.style.transform = "";
    const icon = d.icon;
    if (icon) {
      icon.style.opacity = "0";
      window.setTimeout(() => icon.remove(), 260);
    }
    window.setTimeout(() => {
      d.bubble.style.transition = "";
    }, 340);
    if (fire && d.armed) d.reply.click();
  };
  const onStart = (e: TouchEvent) => {
    drag = null;
    if (e.touches.length !== 1) return;
    const hit = replyRow(e.target);
    if (!hit || !(e.target instanceof Element) || scrollsSideways(e.target)) return;
    // Text being selected keeps the finger for the selection.
    if (doc.getSelection()?.toString()) return;
    const t = e.touches[0];
    drag = { ...hit, x: t.clientX, y: t.clientY, mode: "undecided", armed: false, icon: null };
  };
  const onMove = (e: TouchEvent) => {
    const d = drag;
    const t = e.touches[0];
    if (!d || !t || d.mode === "scroll") return;
    const dx = t.clientX - d.x;
    const dy = t.clientY - d.y;
    if (d.mode === "undecided") {
      d.mode = swipeIntent(dx, dy);
      if (d.mode !== "swipe") return;
      d.bubble.style.transition = "none";
      const icon = doc.createElement("span");
      icon.className = "swipe-reply";
      icon.innerHTML = REPLY_SVG;
      d.row.appendChild(icon);
      d.icon = icon;
    }
    if (e.cancelable) e.preventDefault();
    const off = swipeOffset(dx);
    d.bubble.style.transform = `translateX(${off}px)`;
    if (d.icon) d.icon.style.opacity = String(Math.min(1, -off / REPLY_PX));
    const armed = -dx >= REPLY_PX;
    if (armed !== d.armed) {
      d.armed = armed;
      d.icon?.classList.toggle("is-armed", armed);
      if (armed) navigator.vibrate?.(8);
    }
  };
  const onEnd = () => settle(true);
  const onCancel = () => settle(false);
  doc.addEventListener("touchstart", onStart, { passive: true });
  doc.addEventListener("touchmove", onMove, { passive: false });
  doc.addEventListener("touchend", onEnd);
  doc.addEventListener("touchcancel", onCancel);
  return () => {
    settle(false);
    doc.removeEventListener("touchstart", onStart);
    doc.removeEventListener("touchmove", onMove);
    doc.removeEventListener("touchend", onEnd);
    doc.removeEventListener("touchcancel", onCancel);
  };
}

/**
 * A tap on a balloon shows its time, copy and reply under it, the buttons a
 * mouse finds on hover, for a finger that cannot swipe. Another tap, or a
 * tap anywhere else, hides them. A tap on a link or a button inside it, or
 * one that ends a text selection, is left alone.
 */
export function installTapActions(doc: Document = document): () => void {
  const onClick = (e: MouseEvent) => {
    const target = e.target instanceof Element ? e.target : null;
    const shown = doc.querySelector(".bubble-row.show-actions");
    if (target?.closest(".msg-actions")) return;
    const row = target?.closest<HTMLElement>(".bubble-row");
    const actions = row?.querySelector(":scope > .msg-actions");
    if (!row || !actions || target?.closest("a, button, input, textarea, summary, [contenteditable='true']") || doc.getSelection()?.toString()) {
      shown?.classList.remove("show-actions");
      return;
    }
    if (shown && shown !== row) shown.classList.remove("show-actions");
    row.classList.toggle("show-actions");
  };
  doc.addEventListener("click", onClick);
  return () => {
    doc.removeEventListener("click", onClick);
    doc.querySelector(".bubble-row.show-actions")?.classList.remove("show-actions");
  };
}
