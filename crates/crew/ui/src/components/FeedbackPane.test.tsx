/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { BotFeedback } from "../api";
import { translate } from "../i18n";
import { resetFeedbackStore, useUndo } from "../feedbackStore";
import type { AgentInfo } from "../types";
import { FeedbackPane, REFRESH_MS } from "./FeedbackPane";

const { store, rateCalls } = vi.hoisted(() => ({
  store: new Map<string, BotFeedback>(),
  rateCalls: [] as unknown[][],
}));

vi.mock("../api", () => ({
  api: {
    feedbackGet: async (agent: string) => store.get(agent) ?? { marks: [] },
    feedbackRate: async (agent: string, id: string, up: boolean | null) => {
      rateCalls.push([agent, id, up]);
      const fb = store.get(agent) ?? { marks: [] };
      const next = { marks: fb.marks.filter((m) => m.id !== id) };
      store.set(agent, next);
      return next;
    },
  },
}));

vi.mock("../transport", () => ({ fileSrc: (p: string) => `asset://${p}`, invoke: async () => undefined }));

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;
const bot = { id: "impl", name: "구현" } as AgentInfo;
let undoSeen: unknown = null;

function Probe() {
  undoSeen = useUndo();
  return null;
}

async function mount(onJump = vi.fn()) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(
      <>
        <FeedbackPane open agent={bot} onJump={onJump} />
        <Probe />
      </>,
    );
  });
  await act(async () => {});
  return onJump;
}

const rows = () => [...document.querySelectorAll(".feedback-item")];
async function click(el: Element | null | undefined) {
  await act(async () => (el as HTMLElement).click());
  await act(async () => {});
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  store.clear();
  rateCalls.length = 0;
  undoSeen = null;
  act(() => resetFeedbackStore());
  store.set("impl", {
    marks: [
      { id: "a", up: true, quote: "PR #612 올렸어요.", ts: 1000 },
      { id: "b", up: false, reason: "너무 길어요", quote: "세 가지 방법을…", ts: 3000 },
      { id: "c", up: false, quote: "앱을 열어 볼게요.", ts: 2000 },
    ],
  });
});

afterEach(() => {
  vi.useRealTimers();
  act(() => root?.unmount());
  host?.remove();
  document.body.innerHTML = "";
});

describe("the 피드백 tab", () => {
  it("lists the marks newest first with their reason and quote", async () => {
    await mount();
    expect(rows().map((r) => r.querySelector(".feedback-why")?.textContent)).toEqual([
      "너무 길어요",
      "이유 없음",
      "좋아요",
    ]);
    expect(rows()[0].querySelector(".feedback-quote")?.textContent).toBe("세 가지 방법을…");
    expect(rows()[0].querySelector(".feedback-thumb.down")).not.toBeNull();
  });

  it("groups the marks by day under a dated divider", async () => {
    const day = (d: number) => new Date(2026, 11, d, 10).getTime();
    vi.setSystemTime(new Date(2026, 11, 18, 12));
    store.set("impl", {
      marks: [
        { id: "x", up: true, ts: day(18) },
        { id: "y", up: false, reason: "길어요", ts: day(17) },
        { id: "z", up: false, ts: day(16) },
      ],
    });
    await mount();
    expect([...document.querySelectorAll(".feedback-day-head")].map((h) => h.textContent)).toEqual([
      "오늘",
      "어제",
      "12월 16일(수)",
    ]);
  });

  it("shows a picture in the quote as a thumbnail, not as markdown", async () => {
    store.set("impl", {
      marks: [
        { id: "p", up: false, quote: "헤더를 바꿨어요. ![칩](/tmp/chip.png)", ts: 5000 },
        { id: "q", up: false, quote: "끝났어요 ![캡처](/tmp/sho", ts: 4000 },
      ],
    });
    await mount();
    expect(rows()[0].querySelector(".feedback-quote")?.textContent).toBe("헤더를 바꿨어요.");
    expect(rows()[0].querySelector("img.feedback-pic")?.getAttribute("alt")).toBe("칩");
    expect(rows()[1].querySelector(".feedback-quote")?.textContent).toBe("끝났어요 캡처");
    expect(rows()[1].querySelector("img")).toBeNull();
  });

  it("filters by thumb and counts each", async () => {
    await mount();
    const pills = [...document.querySelectorAll(".feedback-tabs button")];
    expect(pills.map((p) => p.getAttribute("aria-label"))).toEqual(["전체 3", "좋아요 1", "아쉬워요 2"]);
    await click(pills[1]);
    expect(rows()).toHaveLength(1);
    await click(pills[2]);
    expect(rows()).toHaveLength(2);
  });

  it("jumps to the reply and removes a mark with an undo", async () => {
    const onJump = await mount();
    await click(rows()[0].querySelector('[aria-label="이동"], .feedback-actions button'));
    expect(onJump).toHaveBeenCalledWith("impl", "b");
    await click(rows()[0].querySelector('[aria-label="피드백 지우기"]'));
    expect(rateCalls).toEqual([["impl", "b", null]]);
    expect(rows()).toHaveLength(2);
    expect(undoSeen).toMatchObject({ agent: "impl", mark: { id: "b" } });
  });

  it("has no way to the reply of a mark whose reply is not in the chat", async () => {
    store.set("impl", { marks: [{ id: "z", up: false, quote: "복사본이에요.", ts: 5000, gone: true }] });
    await mount();
    const buttons = [...rows()[0].querySelectorAll(".feedback-actions button")];
    expect(buttons.map((b) => b.getAttribute("aria-label"))).toEqual(["피드백 지우기"]);
  });

  it("says so when there is none", async () => {
    store.set("impl", { marks: [] });
    await mount();
    expect(document.querySelector(".feedback-pane")?.textContent).toContain("아직 남긴 피드백이 없어요");
  });

  const chips = () => rows().map((r) => r.querySelector(".feedback-state")?.textContent ?? null);

  it("says a rule is waited for only while one may still come", async () => {
    const [a, b, c] = store.get("impl")!.marks;
    store.set("impl", { marks: [a, { ...b, asked: true }, c] });
    await mount();
    // Newest first: b, c, a.
    expect(chips()).toEqual([null, "규칙 대기", "규칙 대기"]);
  });

  it("waits for no rule on a bot on another PC", async () => {
    host = document.createElement("div");
    document.body.appendChild(host);
    root = createRoot(host);
    await act(async () => {
      root?.render(<FeedbackPane open agent={{ ...bot, remote: "team" }} onJump={vi.fn()} />);
    });
    await act(async () => {});
    expect(chips()).toEqual([null, null, null]);
  });

  it("shows a line the daemon writes while the tab is open", async () => {
    vi.useFakeTimers();
    await mount();
    expect(document.body.textContent).not.toContain("세 줄 안으로 답하기");
    const fb = store.get("impl")!;
    store.set("impl", {
      marks: fb.marks,
      lessons: [{ id: "L9", keep: false, text: "세 줄 안으로 답하기", count: 1, last: Date.now() }],
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(REFRESH_MS);
    });
    expect(document.body.textContent).toContain("세 줄 안으로 답하기");
  });
});
