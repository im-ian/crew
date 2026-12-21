/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { Template } from "../templates";
import { TemplatesHost } from "./TemplatesHost";

const { calls } = vi.hoisted(() => ({ calls: [] as unknown[][] }));

const mine: Template = {
  id: "t1",
  name: "리뷰 팀",
  description: "",
  bots: [],
  lead: null,
  memory: "",
  worktree: false,
  builtin: false,
};
const builtin: Template = { ...mine, id: "crew", name: "개발", builtin: true };

vi.mock("../api", () => ({
  api: {
    listTemplates: async () => {
      calls.push(["list"]);
      return [builtin, mine];
    },
    removeTemplate: async (id: string) => {
      calls.push(["remove", id]);
    },
    saveTemplate: async () => {
      calls.push(["save"]);
    },
    getGroupMemory: async () => "",
  },
}));

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;
const onClose = vi.fn();

async function mount() {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(
      <TemplatesHost open onClose={onClose} groups={[]} agents={[]} currentGroupId={null} onError={() => {}} />,
    );
  });
  await act(async () => {});
}

function asked() {
  return document.querySelector(".confirm-over .dialog");
}

beforeEach(() => {
  calls.length = 0;
  onClose.mockClear();
});
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  document.body.innerHTML = "";
});

describe("deleting a template", () => {
  it("asks first, and Escape or Cancel leaves it", async () => {
    await mount();
    const remove = () => document.querySelector<HTMLButtonElement>('[aria-label="템플릿 지우기"]');
    expect(remove()).not.toBeNull();
    expect(document.querySelectorAll('[aria-label="템플릿 지우기"]')).toHaveLength(1);
    await act(async () => remove()?.click());
    expect(asked()?.textContent).toContain("템플릿을 삭제할까요?");
    expect(asked()?.textContent).toContain("리뷰 팀");
    expect(calls.filter((c) => c[0] === "remove")).toEqual([]);
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    });
    expect(asked()).toBeNull();
    expect(onClose).not.toHaveBeenCalled();
    expect(document.body.textContent).toContain("리뷰 팀");
    await act(async () => remove()?.click());
    await act(async () => asked()?.querySelector<HTMLButtonElement>("button.ghost")?.click());
    expect(asked()).toBeNull();
    expect(calls.filter((c) => c[0] === "remove")).toEqual([]);
    await act(async () => remove()?.click());
    await act(async () => asked()?.querySelector<HTMLButtonElement>("button.danger")?.click());
    await act(async () => {});
    expect(calls.filter((c) => c[0] === "remove")).toEqual([["remove", "t1"]]);
  });
});
