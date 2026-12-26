/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { BotFeedback } from "../api";
import { translate } from "../i18n";
import { resetFeedbackStore } from "../feedbackStore";
import { FeedbackToast, RateButtons, RateMark, ReasonAsk, reasonLine } from "./Feedback";

const { store, rateCalls, mobile, secret } = vi.hoisted(() => ({
  store: new Map<string, BotFeedback>(),
  rateCalls: [] as unknown[][],
  secret: { value: "" },
  mobile: { on: false },
}));

vi.mock("../api", () => ({
  api: {
    feedbackGet: async (agent: string) => store.get(agent) ?? { marks: [] },
    feedbackRate: async (agent: string, id: string, up: boolean | null, reason: string, quote: string) => {
      rateCalls.push([agent, id, up, reason, quote]);
      if (secret.value && reason.includes(secret.value)) throw "secret-in-text:API_KEY";
      const fb = store.get(agent) ?? { marks: [] };
      const marks = fb.marks.filter((m) => m.id !== id);
      if (up !== null) marks.push({ id, up, reason: up ? "" : reason, quote, ts: 1 });
      const next = { marks };
      store.set(agent, next);
      return next;
    },
  },
}));

vi.mock("../mobile", () => ({ useMobile: () => mobile.on }));

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

async function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(node);
  });
}

const flush = () => act(async () => {});
async function click(el: Element | null | undefined) {
  if (!el) throw new Error("nothing to click");
  await act(async () => (el as HTMLElement).click());
}
const up = () => document.querySelector('button[aria-label="좋아요"]');
const down = () => document.querySelector('button[aria-label="아쉬워요"]');

const TEXT = "토큰 만료 시각을 초 단위로 비교하고 있었어요.";

function Reply() {
  return (
    <div className="bubble-row">
      <div className="msg-actions">
        <RateButtons agent="impl" id="m1" text={TEXT} />
      </div>
      <RateMark agent="impl" id="m1" text={TEXT} />
      <ReasonAsk agent="impl" id="m1" />
      <FeedbackToast />
    </div>
  );
}

beforeEach(() => {
  store.clear();
  rateCalls.length = 0;
  mobile.on = false;
  act(() => resetFeedbackStore());
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
});

describe("feedback on a bot's reply", () => {
  it("joins the picked chips and the note into one reason", () => {
    expect(reasonLine(["너무 길어요", "말투"], " 결론부터 ")).toBe("너무 길어요 · 말투 · 결론부터");
    expect(reasonLine([], "  ")).toBe("");
  });

  it("leaves a 👍 and keeps a mark on the balloon", async () => {
    await mount(<Reply />);
    expect(document.querySelector(".rate-mark")).toBeNull();
    await click(up());
    await flush();
    expect(rateCalls).toEqual([["impl", "m1", true, "", TEXT]]);
    expect(up()?.getAttribute("aria-pressed")).toBe("true");
    expect(up()?.classList.contains("up-on")).toBe(true);
    expect(document.querySelector(".rate-mark.up")).not.toBeNull();
    // A 👍 asks nothing.
    expect(document.querySelector(".rate-pop")).toBeNull();
  });

  it("keeps the question and the note when a secret's value refuses the reason", async () => {
    secret.value = "fake-value";
    await mount(<Reply />);
    await click(down());
    await flush();
    const note = document.querySelector<HTMLInputElement>(".rate-note")!;
    await act(async () => {
      const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
      set.call(note, "키는 fake-value");
      note.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await click(document.querySelector(".rate-actions .primary"));
    await flush();
    expect(document.querySelector('.rate-pop [role="alert"]')?.textContent).toContain("시크릿 API_KEY의 값");
    expect(document.querySelector<HTMLInputElement>(".rate-note")?.value).toBe("키는 fake-value");
    expect(document.querySelector(".rate-mark-why")).toBeNull();
    secret.value = "";
    await click(document.querySelector(".rate-actions .primary"));
    await flush();
    expect(document.querySelector(".rate-pop")).toBeNull();
  });

  it("puts a mark back without a reason that has since become a secret", async () => {
    store.set("impl", { marks: [{ id: "m1", up: false, reason: "키는 fake-value", quote: TEXT, ts: 1 }] });
    await mount(<Reply />);
    await flush();
    await click(down());
    await flush();
    secret.value = "fake-value";
    await click(document.querySelector(".rate-toast button"));
    await flush();
    secret.value = "";
    expect(rateCalls.slice(-2)).toEqual([
      ["impl", "m1", false, "키는 fake-value", TEXT],
      ["impl", "m1", false, "", TEXT],
    ]);
    expect(down()?.getAttribute("aria-pressed")).toBe("true");
  });

  it("asks why after a 👎 and saves the chips and the note", async () => {
    await mount(<Reply />);
    await click(down());
    await flush();
    expect(rateCalls[0]).toEqual(["impl", "m1", false, "", TEXT]);
    const pop = document.querySelector(".rate-pop");
    expect(pop?.textContent).toContain("어떤 점이 아쉬웠나요?");
    const chips = [...document.querySelectorAll<HTMLButtonElement>(".rate-chip")].map((b) => b.textContent);
    expect(chips).toEqual(["틀렸어요", "너무 길어요", "지시와 달라요", "묻지 않고 진행했어요", "말투"]);
    await click(document.querySelectorAll(".rate-chip")[1]);
    const note = document.querySelector<HTMLInputElement>(".rate-note")!;
    expect(note.maxLength).toBe(80);
    await act(async () => {
      const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
      set.call(note, "결론부터 짧게");
      note.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(document.querySelector(".rate-count")?.textContent).toBe("7 / 80");
    await click(document.querySelector(".rate-actions .primary"));
    await flush();
    expect(rateCalls[1]).toEqual(["impl", "m1", false, "너무 길어요 · 결론부터 짧게", TEXT]);
    expect(document.querySelector(".rate-pop")).toBeNull();
    expect(document.querySelector(".rate-mark.down .rate-mark-why")?.textContent).toBe("너무 길어요 · 결론부터 짧게");
  });

  it("keeps a 👎 without a reason when the question is skipped, and reopens it from the mark", async () => {
    await mount(<Reply />);
    await click(down());
    await click(document.querySelector(".rate-actions .ghost"));
    await flush();
    expect(rateCalls).toHaveLength(1);
    expect(document.querySelector(".rate-pop")).toBeNull();
    expect(down()?.classList.contains("down-on")).toBe(true);
    await click(document.querySelector(".rate-mark.down"));
    expect(document.querySelector(".rate-pop")).not.toBeNull();
  });

  it("closes the question on Escape", async () => {
    await mount(<Reply />);
    await click(down());
    await act(async () => {
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    });
    expect(document.querySelector(".rate-pop")).toBeNull();
  });

  it("asks in a bottom sheet on a phone", async () => {
    mobile.on = true;
    await mount(<Reply />);
    await click(down());
    expect(document.querySelector(".rate-pop")).toBeNull();
    expect(document.querySelector(".bottom-sheet.rate-sheet")).not.toBeNull();
    expect(document.querySelectorAll(".rate-sheet .rate-chip")).toHaveLength(5);
  });

  it("switches sides, and takes a mark back with an undo", async () => {
    await mount(<Reply />);
    await click(up());
    await flush();
    await click(down());
    await flush();
    expect(rateCalls[1]?.[2]).toBe(false);
    expect(up()?.getAttribute("aria-pressed")).toBe("false");
    await click(document.querySelector(".rate-actions .ghost"));
    // Pressing the pressed side again takes it back.
    await click(down());
    await flush();
    expect(rateCalls[2]?.[2]).toBeNull();
    expect(document.querySelector(".rate-mark")).toBeNull();
    const toast = document.querySelector(".rate-toast");
    expect(toast?.textContent).toContain("피드백을 취소했어요");
    await click(toast?.querySelector("button"));
    await flush();
    expect(rateCalls[3]?.[2]).toBe(false);
    expect(document.querySelector(".rate-mark.down")).not.toBeNull();
    expect(document.querySelector(".rate-toast")).toBeNull();
  });

  it("shows marks saved before", async () => {
    store.set("impl", { marks: [{ id: "m1", up: false, reason: "틀렸어요", quote: TEXT, ts: 1 }] });
    await mount(<Reply />);
    await flush();
    expect(down()?.getAttribute("aria-pressed")).toBe("true");
    expect(document.querySelector(".rate-mark-why")?.textContent).toBe("틀렸어요");
  });
});
