/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { BotFeedback } from "../api";
import { translate } from "../i18n";
import { resetFeedbackStore, useBotFeedback, setBotFeedback } from "../feedbackStore";
import { FeedbackLessons } from "./FeedbackLessons";

const { calls, reply } = vi.hoisted(() => ({
  calls: [] as unknown[][],
  reply: { fb: { marks: [] } as BotFeedback },
}));

vi.mock("../api", () => {
  const op = (name: string) => async (...args: unknown[]) => {
    calls.push([name, ...args]);
    return reply.fb;
  };
  return {
    api: {
      feedbackGet: async () => reply.fb,
      feedbackLessonPut: op("put"),
      feedbackLessonPin: op("pin"),
      feedbackLessonRemove: op("remove"),
      feedbackLessonRestore: op("restore"),
      feedbackReads: async () => "# Feedback lessons\n- Avoid: 결론 먼저 (×3)",
    },
  };
});

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

function Live() {
  const fb = useBotFeedback("impl");
  return <FeedbackLessons agent="impl" fb={fb} open />;
}

const FB: BotFeedback = {
  marks: [],
  lessons: [
    { id: "a", keep: false, text: "결론 먼저, 3줄 안에", count: 3, last: 1 },
    { id: "b", keep: true, text: "PR 번호를 알린다", count: 5, last: 2, pinned: true },
    { id: "w", keep: true, text: "아직 모이는 중", count: 2, last: 3 },
    { id: "d", keep: false, text: "빠진 줄", count: 1, last: 4, dropped: true },
  ],
};

async function mount() {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    setBotFeedback("impl", FB);
    root?.render(<Live />);
  });
  await act(async () => {});
}
async function click(el: Element | null | undefined) {
  await act(async () => (el as HTMLElement).click());
  await act(async () => {});
}
async function type(el: HTMLTextAreaElement, value: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(el, value);
    el.dispatchEvent(new Event("input", { bubbles: true }));
  });
}
const rows = () => [...document.querySelectorAll(".lessons > .lessons-list > .lesson-row")];

beforeEach(() => {
  calls.length = 0;
  reply.fb = FB;
  act(() => resetFeedbackStore());
});
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  document.body.innerHTML = "";
});

describe("the lessons the bot reads", () => {
  it("says so when the daemon refuses a change", async () => {
    await mount();
    const { api } = await import("../api");
    const pin = api.feedbackLessonPin;
    api.feedbackLessonPin = async () => {
      throw "too many pins";
    };
    await click(rows()[1].querySelector('[aria-label="고정"]'));
    expect(document.querySelector('.lessons [role="alert"]')?.textContent).toContain("바꾸지 못했어요");
    api.feedbackLessonPin = pin;
  });

  it("keeps what was written when a secret's value refuses the save", async () => {
    await mount();
    const { api } = await import("../api");
    const put = api.feedbackLessonPut;
    api.feedbackLessonPut = async () => {
      throw "secret-in-text:API_KEY";
    };
    await click(document.querySelector(".lessons-add"));
    await type(document.querySelector<HTMLTextAreaElement>(".lesson-text-in")!, "키는 fake-value");
    await click(document.querySelector(".lesson-edit .primary"));
    expect(document.querySelector('.lessons [role="alert"]')?.textContent).toContain("시크릿 API_KEY의 값");
    expect(document.querySelector<HTMLTextAreaElement>(".lesson-text-in")?.value).toBe("키는 fake-value");
    api.feedbackLessonPut = put;
    await click(document.querySelector(".lesson-edit .primary"));
    expect(document.querySelector('.lessons [role="alert"]')).toBeNull();
    expect(document.querySelector(".lesson-text-in")).toBeNull();
  });

  it("lists the lines it reads, pinned first, and leaves out waiting and dropped ones", async () => {
    await mount();
    expect(rows().map((r) => r.querySelector(".lesson-text")?.textContent)).toEqual([
      "PR 번호를 알린다",
      "결론 먼저, 3줄 안에",
    ]);
    expect(rows()[0].querySelector(".lesson-kind")?.textContent).toBe("유지");
    expect(document.querySelector(".lessons-meter")?.textContent).toContain("2 / 8줄");
    expect(document.querySelector(".lessons-dropped summary")?.textContent).toBe("빠진 규칙 1개");
    expect(document.querySelector(".lessons-reads-box")?.textContent).toContain("# Feedback lessons");
  });

  it("pins, asks before removing, and brings back a line", async () => {
    await mount();
    await click(rows()[1].querySelector('[aria-label="고정"]'));
    await click(rows()[1].querySelector('[aria-label="지우기"]'));
    const asked = () => document.querySelector(".confirm-over .dialog");
    expect(asked()?.textContent).toContain("규칙을 삭제할까요?");
    expect(asked()?.textContent).toContain("결론 먼저, 3줄 안에");
    expect(calls.map((c) => c[0])).toEqual(["pin"]);
    await click(asked()?.querySelector("button.ghost"));
    expect(asked()).toBeNull();
    await click(rows()[1].querySelector('[aria-label="지우기"]'));
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    });
    expect(asked()).toBeNull();
    expect(calls.map((c) => c[0])).toEqual(["pin"]);
    await click(rows()[1].querySelector('[aria-label="지우기"]'));
    await click(asked()?.querySelector("button.danger"));
    await click(document.querySelector('.lessons-dropped [aria-label="다시 올리기"]'));
    expect(calls).toEqual([
      ["pin", "impl", "a", true],
      ["remove", "impl", "a"],
      ["restore", "impl", "d"],
    ]);
  });

  it("stops pinning at three", async () => {
    reply.fb = {
      marks: [],
      lessons: ["p1", "p2", "p3"].map((id) => ({ id, keep: false, text: id, count: 1, last: 0, pinned: true })).concat([
        { id: "x", keep: false, text: "x", count: 1, last: 0, pinned: false },
      ]),
    };
    host = document.createElement("div");
    document.body.appendChild(host);
    root = createRoot(host);
    await act(async () => {
      setBotFeedback("impl", reply.fb);
      root?.render(<Live />);
    });
    const pin = rows()[3].querySelector<HTMLButtonElement>(".lesson-pin")!;
    expect(pin.disabled).toBe(true);
    expect(pin.title).toBe("고정은 3줄까지예요.");
  });

  it("edits a line in place and writes a new one", async () => {
    await mount();
    await click(rows()[1].querySelector('[aria-label="고치기"]'));
    const box = document.querySelector<HTMLTextAreaElement>(".lesson-text-in")!;
    expect(box.value).toBe("결론 먼저, 3줄 안에");
    expect(box.maxLength).toBe(80);
    await type(box, "결론 먼저, 두 줄 안에");
    await click(document.querySelector(".lesson-edit .primary"));
    expect(calls[0]).toEqual(["put", "impl", "a", "결론 먼저, 두 줄 안에", false]);

    await click(document.querySelector(".lessons-add"));
    const fresh = document.querySelector<HTMLTextAreaElement>(".lesson-text-in")!;
    await click(document.querySelectorAll('.lesson-kind-seg [role="radio"]')[0]);
    await type(fresh, "테스트 수를 함께 적는다");
    await click(document.querySelector(".lesson-edit .primary"));
    expect(calls[1]).toEqual(["put", "impl", null, "테스트 수를 함께 적는다", true]);
  });
});
