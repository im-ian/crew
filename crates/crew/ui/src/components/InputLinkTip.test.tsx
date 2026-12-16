/**
 * @vitest-environment happy-dom
 */
import { act, useRef } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { linkEl } from "../inputLinks";
import { useInputLinkTip } from "./InputLinkTip";
import { serializeEditor } from "./mentionEditor";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) => translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

const calls = vi.hoisted(() => ({ openUrl: vi.fn() }));
vi.mock("../api", () => ({ api: { openUrl: (url: string) => calls.openUrl(url) } }));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;
let inputs = 0;
let sends = 0;

// Like the composer: the popover is drawn inside the form that sends the message.
function Box() {
  const ref = useRef<HTMLDivElement>(null);
  const tip = useInputLinkTip(ref);
  return (
    <form onSubmit={(e) => { e.preventDefault(); sends++; }}>
      <div ref={ref} id="box" contentEditable suppressContentEditableWarning onInput={() => inputs++} />
      {tip}
    </form>
  );
}

const box = () => document.getElementById("box")!;
const link = () => box().querySelector<HTMLElement>("[data-link]")!;
const pop = () => document.querySelector<HTMLElement>(".input-link-pop");
// The three actions are icons, so a button is found by its name, not its words.
const button = (name: string) => [...document.querySelectorAll<HTMLButtonElement>(".input-link-pop button")].find((b) => (b.getAttribute("aria-label") ?? b.textContent) === name)!;

async function mount() {
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  await act(async () => root?.render(<Box />));
  box().append("먼저 ", linkEl("가이드", "https://docs.example.com/guide"), " 읽어 주세요");
}

beforeEach(() => {
  inputs = 0;
  sends = 0;
});
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  document.body.innerHTML = "";
  vi.clearAllMocks();
});

describe("the popover of a link in a typed box", () => {
  it("shows the address and what can be done with it when the pointer rests on the link", async () => {
    await mount();
    expect(pop()).toBeNull();
    await act(async () => link().dispatchEvent(new MouseEvent("mouseover", { bubbles: true })));
    expect(pop()?.querySelector(".input-link-url")?.textContent).toBe("https://docs.example.com/guide");
    const tools = [...pop()!.querySelectorAll<HTMLButtonElement>(".input-link-tools button")];
    expect(tools.map((b) => b.getAttribute("aria-label"))).toEqual(["링크 열기", "주소 고치기", "링크 해제"]);
    // The mouse gets the same words as a tooltip; the icon alone says nothing.
    expect(tools.map((b) => b.title)).toEqual(["링크 열기", "주소 고치기", "링크 해제"]);
    expect(tools.every((b) => b.querySelector("svg") && !b.textContent)).toBe(true);
  });

  it("shows on a tap and stays until something else is touched", async () => {
    await mount();
    await act(async () => link().click());
    await act(async () => link().dispatchEvent(new MouseEvent("mouseout", { bubbles: true })));
    expect(pop()).not.toBeNull();
    await act(async () => document.body.dispatchEvent(new Event("pointerdown", { bubbles: true })));
    expect(pop()).toBeNull();
  });

  it("opens the link", async () => {
    await mount();
    await act(async () => link().click());
    await act(async () => button("링크 열기").click());
    expect(calls.openUrl).toHaveBeenCalledWith("https://docs.example.com/guide");
    expect(pop()).toBeNull();
  });

  it("takes the link off and leaves its words", async () => {
    await mount();
    await act(async () => link().click());
    await act(async () => button("링크 해제").click());
    expect(box().querySelector("[data-link]")).toBeNull();
    expect(serializeEditor(box())).toBe("먼저 가이드 읽어 주세요");
    expect(inputs).toBe(1);
  });

  it("changes the address, and says what it will take when the new one is not an address", async () => {
    await mount();
    await act(async () => link().click());
    await act(async () => button("주소 고치기").click());
    const field = document.querySelector<HTMLInputElement>(".input-link-field")!;
    expect(field.value).toBe("https://docs.example.com/guide");
    const type = async (value: string) =>
      act(async () => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(field, value);
        field.dispatchEvent(new Event("input", { bubbles: true }));
      });
    // Enter in the field, or the button, submits the form.
    const submit = () => act(async () => document.querySelector(".input-link-edit")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })));
    expect(button("적용").type).toBe("submit");
    await type("javascript:alert(1)");
    await submit();
    expect(document.querySelector("[role=alert]")?.textContent).toBe("http, https 또는 mailto로 시작하는 주소를 넣어 주세요.");
    expect(link().dataset.link).toBe("https://docs.example.com/guide");

    await type("https://docs.example.com/new");
    await submit();
    expect(link().dataset.link).toBe("https://docs.example.com/new");
    expect(serializeEditor(box())).toBe("먼저 [가이드](https://docs.example.com/new) 읽어 주세요");
    expect(pop()).toBeNull();
    expect(inputs).toBe(1);
    // Applying an address must not send the message the box sits in.
    expect(sends).toBe(0);
  });

  it("opens above the link, and under it only when there is no room above", async () => {
    await mount();
    const at = (top: number) => {
      link().getBoundingClientRect = () => ({ top, bottom: top + 20, left: 40, right: 120, width: 80, height: 20, x: 40, y: top, toJSON() {} }) as DOMRect;
    };
    at(600);
    await act(async () => link().click());
    expect(pop()!.style.bottom).toBe(`${window.innerHeight - 600 + 6}px`);
    expect(pop()!.style.top).toBe("");
    await act(async () => document.dispatchEvent(new Event("pointerdown", { bubbles: true })));
    expect(pop()).toBeNull();

    at(40);
    await act(async () => link().click());
    expect(pop()!.style.top).toBe("66px");
    expect(pop()!.style.bottom).toBe("");
  });

  it("goes when the box is typed in", async () => {
    await mount();
    await act(async () => link().click());
    await act(async () => box().dispatchEvent(new Event("input", { bubbles: true })));
    expect(pop()).toBeNull();
  });
});

describe("the link texts", () => {
  it("are whole phrases in both languages", () => {
    for (const locale of ["ko", "en"] as const) {
      for (const key of ["inputLink.open", "inputLink.edit", "inputLink.remove", "inputLink.address", "inputLink.apply", "inputLink.cancel", "inputLink.invalid", "inputLink.label"] as const) {
        expect(translate(locale, key).length, `${locale} ${key}`).toBeGreaterThan(1);
      }
    }
    expect(translate("en", "inputLink.remove")).toBe("Remove link");
  });
});
