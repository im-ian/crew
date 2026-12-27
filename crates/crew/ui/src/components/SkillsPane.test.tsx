/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { api } from "../api";
import { translate } from "../i18n";
import type { AgentInfo, Group, Skill } from "../types";
import { SkillsPane } from "./SkillsPane";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

vi.mock("../api", async (load) => {
  const real = await load<typeof import("../api")>();
  const skills: Skill[] = [
    { name: "old", body: "from before" },
    { name: "kept", body: "kept", about: "팀용", only: { bots: ["a", "gone"], groups: ["g1", "gone-group"] } },
    { name: "lost", body: "lost", only: { bots: ["gone"], groups: [] } },
  ];
  return {
    ...real,
    api: {
      ...real.api,
      listSkills: vi.fn(async () => skills),
      removeSkill: vi.fn(async () => undefined),
      saveSkill: vi.fn(async (name: string, body: string) => ({ kind: "saved" as const, skill: { name, body } })),
    },
  };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  document.body.innerHTML = "";
  vi.clearAllMocks();
});

const agents = [{ id: "a", name: "개발자", status: "idle", cmd: [], cwd: "", routines: [] } as unknown as AgentInfo];
const groups: Group[] = [{ id: "g1", name: "Crew", collapsed: false, items: ["agent:a"] }];

async function pane(initial?: string) {
  const host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(<SkillsPane open onClose={vi.fn()} agents={agents} groups={groups} initial={initial} />);
  });
}

async function open(name: string) {
  const row = [...document.querySelectorAll<HTMLButtonElement>(".skill-row")].find((r) =>
    r.textContent?.startsWith(`/${name}`),
  )!;
  await act(async () => row.click());
}

const everyBot = () => document.querySelector<HTMLInputElement>('input[role="switch"]')!;
const chips = () => [...document.querySelectorAll(".answer-picked")].map((c) => c.textContent?.replace("×", ""));
const warned = () => document.body.textContent!.includes(translate("ko", "skills.nowhere"));
const save = () => document.querySelector<HTMLButtonElement>(".actions button.primary")!;

async function write(id: string, value: string) {
  const input = document.querySelector<HTMLInputElement>(id)!;
  const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
  await act(async () => {
    set.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

describe("opening on a skill", () => {
  const field = (id: string) => document.querySelector<HTMLInputElement>(id)!.value;

  it("shows the one asked for, with nothing to save", async () => {
    await pane("kept");
    expect(field("#skill-name")).toBe("kept");
    expect(field("#skill-about")).toBe("팀용");
    expect(save().disabled).toBe(true);
  });

  it("opens as ever when that skill is gone", async () => {
    await pane("removed");
    expect(field("#skill-name")).toBe("");
  });
});

describe("where a skill can be used", () => {
  it("is every bot for a skill from before, with nothing to save", async () => {
    await pane();
    await open("old");
    expect(everyBot().checked).toBe(true);
    expect(document.querySelector(".answer-pickbox")).toBeNull();
    expect(save().disabled).toBe(true);
  });

  it("shows what is picked and still here, and saves that", async () => {
    await pane();
    await open("kept");
    expect(everyBot().checked).toBe(false);
    expect(chips()).toEqual(["개발자", "Crew"]);
    expect(warned()).toBe(false);
    await write("#skill-about", "새 설명");
    await act(async () => save().click());
    expect(api.saveSkill).toHaveBeenCalledWith("kept", "kept", "새 설명", { bots: ["a"], groups: ["g1"] }, "kept", null);
  });

  it("warns when nothing picked is left", async () => {
    await pane();
    await open("lost");
    expect(everyBot().checked).toBe(false);
    expect(chips()).toEqual([]);
    expect(warned()).toBe(true);
    await act(async () => everyBot().click());
    expect(warned()).toBe(false);
    await act(async () => save().click());
    expect(api.saveSkill).toHaveBeenCalledWith("lost", "lost", "", null, "lost", null);
  });
});

describe("asking before something is lost", () => {
  const asked = () => document.querySelector(".confirm-over .dialog");
  const yes = () => asked()!.querySelector<HTMLButtonElement>("button.danger")!;
  const no = () => asked()!.querySelector<HTMLButtonElement>("button.ghost")!;

  it("deletes a skill only after the dialog's yes", async () => {
    await pane();
    await open("old");
    const remove = () => document.querySelector<HTMLButtonElement>(".skill-detail button.danger")!;
    await act(async () => remove().click());
    expect(asked()?.textContent).toContain("스킬을 삭제할까요?");
    await act(async () => no().click());
    expect(asked()).toBeNull();
    expect(api.removeSkill).not.toHaveBeenCalled();
    await act(async () => remove().click());
    await act(async () => yes().click());
    expect(api.removeSkill).toHaveBeenCalledWith("old");
  });

  it("keeps the edit or drops it, as answered", async () => {
    await pane();
    await open("kept");
    await write("#skill-about", "새 설명");
    await open("old");
    expect(asked()?.textContent).toContain("변경 내용을 버릴까요?");
    await act(async () => no().click());
    expect(document.querySelector<HTMLInputElement>("#skill-about")!.value).toBe("새 설명");
    await open("old");
    await act(async () => yes().click());
    expect(document.querySelector<HTMLInputElement>("#skill-name")!.value).toBe("old");
  });

  it("writes over another skill only after the dialog's yes", async () => {
    await pane();
    await open("kept");
    await write("#skill-name", "old");
    vi.mocked(api.saveSkill).mockResolvedValueOnce({ kind: "exists", name: "old" });
    await act(async () => save().click());
    expect(asked()?.textContent).toContain("/old 스킬이 이미 있어요");
    await act(async () => yes().click());
    expect(api.saveSkill).toHaveBeenLastCalledWith("old", "kept", "팀용", expect.anything(), "kept", "old");
  });
});
