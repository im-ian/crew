import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { appHeight, standaloneHeight, watchViewport } from "./mobile";

/**
 * iOS moves the visual viewport down to keep a focused field above the
 * keyboard. When the keyboard goes, it can put `offsetTop` back to 0 without
 * a `scroll` event; the app then stayed pushed down by the old offset.
 */

class FakeElement {}
class FakeInput extends FakeElement {
  type = "text";
}

function events() {
  const map = new Map<string, Set<() => void>>();
  return {
    addEventListener: (k: string, fn: () => void) => {
      if (!map.has(k)) map.set(k, new Set());
      map.get(k)!.add(fn);
    },
    removeEventListener: (k: string, fn: () => void) => map.get(k)?.delete(fn),
    fire: (k: string) => map.get(k)?.forEach((fn) => fn()),
  };
}

function setup(opts: { standalone?: boolean; screen?: { width: number; height: number }; width?: number; height?: number } = {}) {
  const height = opts.height ?? 844;
  const vv = { width: opts.width ?? 390, height, offsetTop: 0, scale: 1, ...events() };
  const doc = { activeElement: null as FakeElement | null, ...events() };
  const win = { visualViewport: vv, innerHeight: height, screen: opts.screen, scrollY: 0, scrollTo: vi.fn(), ...events() };
  const props = new Map<string, string>();
  const classes = new Set<string>();
  const root = {
    style: {
      setProperty: (k: string, v: string) => props.set(k, v),
      removeProperty: (k: string) => props.delete(k),
    },
    classList: {
      toggle: (c: string, on: boolean) => (on ? classes.add(c) : classes.delete(c)),
      remove: (c: string) => classes.delete(c),
    },
  };
  vi.stubGlobal("window", Object.assign(win, { setTimeout, clearTimeout }));
  vi.stubGlobal("document", doc);
  vi.stubGlobal("HTMLTextAreaElement", class {});
  vi.stubGlobal("HTMLInputElement", FakeInput);
  vi.stubGlobal("HTMLElement", class {});
  const stop = watchViewport(root as unknown as HTMLElement, opts.standalone ?? false);
  return { vv, doc, win, props, classes, stop };
}

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("the phone layout after the keyboard", () => {
  it("is back at the top once the keyboard is gone, even with no event for it", () => {
    const { vv, doc, props, classes, stop } = setup();
    // Tap the composer: the keyboard comes up and iOS slides the view down.
    doc.activeElement = new FakeInput();
    doc.fire("focusin");
    vv.height = 480;
    vv.fire("resize");
    vv.offsetTop = 120;
    vv.fire("scroll");
    expect(props.get("--vv-top")).toBe("120px");
    expect(classes.has("kb-open")).toBe(true);
    // The keyboard goes. The resize comes while the offset is still 120;
    // iOS puts it back to 0 a moment later and says nothing.
    doc.activeElement = null;
    doc.fire("focusout");
    vv.height = 844;
    vv.fire("resize");
    vv.offsetTop = 0;
    vi.advanceTimersByTime(1000);
    expect(classes.has("kb-open")).toBe(false);
    expect(props.get("--vv-top")).toBe("0px");
    stop();
  });

  it("scrolls the page back to the top that iOS left scrolled", () => {
    const { vv, doc, win, stop } = setup();
    doc.activeElement = new FakeInput();
    doc.fire("focusin");
    vv.height = 480;
    vv.fire("resize");
    win.scrollY = 64;
    doc.activeElement = null;
    doc.fire("focusout");
    vv.height = 844;
    vv.fire("resize");
    vi.advanceTimersByTime(1000);
    expect(win.scrollTo).toHaveBeenCalledWith(0, 0);
    stop();
  });

  it("reads the view again when the page comes back from the background", () => {
    const { vv, doc, props, classes, stop } = setup();
    doc.activeElement = new FakeInput();
    doc.fire("focusin");
    vv.height = 480;
    vv.fire("resize");
    vv.offsetTop = 290;
    vv.fire("scroll");
    // Away with the keyboard up. Back, iOS has put the view right while
    // the page slept, and no viewport or focus event says so.
    vv.height = 844;
    vv.offsetTop = 0;
    doc.fire("visibilitychange");
    expect(props.get("--vv-top")).toBe("0px");
    expect(classes.has("kb-open")).toBe(false);
    stop();
  });

  it("does not pin the app to a pinched-in page", () => {
    const { vv, props, stop } = setup();
    vv.scale = 2;
    vv.offsetTop = 300;
    vv.fire("scroll");
    expect(props.get("--vv-top")).toBe("0px");
    stop();
  });

  it("leaves the page where it is while the keyboard is up", () => {
    const { vv, doc, win, stop } = setup();
    doc.activeElement = new FakeInput();
    doc.fire("focusin");
    vv.height = 480;
    vv.fire("resize");
    win.scrollY = 64;
    vi.advanceTimersByTime(1000);
    expect(win.scrollTo).not.toHaveBeenCalled();
    stop();
  });
});

describe("the phone layout back from another app", () => {
  it("fills the screen when iOS leaves the visual viewport short", () => {
    const { vv, doc, props, stop } = setup();
    expect(props.get("--vvh")).toBe("844px");
    // Away and back: the home-screen app's visual viewport stays short of
    // the screen, with no keyboard and no field in focus.
    vv.height = 790;
    doc.fire("visibilitychange");
    expect(props.get("--vvh")).toBe("844px");
    stop();
  });

  it("still sizes to the keyboard while a field takes text", () => {
    const { vv, doc, props, stop } = setup();
    doc.activeElement = new FakeInput();
    doc.fire("focusin");
    vv.height = 480;
    vv.fire("resize");
    expect(props.get("--vvh")).toBe("480px");
    stop();
  });

  it("keeps reading the view for longer than after a keyboard", () => {
    const { vv, doc, props, stop } = setup();
    vv.offsetTop = 40;
    doc.fire("visibilitychange");
    expect(props.get("--vv-top")).toBe("40px");
    // iOS puts the offset right well after the page shows, saying nothing.
    vi.advanceTimersByTime(1000);
    vv.offsetTop = 0;
    vi.advanceTimersByTime(1500);
    expect(props.get("--vv-top")).toBe("0px");
    stop();
  });
});

describe("the phone layout when the screen changes shape", () => {
  it("reads the view again after an unfold, once iOS drops the old offset", () => {
    const { vv, props, win, stop } = setup();
    // The resize arrives while the previous offset and a short height are
    // still reported. iOS corrects both later and sends no event.
    vv.width = 720;
    vv.height = 700;
    vv.offsetTop = 160;
    win.innerHeight = 844;
    win.scrollY = 48;
    vv.fire("resize");
    expect(props.get("--vv-top")).toBe("160px");
    // Still stale at the end of the keyboard's settle window.
    vi.advanceTimersByTime(720);
    expect(props.get("--vv-top")).toBe("160px");
    vv.offsetTop = 0;
    vv.height = 844;
    vi.advanceTimersByTime(2000 - 720);
    expect(props.get("--vv-top")).toBe("0px");
    expect(props.get("--vvh")).toBe("844px");
    expect(win.scrollTo).toHaveBeenCalledWith(0, 0);
    stop();
  });

  it("reads the view again when the phone turns", () => {
    const { vv, props, win, stop } = setup();
    vv.width = 844;
    vv.height = 300;
    vv.offsetTop = 90;
    win.innerHeight = 390;
    vv.fire("resize");
    vi.advanceTimersByTime(720);
    expect(props.get("--vv-top")).toBe("90px");
    vv.offsetTop = 0;
    vv.height = 390;
    vi.advanceTimersByTime(2000 - 720);
    expect(props.get("--vv-top")).toBe("0px");
    expect(props.get("--vvh")).toBe("390px");
    stop();
  });

  it("does not pull the page up while a field takes text, even as the phone unfolds", () => {
    const { vv, doc, win, stop } = setup();
    doc.activeElement = new FakeInput();
    doc.fire("focusin");
    win.scrollY = 40;
    vv.width = 720;
    vv.fire("resize");
    vi.advanceTimersByTime(2000);
    expect(win.scrollTo).not.toHaveBeenCalled();
    stop();
  });
});

describe("the phone layout after the keyboard stays short", () => {
  it("follows the view while it closes, then fills the screen if the view never grows", () => {
    const { vv, doc, props, classes, stop } = setup();
    doc.activeElement = new FakeInput();
    doc.fire("focusin");
    vv.height = 480;
    vv.fire("resize");
    doc.activeElement = null;
    doc.fire("focusout");
    // Still the keyboard's height: the closing view is followed.
    expect(props.get("--vvh")).toBe("480px");
    expect(classes.has("kb-open")).toBe(true);
    vv.height = 700;
    vv.fire("resize");
    expect(props.get("--vvh")).toBe("700px");
    // It never reaches the screen. After the settle, the remembered height wins.
    vi.advanceTimersByTime(1000);
    expect(props.get("--vvh")).toBe("844px");
    expect(classes.has("kb-open")).toBe(false);
    stop();
  });
});

describe("the phone layout back from another tab", () => {
  /** Keyboard up, then the tab is left with the field still focused and both heights stuck. */
  function stuckKeyboard(s: ReturnType<typeof setup>) {
    s.doc.activeElement = new FakeInput();
    s.doc.fire("focusin");
    s.vv.height = 480;
    s.vv.fire("resize");
    s.win.innerHeight = 480;
    expect(s.props.get("--vvh")).toBe("480px");
    expect(s.classes.has("kb-open")).toBe(true);
  }

  it("fills the screen when the visual viewport stays at the old keyboard height", () => {
    const s = setup();
    stuckKeyboard(s);
    s.win.scrollY = 40;
    s.doc.fire("visibilitychange");
    expect(s.props.get("--vvh")).toBe("844px");
    expect(s.classes.has("kb-open")).toBe(false);
    // The field kept focus, so the page is not pulled up.
    vi.advanceTimersByTime(2000);
    expect(s.win.scrollTo).not.toHaveBeenCalled();
    // A resize that only repeats the stuck height is not a new keyboard.
    s.vv.fire("resize");
    expect(s.props.get("--vvh")).toBe("844px");
    s.stop();
  });

  it("reads a correction that arrives with no resize, while the field stays focused", () => {
    const s = setup();
    stuckKeyboard(s);
    s.doc.fire("visibilitychange");
    s.vv.height = 844;
    s.win.innerHeight = 844;
    vi.advanceTimersByTime(400);
    expect(s.props.get("--vvh")).toBe("844px");
    s.stop();
  });

  it("follows the keyboard again once it really opens", () => {
    const s = setup();
    stuckKeyboard(s);
    s.doc.fire("visibilitychange");
    expect(s.props.get("--vvh")).toBe("844px");
    s.vv.height = 360;
    s.vv.fire("resize");
    expect(s.props.get("--vvh")).toBe("360px");
    expect(s.classes.has("kb-open")).toBe(true);
    s.stop();
  });

  it("treats a focus after a blur as a return, and ignores a focus while already showing", () => {
    const s = setup();
    stuckKeyboard(s);
    s.win.fire("focus");
    expect(s.props.get("--vvh")).toBe("480px");
    s.win.fire("blur");
    s.win.fire("focus");
    expect(s.props.get("--vvh")).toBe("844px");
    s.stop();
  });

  it("comes back from the page cache the same way", () => {
    const s = setup();
    stuckKeyboard(s);
    s.win.fire("pagehide");
    s.win.fire("pageshow");
    expect(s.props.get("--vvh")).toBe("844px");
    s.stop();
  });
});

describe("the phone layout when the address bar moves", () => {
  it("grows to a late correction and does not scroll the chat", () => {
    const s = setup();
    s.win.scrollY = 30;
    // The resize arrives while the height is still the old one.
    s.win.fire("resize");
    s.vv.height = 900;
    s.win.innerHeight = 900;
    vi.advanceTimersByTime(400);
    expect(s.props.get("--vvh")).toBe("900px");
    expect(s.win.scrollTo).not.toHaveBeenCalled();
    s.stop();
  });
});

describe("the phone layout when iOS reports a sliver while the keyboard is up", () => {
  it("does not shrink the app to the sliver, and takes the real height when it arrives", () => {
    const { vv, doc, props, classes, stop } = setup();
    doc.activeElement = new FakeInput();
    doc.fire("focusin");
    vv.height = 163;
    vv.fire("resize");
    expect(classes.has("kb-open")).toBe(true);
    expect(props.get("--vvh")).toBe("380px");
    // The correction comes with no event.
    vv.height = 524;
    vi.advanceTimersByTime(400);
    expect(props.get("--vvh")).toBe("524px");
    stop();
  });

  it("keeps a short but real keyboard view, as on a phone turned on its side", () => {
    const { vv, doc, props, win, stop } = setup();
    vv.width = 844;
    vv.height = 390;
    win.innerHeight = 390;
    vv.fire("resize");
    doc.activeElement = new FakeInput();
    doc.fire("focusin");
    vv.height = 150;
    vv.fire("resize");
    expect(props.get("--vvh")).toBe("150px");
    stop();
  });
});

describe("appHeight", () => {
  it("drops a keyboard view far shorter than any keyboard leaves", () => {
    expect(appHeight(163, 852, true, 852)).toBe(383);
    expect(appHeight(163, 852, true, 0)).toBe(163);
  });
  it("takes the visual viewport while the keyboard is up", () => {
    expect(appHeight(480, 844, true)).toBe(480);
  });
  it("never falls short of the window otherwise", () => {
    expect(appHeight(790, 844, false)).toBe(844);
    expect(appHeight(844, 844, false)).toBe(844);
  });
  it("keeps the visual viewport when the window height is unknown", () => {
    expect(appHeight(790, 0, false)).toBe(790);
  });
  it("uses the remembered screen when both live heights are stuck short", () => {
    expect(appHeight(480, 480, false, 844)).toBe(844);
  });
  it("keeps the keyboard height even if a taller screen was seen", () => {
    expect(appHeight(480, 844, true, 844)).toBe(480);
  });
});

describe("a home-screen app back from another app", () => {
  // An iPhone 430 x 932 on its side: the screen is 932 wide and 430 tall.
  const screen = { width: 430, height: 932 };

  it("takes the screen's height for the way the app's width says it is held", () => {
    expect(standaloneHeight(932, 430, 932)).toBe(430);
    expect(standaloneHeight(430, 430, 932)).toBe(932);
    // A split screen is neither: no guess.
    expect(standaloneHeight(600, 430, 932)).toBe(0);
    expect(standaloneHeight(932, 0, 0)).toBe(0);
  });

  it("fills the screen when iOS reports the window short on its side, and stays so with no event", () => {
    // The return: the window and the view both say 380 for a 430 screen.
    const { props } = setup({ standalone: true, screen, width: 932, height: 380 });
    expect(props.get("--vvh")).toBe("430px");
    vi.advanceTimersByTime(2500);
    expect(props.get("--vvh")).toBe("430px");
  });

  it("fills it upright too, after turning back", () => {
    const { vv, win, props } = setup({ standalone: true, screen, width: 932, height: 430 });
    vv.width = 430;
    vv.height = 873;
    win.innerHeight = 873;
    vv.fire("resize");
    expect(props.get("--vvh")).toBe("932px");
  });

  it("leaves a browser tab to what it reports: its bars take part of the screen", () => {
    const { props } = setup({ standalone: false, screen, width: 932, height: 380 });
    expect(props.get("--vvh")).toBe("380px");
  });

  it("still follows the keyboard, and keeps a tiny reading from making a sliver", () => {
    const { vv, doc, props, classes } = setup({ standalone: true, screen, width: 430, height: 932 });
    doc.activeElement = new FakeInput();
    doc.fire("focusin");
    vv.height = 520;
    vv.fire("resize");
    expect(classes.has("kb-open")).toBe(true);
    expect(props.get("--vvh")).toBe("520px");
    vv.height = 120;
    vv.fire("resize");
    expect(props.get("--vvh")).toBe(`${Math.round(932 * 0.45)}px`);
  });

  it("does not stretch a split-screen window to the whole screen", () => {
    const { props } = setup({ standalone: true, screen, width: 600, height: 380 });
    expect(props.get("--vvh")).toBe("380px");
  });
});
