/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { Avatar } from "./Avatar";
import { HeldStrip } from "./HeldStrip";
import { RestSendDialog } from "./RestSendDialog";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
});

const click = (el: Element | null | undefined) =>
  act(() => {
    el?.dispatchEvent(new MouseEvent("click", { bubbles: true }));
  });

describe("an asleep avatar", () => {
  it("wears the exited bot's face, goes translucent, and has no status dot", () => {
    mount(<Avatar id="b" name="b" status="idle" badge="idle" asleep />);
    const avatar = document.querySelector(".avatar");
    expect(avatar?.classList.contains("is-asleep")).toBe(true);
    expect(avatar?.querySelector("svg.avatar-face")?.classList.contains("is-exited")).toBe(true);
    expect(avatar?.querySelector(".badge")).toBeNull();
  });

  it("is the usual idle face when the bot is not asleep", () => {
    mount(<Avatar id="b" name="b" status="idle" badge="idle" />);
    const avatar = document.querySelector(".avatar");
    expect(avatar?.classList.contains("is-asleep")).toBe(false);
    expect(avatar?.querySelector("svg.avatar-face")?.classList.contains("is-idle")).toBe(true);
  });

  it("is told from a bot that exited by what is around it: an exited bot keeps its dot", () => {
    mount(<Avatar id="b" name="b" status="exited" badge="exited" />);
    expect(document.querySelector(".avatar")?.classList.contains("is-asleep")).toBe(false);
    expect(document.querySelector(".avatar .badge.exited")).not.toBeNull();
  });
});

describe("the lines held for a sleeping bot", () => {
  const lines = [
    { id: "u-1", text: "첫 번째 줄", at: 1 },
    { id: "u-2", text: "두 번째 줄", at: 2 },
  ];

  it("lists each one, and takes one back by its id", () => {
    const onCancel = vi.fn();
    mount(<HeldStrip lines={lines} onCancel={onCancel} />);
    expect(document.querySelector(".held-title")?.textContent).toBe("풀리면 전달돼요.");
    const rows = [...document.querySelectorAll(".held-line")];
    expect(rows.map((r) => r.querySelector(".held-text")?.textContent)).toEqual(["첫 번째 줄", "두 번째 줄"]);
    click(rows[1].querySelector("button"));
    expect(onCancel).toHaveBeenCalledWith("u-2");
    expect(onCancel).toHaveBeenCalledTimes(1);
  });

  it("is not there when nothing is held", () => {
    mount(<HeldStrip lines={[]} onCancel={() => {}} />);
    expect(document.querySelector(".held-strip")).toBeNull();
  });
});

describe("the question about a line for a sleeping bot", () => {
  const ask = { agent: "b", asleep: { cli: "grok", until: Math.floor(Date.now() / 1000) + 3600 } };
  const buttons = () => [...document.querySelectorAll<HTMLButtonElement>(".modal button")];
  const named = (label: string) => buttons().find((b) => b.textContent === label);

  it("asks, and gives the three answers", () => {
    const onAnswer = vi.fn();
    mount(<RestSendDialog ask={ask} onAnswer={onAnswer} />);
    expect(document.querySelector(".modal")?.classList.contains("open")).toBe(true);
    expect(document.querySelector(".dialog")?.textContent).toMatch(/grok 한도가 .+에 풀려요\. 풀리면 전달해 둘까요\?/);
    click(named("풀리면 전달"));
    click(named("지금 보내기"));
    click(named("취소"));
    expect(onAnswer.mock.calls.map((c) => c[0])).toEqual(["later", "now", "cancel"]);
  });

  it("closing it is taking the line back", () => {
    const onAnswer = vi.fn();
    mount(<RestSendDialog ask={ask} onAnswer={onAnswer} />);
    act(() => {
      document.querySelector(".modal")?.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
    });
    expect(onAnswer).toHaveBeenCalledWith("cancel");
  });

  it("is shut while nothing is being asked", () => {
    mount(<RestSendDialog ask={null} onAnswer={() => {}} />);
    expect(document.querySelector(".modal")?.classList.contains("open")).toBe(false);
  });
});
