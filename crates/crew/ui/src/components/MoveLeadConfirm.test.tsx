/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { ConfirmDialog } from "./ConfirmDialog";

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

const button = (label: string) =>
  [...document.querySelectorAll("button")].find((b) => b.textContent?.trim() === label);
const click = (el: Element | undefined) => {
  if (!el) throw new Error("nothing to click");
  act(() => {
    el.dispatchEvent(new MouseEvent("click", { bubbles: true }));
  });
};

function moving(bot: string, from = "Crew") {
  const onCancel = vi.fn();
  const onConfirm = vi.fn();
  mount(
    <ConfirmDialog
      open
      kind="move-lead"
      movingLead={{ bot, from }}
      onCancel={onCancel}
      onConfirm={onConfirm}
    />,
  );
  return { onCancel, onConfirm };
}

describe("the confirm window for moving a group's lead", () => {
  it("asks once more, with the particle the name takes", () => {
    moving("설계자");
    const paras = [...document.querySelectorAll("p")].map((p) => p.textContent);
    expect(paras).toEqual(["설계자는 Crew의 대표 봇이에요. 정말 옮길까요?", "옮기면 Crew의 대표는 비어요."]);
    expect(document.querySelector("input[type=checkbox]")).toBeNull();
    act(() => root?.unmount());
    document.body.innerHTML = "";
    moving("디자인팀", "Ops");
    expect(document.body.textContent).toContain("디자인팀은 Ops의 대표 봇이에요. 정말 옮길까요?");
  });

  it("moves only on yes; cancel does nothing else", () => {
    const { onCancel, onConfirm } = moving("설계자");
    click(button("취소"));
    expect(onCancel).toHaveBeenCalledTimes(1);
    expect(onConfirm).not.toHaveBeenCalled();
    click(button("옮기기"));
    expect(onConfirm).toHaveBeenCalledTimes(1);
  });

  it("has the English words too", () => {
    expect(translate("en", "confirm.moveLead.body", { bot: "Lead", group: "Crew" })).toBe(
      "Lead is the lead of Crew. Move it anyway?",
    );
    expect(translate("en", "confirm.moveLead.note", { group: "Crew" })).toBe("Crew will be left without a lead.");
  });
});
