/**
 * @vitest-environment happy-dom
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { EN, KO } from "../locales";
import { NewGroupModal, type NewGroup } from "./NewGroupModal";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

vi.mock("../api", () => ({
  api: {
    listModels: vi.fn(async (cli: string) => ({
      installed: true,
      models: cli === "claude" ? ["opus", "sonnet"] : [],
      default: cli === "claude" ? "opus" : null,
    })),
  },
}));

const phone = { on: false };
window.matchMedia = ((q: string) => ({
  matches: phone.on && q.includes("max-width: 640px"),
  media: q,
  addEventListener() {},
  removeEventListener() {},
})) as never;

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

beforeEach(() => {
  localStorage.setItem("crew.bot-default", JSON.stringify({ cli: "claude", model: "opus", effort: "high", cmd: "" }));
  phone.on = false;
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  localStorage.clear();
});

function type(id: string, value: string) {
  const input = document.getElementById(id);
  if (!(input instanceof HTMLInputElement) && !(input instanceof HTMLTextAreaElement)) throw new Error(`no field ${id}`);
  const proto = input instanceof HTMLInputElement ? HTMLInputElement.prototype : HTMLTextAreaElement.prototype;
  const set = Object.getOwnPropertyDescriptor(proto, "value")?.set;
  act(() => {
    set?.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

const value = (id: string) => (document.getElementById(id) as HTMLInputElement).value;
const button = (text: string) => {
  const b = [...document.querySelectorAll("button")].find((x) => x.textContent === text);
  if (!(b instanceof HTMLButtonElement)) throw new Error(`no ${text} button`);
  return b;
};
const tick = () => act(async () => void (await new Promise((r) => setTimeout(r, 0))));

function open(onCreate = vi.fn(async (_g: NewGroup): Promise<string | null> => null)) {
  mount(<NewGroupModal open onClose={() => {}} onPickFolder={async () => "/Users/me/app-launch"} onCreate={onCreate} />);
  return onCreate;
}

describe("the New group dialog", () => {
  it("has no template field: a template is picked in the lead's first steps", () => {
    open();
    expect(document.getElementById("new-group-template")).toBeNull();
    expect(document.body.textContent).not.toContain(translate("ko", "newGroup.template"));
    expect(document.querySelector(".tpl-select")).toBeNull();
  });

  it("shows the New bot form for the lead: face, name, AI with its model and effort", async () => {
    open();
    await tick();
    const lead = document.querySelector(".ng-lead")!;
    expect(lead.querySelector(".set-group-title")?.textContent).toContain("대표 봇");
    expect(lead.querySelector('button[aria-label="' + translate("ko", "face.avatar") + '"]')).not.toBeNull();
    expect(lead.querySelector(".lead-tag")?.textContent).toBe("대표");
    expect(lead.querySelector(".lead-hero-star")).not.toBeNull();
    expect(document.getElementById("new-group-lead-name")).toBeInstanceOf(HTMLInputElement);
    const ai = lead.querySelector(".model-pick-hit")!.textContent ?? "";
    expect(ai).toContain("Claude");
    expect(ai).toContain("opus");
    expect(ai).toContain("high");
  });

  it("names the lead after the group until the user names it", () => {
    open();
    expect(value("new-group-lead-name")).toBe("");
    type("new-group-name", "앱 출시");
    expect(value("new-group-lead-name")).toBe("앱 출시 대표");
    expect(document.querySelector(".lead-hero-label")?.textContent).toBe("앱 출시 대표");
    type("new-group-name", "앱 출시 2");
    expect(value("new-group-lead-name")).toBe("앱 출시 2 대표");
    type("new-group-lead-name", "출시 반장");
    type("new-group-name", "다른 이름");
    expect(value("new-group-lead-name")).toBe("출시 반장");
  });

  it("follows a folder's name into the group and the lead", async () => {
    open();
    await act(async () => button("폴더 선택").click());
    await tick();
    expect(value("new-group-name")).toBe("app-launch");
    expect(value("new-group-lead-name")).toBe("app-launch 대표");
  });

  it("explains the lead in a popover from the ? beside its title, not in a band", () => {
    open();
    const text = translate("ko", "lead.helpText");
    expect(document.body.textContent).not.toContain(text);
    expect(document.body.textContent).not.toContain("팀원을 꾸리고 이 그룹의 일을 나눠 맡겨요");
    const help = document.querySelector(".ng-lead-title .help-tip-hit") as HTMLButtonElement;
    expect(help.getAttribute("aria-label")).toBe(translate("ko", "lead.help"));
    expect(help.getAttribute("aria-expanded")).toBe("false");
    act(() => help.click());
    const card = document.querySelector('[role="note"]');
    expect(card?.textContent).toBe(text);
    expect(help.getAttribute("aria-expanded")).toBe("true");
    expect(help.getAttribute("aria-controls")).toBe(card?.id);
    // A second click (or tap) puts it away.
    act(() => help.click());
    expect(document.querySelector('[role="note"]')).toBeNull();
  });

  it("closes the popover on Escape without closing the dialog, and on a click elsewhere", async () => {
    const onClose = vi.fn();
    mount(<NewGroupModal open onClose={onClose} onPickFolder={async () => null} onCreate={async () => null} />);
    const help = document.querySelector(".help-tip-hit") as HTMLButtonElement;
    act(() => help.click());
    await tick();
    act(() => {
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    });
    expect(document.querySelector('[role="note"]')).toBeNull();
    act(() => help.click());
    await tick();
    act(() => {
      document.getElementById("new-group-name")!.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
    });
    expect(document.querySelector('[role="note"]')).toBeNull();
    expect(onClose).not.toHaveBeenCalled();
  });

  it("puts the lead first on a phone, on screen and in the reading order", () => {
    phone.on = true;
    open();
    const boxes = [...document.querySelectorAll(".ng-cols > section")].map((x) => x.className);
    expect(boxes[0]).toContain("ng-lead");
    expect(boxes[1]).toContain("ng-group");
  });

  it("keeps the group first on a computer", () => {
    open();
    const boxes = [...document.querySelectorAll(".ng-cols > section")].map((x) => x.className);
    expect(boxes[0]).toContain("ng-group");
  });

  it("opens the popover on a phone tap too", async () => {
    phone.on = true;
    open();
    const help = document.querySelector(".help-tip-hit") as HTMLButtonElement;
    act(() => help.click());
    expect(document.querySelector('[role="note"]')?.textContent).toBe(translate("ko", "lead.helpText"));
  });

  it("makes the group and its lead in one call, with the folder, worktree choice and notes", async () => {
    const onCreate = open();
    type("new-group-name", "앱 출시");
    await act(async () => button("폴더 선택").click());
    await tick();
    type("new-group-name", "앱 출시");
    act(() => (document.getElementById("new-group-worktree") as HTMLInputElement).click());
    type("new-group-memory", "규칙: 한국어");
    await act(async () => button("그룹 만들기").click());
    await tick();
    expect(onCreate).toHaveBeenCalledOnce();
    const made = onCreate.mock.calls[0][0];
    expect(made).toMatchObject({ name: "앱 출시", path: "/Users/me/app-launch", memory: "규칙: 한국어", worktree: false });
    expect(made.lead).toMatchObject({ name: "앱 출시 대표", cli: "claude", model: "opus", effort: "high", cmd: null });
    expect(made.lead.shape).toBeTruthy();
    expect(made.lead.color).toBeTruthy();
  });

  it("waits for a group name, and asks for the lead's name when it was cleared", async () => {
    const onCreate = open();
    expect(button("그룹 만들기").disabled).toBe(true);
    type("new-group-name", "앱 출시");
    type("new-group-lead-name", "");
    await act(async () => button("그룹 만들기").click());
    expect(onCreate).not.toHaveBeenCalled();
    expect(document.querySelector(".set-note.is-error")?.textContent).toBe(translate("ko", "lead.nameRequired"));
  });

  it("says why it failed in a whole sentence and keeps the dialog to try again", async () => {
    const onCreate = open(vi.fn(async () => "그 id는 이미 있어요."));
    type("new-group-name", "앱 출시");
    await act(async () => button("그룹 만들기").click());
    await tick();
    expect(onCreate).toHaveBeenCalledOnce();
    expect(document.querySelector('[role="alert"]')?.textContent).toBe(
      "그룹을 만들지 못했어요: 그 id는 이미 있어요. 아무것도 만들지 않았으니 다시 눌러도 돼요.",
    );
    expect(button("그룹 만들기").disabled).toBe(false);
  });

  it("puts every field row of both boxes on one column rule", () => {
    open();
    // Group, its memory alone in a box, and the lead.
    const boxes = [...document.querySelectorAll(".ng-cols .set-box")];
    expect(boxes).toHaveLength(3);
    expect(boxes[1].querySelector("#new-group-memory")).not.toBeNull();
    for (const box of boxes) expect(box.classList.contains("ng-form")).toBe(true);
    const rows = [...document.querySelectorAll(".ng-form .ng-row")];
    // Group: name, folder. Lead: name, AI.
    expect(rows).toHaveLength(4);
    expect(document.querySelector(".ng-group .ng-row #new-group-name")).not.toBeNull();
    expect(document.querySelector(".ng-lead .ng-row #new-group-lead-name")).not.toBeNull();
    const css = readFileSync(join(process.cwd(), "src/styles.css"), "utf8");
    expect(css).toMatch(/\.ng-form \.ng-row > \.set-head \{[^}]*grid-template-columns: var\(--ng-name-w\) minmax\(0, 1fr\)/);
    expect(css).toMatch(/\.ng-form \.ng-row input\.textin,\s*\.ng-form \.ng-row \.model-pick-hit,[^{]*\{[^}]*height: var\(--ng-control-h\)/);
  });
});

describe("the lead's words", () => {
  it("never tell the user team members come after the group is made", () => {
    for (const table of [KO, EN] as Record<string, string>[]) {
      for (const text of Object.values(table)) {
        expect(text).not.toMatch(/팀원은 그룹을 만든 뒤|team members? (come|are added) after/i);
      }
    }
  });

  it("explain the lead in whole sentences in both languages", () => {
    for (const locale of ["ko", "en"] as const) {
      const text = translate(locale, "lead.helpText");
      expect(text.split(/(?<=[.요])\s/).length).toBeGreaterThanOrEqual(2);
      expect(text.trim()).toMatch(/[.]$/);
    }
  });
});
