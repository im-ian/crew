/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo } from "../types";
import { setPreviewSubject } from "../previewNote";
import { resetPutAway, type Suggestion } from "../nextSay";
import { Composer } from "./Composer";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

function device(phone: boolean) {
  window.matchMedia = ((q: string) => ({
    matches: q.includes("hover: none") || q.includes("max-width") ? phone : false,
    media: q,
    addEventListener() {},
    removeEventListener() {},
  })) as never;
}

beforeEach(() => {
  vi.stubGlobal("requestAnimationFrame", (fn: FrameRequestCallback) => {
    fn(0);
    return 0;
  });
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  resetPutAway();
  vi.unstubAllGlobals();
});

const bots = [{ id: "a", name: "개발자", status: "idle", cmd: [], cwd: "", routines: [] } as unknown as AgentInfo];

function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

const MERGE: Suggestion = { text: "머지해줘", reply: "m1" };

/** The same box, now of `selected`, as the window draws it again. */
function redraw(selected: string, suggest: Suggestion | null, busy = false) {
  act(() =>
    root?.render(
      <Composer
        agents={bots}
        selected={selected}
        selectedKind="agent"
        placeholder="메시지"
        onSend={async () => true}
        suggest={suggest}
        busy={busy}
      />,
    ),
  );
}

const offeredText = () => {
  const shown = document.querySelector(".composer-input")!.getAttribute("data-placeholder");
  return shown === "메시지" ? null : shown;
};

function composer(extra: { suggest?: Suggestion | null; busy?: boolean } = {}) {
  const onSend = vi.fn(async () => true);
  mount(
    <Composer
      agents={bots}
      selected="a"
      selectedKind="agent"
      placeholder="메시지"
      onSend={onSend}
      suggest={extra.suggest === undefined ? MERGE : extra.suggest}
      busy={extra.busy}
    />,
  );
  return { box: document.querySelector<HTMLElement>(".composer-input")!, onSend };
}

function type(box: HTMLElement, text: string) {
  act(() => {
    box.textContent = text;
    box.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

function key(box: HTMLElement, k: string) {
  const ev = new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true });
  act(() => {
    box.dispatchEvent(ev);
  });
  return ev;
}

function sendButton() {
  return document.querySelector<HTMLButtonElement>('button[type="submit"]')!;
}

describe("the next-message suggestion on a computer", () => {
  beforeEach(() => device(false));

  it("shows faintly in the empty box with a Tab hint", () => {
    const { box } = composer();
    expect(box.getAttribute("data-placeholder")).toBe("머지해줘");
    expect(document.querySelector(".suggest-key")?.textContent).toBe("Tab");
  });

  it("is filled by Tab and not sent", () => {
    const { box, onSend } = composer();
    const ev = key(box, "Tab");
    expect(ev.defaultPrevented).toBe(true);
    expect(box.textContent).toBe("머지해줘");
    expect(onSend).not.toHaveBeenCalled();
    expect(document.querySelector(".suggest-key")).toBeNull();
  });

  it("is hidden by Esc, and Tab then does nothing of its own", () => {
    const { box } = composer();
    expect(key(box, "Escape").defaultPrevented).toBe(true);
    expect(box.getAttribute("data-placeholder")).toBe("메시지");
    expect(key(box, "Tab").defaultPrevented).toBe(false);
  });

  it("goes away at the first typed letter, and the send button is as usual", () => {
    const { box } = composer();
    type(box, "머");
    expect(box.getAttribute("data-placeholder")).toBe("메시지");
    expect(document.querySelector(".suggest-key")).toBeNull();
    expect(sendButton().getAttribute("aria-label")).toBe("보내기");
    expect(key(box, "Tab").defaultPrevented).toBe(false);
  });

  it("is not offered while the bot works or when there is none", () => {
    const busy = composer({ busy: true });
    expect(busy.box.getAttribute("data-placeholder")).not.toBe("머지해줘");
    expect(document.querySelector(".suggest-key")).toBeNull();
    act(() => root?.unmount());
    host?.remove();
    const none = composer({ suggest: null });
    expect(none.box.getAttribute("data-placeholder")).toBe("메시지");
    expect(sendButton().disabled).toBe(true);
  });
});

describe("a suggestion put away with Esc", () => {
  it("is that reply's, not every one with its words", () => {
    device(false);
    const { box } = composer();
    key(box, "Escape");
    expect(offeredText()).toBeNull();
    // The next reply of the same bot, and another bot's, say the same.
    redraw("a", null, true);
    redraw("a", { text: "머지해줘", reply: "m2" });
    expect(offeredText()).toBe("머지해줘");
    redraw("b", { text: "머지해줘", reply: "m3" });
    expect(offeredText()).toBe("머지해줘");
  });

  it("stays away after a look at another chat, a turn that leaves it, and a new box", () => {
    device(false);
    const { box } = composer();
    key(box, "Escape");
    redraw("b", { text: "확인해줘", reply: "m9" });
    key(box, "Escape");
    redraw("a", MERGE);
    expect(offeredText()).toBeNull();
    // A teammate's turn: the bot works, and the same reply's is still there.
    redraw("a", null, true);
    redraw("a", MERGE);
    expect(offeredText()).toBeNull();
    act(() => root?.unmount());
    host?.remove();
    composer();
    expect(offeredText()).toBeNull();
  });

  it("does not bring the user's own frequent line back after every reply", () => {
    device(false);
    const often: Suggestion = { text: "확인", reply: null };
    const { box } = composer({ suggest: often });
    expect(offeredText()).toBe("확인");
    key(box, "Escape");
    redraw("a", null, true);
    redraw("a", often);
    expect(offeredText()).toBeNull();
    // What the bot says itself is offered, and putting it away changes nothing.
    redraw("a", { text: "확인", reply: "m2" });
    expect(offeredText()).toBe("확인");
    key(box, "Escape");
    redraw("a", often);
    expect(offeredText()).toBeNull();
    // Another chat was not asked about it.
    redraw("b", often);
    expect(offeredText()).toBe("확인");
  });
});

describe("sending the suggestion", () => {
  for (const phone of [false, true]) {
    it(`the send button sends it on ${phone ? "a phone" : "a computer"}, with no chip`, async () => {
      device(phone);
      const { box, onSend } = composer();
      expect(document.querySelector(".suggest-chip")).toBeNull();
      expect(box.getAttribute("data-placeholder")).toBe("머지해줘");
      const btn = sendButton();
      expect(btn.disabled).toBe(false);
      expect(btn.title).toBe("제안 보내기: 머지해줘");
      expect(btn.getAttribute("aria-label")).toBe("제안 보내기: 머지해줘");
      await act(async () => {
        btn.click();
      });
      expect(onSend).toHaveBeenCalledTimes(1);
      expect((onSend.mock.calls[0] as unknown[])[0]).toBe("머지해줘");
    });
  }

  it("Enter in the empty box sends it on a computer", async () => {
    device(false);
    const { box, onSend } = composer();
    await act(async () => {
      box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    });
    expect((onSend.mock.calls[0] as unknown[])?.[0]).toBe("머지해줘");
  });

  it("a phone shows no Tab hint", () => {
    device(true);
    composer();
    expect(document.querySelector(".suggest-key")).toBeNull();
  });

  it("goes out once on a held Enter, and is not offered again until the bot works", async () => {
    device(false);
    const { box, onSend } = composer();
    await act(async () => {
      for (let i = 0; i < 3; i++) {
        box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
      }
    });
    expect(onSend).toHaveBeenCalledTimes(1);
    // The box is empty and the same words are still the bot's: not offered.
    expect(sendButton().disabled).toBe(true);
    await act(async () => {
      box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    });
    expect(onSend).toHaveBeenCalledTimes(1);
  });

  it("does not come back into the box emptied by words of the user's own", async () => {
    // The list still says the bot is idle with the old suggestion for a moment.
    device(false);
    const { box, onSend } = composer();
    type(box, "그 전에 이것부터");
    await act(async () => {
      box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    });
    expect((onSend.mock.calls[0] as unknown[])?.[0]).toBe("그 전에 이것부터");
    expect(box.getAttribute("data-placeholder")).not.toBe("머지해줘");
    expect(sendButton().disabled).toBe(true);
  });

  it("does not hide the same words of another bot, or of the next reply", async () => {
    device(false);
    composer();
    await act(async () => {
      sendButton().click();
    });
    expect(offeredText()).toBeNull();
    redraw("b", { text: "머지해줘", reply: "m3" });
    expect(offeredText()).toBe("머지해줘");
    redraw("a", MERGE);
    expect(offeredText()).toBeNull();
    // Answered before the window ever saw the bot at work.
    redraw("a", { text: "머지해줘", reply: "m2" });
    expect(offeredText()).toBe("머지해줘");
  });

  it("offers no frequent line in its place until the bot works", async () => {
    device(false);
    composer();
    await act(async () => {
      sendButton().click();
    });
    const often: Suggestion = { text: "확인", reply: null };
    redraw("a", often);
    expect(offeredText()).toBeNull();
    redraw("a", null, true);
    redraw("a", often);
    expect(offeredText()).toBe("확인");
  });

  it("is not offered while a picture is open, so the empty box does not send it as a reply", () => {
    device(false);
    act(() => setPreviewSubject({ name: "1.png", ref: "1.png" }));
    composer();
    expect(sendButton().disabled).toBe(true);
    act(() => setPreviewSubject(null));
  });
});
