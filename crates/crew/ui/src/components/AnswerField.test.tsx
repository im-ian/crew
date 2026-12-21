/**
 * @vitest-environment happy-dom
 */
import { act, useState, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { ChoiceField } from "../types";
import { AnswerField, fieldReady } from "./AnswerField";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) => translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});
vi.mock("../mobile", () => ({ useMobile: () => false }));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;
let last = "";

function Harness({ field, start = "" }: { field: ChoiceField; start?: string }) {
  const [v, setV] = useState(start);
  last = v;
  return <AnswerField field={field} value={v} labelId="lbl" onChange={setV} />;
}
function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  document.body.innerHTML = "";
  last = "";
});
const q = <T extends Element>(sel: string) => document.querySelector<T>(sel);
const key = (el: Element | null, k: string) =>
  act(() => {
    el?.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true }));
  });
function type(input: HTMLInputElement | null, value: string) {
  const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
  act(() => {
    set?.call(input, value);
    input?.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

describe("datetime clock label", () => {
  const field: ChoiceField = { id: "w", label: "언제로 할까요?", kind: "datetime" };
  const agent = navigator.userAgent;
  afterEach(() => {
    Object.defineProperty(navigator, "userAgent", { value: agent, configurable: true });
    delete window.__CREW_WEB__;
  });
  it("says this PC's time on the Windows app", () => {
    Object.defineProperty(navigator, "userAgent", {
      value: "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
      configurable: true,
    });
    mount(<Harness field={field} start="2026-12-21T15:00:00+09:00" />);
    expect(q(".answer-say")?.textContent).toBe("이 PC 시간");
  });
  it("says this Mac's time on the Mac app", () => {
    Object.defineProperty(navigator, "userAgent", {
      value: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)",
      configurable: true,
    });
    mount(<Harness field={field} start="2026-12-21T15:00:00+09:00" />);
    expect(q(".answer-say")?.textContent).toBe("이 Mac 시간");
  });
  it("says this phone's time on the phone even when the agent string mentions Windows", () => {
    window.__CREW_WEB__ = true;
    Object.defineProperty(navigator, "userAgent", {
      value: "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
      configurable: true,
    });
    mount(<Harness field={field} start="2026-12-21T15:00:00+09:00" />);
    expect(q(".answer-say")?.textContent).toBe("이 휴대폰 시간");
  });
});

describe("date", () => {
  const field: ChoiceField = { id: "d", label: "출발일", kind: "date", min: "2026-12-01", max: "2026-12-31" };
  it("opens Crew's calendar, not the browser's, and picks a day", () => {
    mount(<Harness field={field} start="2026-12-20" />);
    expect(q("input[type=date]")).toBeNull();
    expect(q(".answer-trigger")?.textContent).toContain("2026년 12월 20일 (일)");
    act(() => q<HTMLButtonElement>(".answer-trigger")?.click());
    expect(q(".cal-head b")?.textContent).toBe("2026년 12월");
    act(() => q<HTMLButtonElement>('[aria-label="2026년 12월 24일 목요일"]')?.click());
    expect(last).toBe("2026-12-24");
    expect(q(".picker-layer")).toBeNull();
  });
  it("dims days outside its bounds and moves by keyboard", () => {
    mount(<Harness field={field} start="2026-12-20" />);
    act(() => q<HTMLButtonElement>(".answer-trigger")?.click());
    expect(q<HTMLButtonElement>('[aria-label="2026년 11월 30일 월요일"]')?.disabled).toBe(true);
    const grid = q(".cal-grid");
    key(grid, "ArrowRight");
    key(grid, "ArrowDown");
    key(grid, "Enter");
    expect(last).toBe("2026-12-28");
  });
  it("closes on Escape", () => {
    mount(<Harness field={field} />);
    act(() => q<HTMLButtonElement>(".answer-trigger")?.click());
    expect(q(".picker-layer")).not.toBeNull();
    key(document.body, "Escape");
    expect(q(".picker-layer")).toBeNull();
  });
});

describe("daterange", () => {
  it("picks a start and an end on the same calendar and says the nights", () => {
    mount(<Harness field={{ id: "r", label: "기간", kind: "daterange", min: "2026-12-01", max: "2026-12-31" }} />);
    act(() => q<HTMLButtonElement>(".answer-trigger")?.click());
    act(() => q<HTMLButtonElement>('[aria-label="2026년 12월 24일 목요일"]')?.click());
    act(() => q<HTMLButtonElement>('[aria-label="2026년 12월 27일 일요일"]')?.click());
    expect(last).toBe("2026-12-24/2026-12-27");
    expect(q(".cal-sum")?.textContent).toBe("12월 24일 (목) – 12월 27일 (일) · 3박 4일");
    expect(document.querySelectorAll(".cal-day.is-mid")).toHaveLength(2);
  });
  it("starts again when the end is before the start", () => {
    mount(<Harness field={{ id: "r", label: "기간", kind: "daterange" }} start="2026-12-24/" />);
    act(() => q<HTMLButtonElement>(".answer-trigger")?.click());
    act(() => q<HTMLButtonElement>('[aria-label="2026년 12월 20일 일요일"]')?.click());
    expect(last).toBe("2026-12-20/");
  });
});

describe("time", () => {
  it("takes the columns, and a typed time", () => {
    mount(<Harness field={{ id: "t", label: "시각", kind: "time", step: 15 }} start="09:00" />);
    act(() => q<HTMLButtonElement>(".answer-trigger")?.click());
    const cols = document.querySelectorAll(".time-col");
    expect([...cols[2].querySelectorAll("button")].map((b) => b.textContent)).toEqual(["00", "15", "30", "45"]);
    act(() => (cols[0].querySelectorAll("button")[1] as HTMLButtonElement).click());
    expect(last).toBe("21:00");
    const box = q<HTMLInputElement>(".time-type");
    type(box, "오후 4:30");
    act(() => box?.dispatchEvent(new FocusEvent("focusout", { bubbles: true })));
    expect(last).toBe("16:30");
  });
});

describe("number", () => {
  const field: ChoiceField = { id: "n", label: "인원", kind: "number", min: "1", max: "10", unit: "명" };
  it("steps inside its bounds and says when it is out", () => {
    mount(<Harness field={field} start="9" />);
    act(() => q<HTMLButtonElement>('[aria-label="더하기"]')?.click());
    expect(last).toBe("10");
    expect(q<HTMLButtonElement>('[aria-label="더하기"]')?.disabled).toBe(true);
    type(q<HTMLInputElement>(".answer-num input"), "42");
    expect(q(".answer-say")?.textContent).toBe("1~10명 사이의 값이어야 해요.");
    expect(fieldReady(field, "42")).toBe(false);
    expect(fieldReady(field, "4")).toBe(true);
  });
});

describe("slider", () => {
  it("is Crew's slider, moved by keys", () => {
    mount(<Harness field={{ id: "s", label: "속도", kind: "slider", min: "0", max: "100", step: 25, unit: "%", left: "느리게", right: "빠르게", ticks: true }} start="50" />);
    expect(q("input[type=range]")).toBeNull();
    const thumb = q('[role="slider"]');
    expect(thumb?.getAttribute("aria-valuenow")).toBe("50");
    key(thumb, "ArrowRight");
    expect(last).toBe("75");
    key(thumb, "Home");
    expect(last).toBe("0");
    expect(document.querySelectorAll(".answer-ticks i")).toHaveLength(5);
    expect(q(".answer-slider-ends")?.textContent).toBe("느리게빠르게");
  });
});

describe("url and email", () => {
  it("says what is wrong once the field is left", () => {
    mount(<Harness field={{ id: "u", label: "주소", kind: "url" }} />);
    const box = q<HTMLInputElement>(".answer-line");
    type(box, "jthefloor.co");
    expect(q(".answer-say")).toBeNull();
    act(() => box?.dispatchEvent(new FocusEvent("focusout", { bubbles: true })));
    expect(q(".answer-say")?.textContent).toBe("https://로 시작하는 주소여야 해요.");
    expect(fieldReady({ id: "e", label: "e", kind: "email" }, "a@b")).toBe(false);
  });
});
