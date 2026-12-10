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

function moving(to: string | null, newGroup = false) {
  const onCancel = vi.fn();
  const onConfirm = vi.fn();
  mount(
    <ConfirmDialog
      open
      kind="move-lead"
      movingLead={{ bot: "설계자", from: "Crew", to, newGroup }}
      onCancel={onCancel}
      onConfirm={onConfirm}
    />,
  );
  return { onCancel, onConfirm };
}

describe("the confirm window for moving a group's lead", () => {
  it("says the group it leaves has no lead", () => {
    moving("Ops");
    const text = document.body.textContent ?? "";
    expect(text).toContain("대표 봇을 옮길까요?");
    expect(text).toContain("설계자 봇은 Crew 그룹의 대표예요. Ops 그룹으로 옮기면 Crew 그룹은 대표가 없어져요.");
    expect(document.querySelector("input[type=checkbox]")).toBeNull();
  });

  it("says so for a bot taken out of its group, or into a new one", () => {
    moving(null);
    expect(document.body.textContent).toContain("그룹에서 빼면 Crew 그룹은 대표가 없어져요.");
    expect(button("빼기")).toBeTruthy();
    act(() => root?.unmount());
    document.body.innerHTML = "";
    moving(null, true);
    expect(document.body.textContent).toContain("새 그룹으로 옮기면 Crew 그룹은 대표가 없어져요.");
    expect(button("옮기기")).toBeTruthy();
  });

  it("moves only on yes; cancel does nothing else", () => {
    const { onCancel, onConfirm } = moving("Ops");
    click(button("취소"));
    expect(onCancel).toHaveBeenCalledTimes(1);
    expect(onConfirm).not.toHaveBeenCalled();
    click(button("옮기기"));
    expect(onConfirm).toHaveBeenCalledTimes(1);
  });

  it("has the English words too", () => {
    expect(translate("en", "confirm.moveLead.bodyTo", { bot: "Lead", from: "Crew", to: "Ops" })).toBe(
      "Lead leads Crew. Move it to Ops and Crew has no lead. You can pick one again with Make group lead in a bot's menu.",
    );
  });
});
