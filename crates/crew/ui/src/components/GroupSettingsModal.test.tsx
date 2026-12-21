/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import type { NewLeadInput } from "../api";
import { translate } from "../i18n";
import type { AgentInfo, Group } from "../types";
import { GroupSettingsModal, leadChange } from "./GroupSettingsModal";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

vi.mock("../api", async (orig) => ({
  ...(await orig<typeof import("../api")>()),
  api: {
    listModels: vi.fn(async () => ({ installed: true, models: ["opus"], default: "opus" })),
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

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  localStorage.clear();
});

beforeEach(() => {
  phone.on = false;
  localStorage.setItem("crew.bot-default", JSON.stringify({ cli: "codex", model: "", effort: "", cmd: "" }));
});

const bot = (id: string, name: string, over: Partial<AgentInfo> = {}): AgentInfo =>
  ({ id, name, status: "idle", cmd: ["claude"], cwd: "/w", routines: [], model: "opus", ...over }) as AgentInfo;
const agents = [
  bot("lead", "앱 출시 대표"),
  bot("sun", "개발자 Sun", { cmd: ["codex"], model: "gpt-5.5" }),
  bot("des", "디자이너"),
  bot("far", "다른 그룹 봇"),
];
const group: Group = {
  id: "g1",
  name: "앱 출시",
  collapsed: false,
  items: ["agent:lead", "agent:sun", "agent:des"],
  lead: "lead",
  worktree: "on",
};

const tick = () => act(async () => void (await new Promise((r) => setTimeout(r, 0))));
const button = (text: string) => {
  const b = [...document.querySelectorAll("button")].find((x) => x.textContent === text);
  if (!(b instanceof HTMLButtonElement)) throw new Error(`no ${text} button`);
  return b;
};
const options = () => [...document.querySelectorAll('[role="option"]')] as HTMLButtonElement[];
const openList = () => act(() => (document.querySelector(".lead-pick-hit") as HTMLButtonElement).click());
const choose = (text: string) => {
  const o = options().find((x) => x.textContent?.includes(text));
  if (!o) throw new Error(`no option ${text}`);
  act(() => o.click());
};

type SetLead = (g: string, lead: string | null, made: NewLeadInput | null) => Promise<string | null>;
type Save = (
  id: string,
  fields: { path: string; memory: string; base: string; worktree: "on" | "off" },
) => Promise<true | false | { conflict: string }>;

function open(over: { g?: Group; onSetLead?: Mock<SetLead>; onSave?: Mock<Save> } = {}) {
  const onSetLead = over.onSetLead ?? vi.fn<SetLead>(async (_g, lead, made) => (made ? "new-lead" : lead));
  const onSave = over.onSave ?? vi.fn<Save>(async () => true);
  const onClose = vi.fn();
  mount(
    <GroupSettingsModal
      open
      group={over.g ?? group}
      agents={agents}
      onClose={onClose}
      onPickFolder={async () => null}
      onLoad={async () => ""}
      onSave={onSave}
      onSetLead={onSetLead}
    />,
  );
  return { onSetLead, onSave, onClose };
}

describe("the group settings' lead", () => {
  it("lists the group's bots, its lead checked and said to lead now, then a new lead and none", async () => {
    open();
    await tick();
    expect(document.querySelector(".lead-pick-hit")?.textContent).toContain("앱 출시 대표");
    openList();
    const rows = options();
    expect(rows.map((r) => r.querySelector(".lead-pick-name")?.textContent)).toEqual([
      "앱 출시 대표",
      "개발자 Sun",
      "디자이너",
      "새 대표 봇 만들기",
      "대표 없이 두기",
    ]);
    expect(rows[0].getAttribute("aria-selected")).toBe("true");
    expect(rows[0].querySelector(".lead-pick-check svg")).not.toBeNull();
    expect(rows[0].querySelector(".lead-star")).not.toBeNull();
    expect(rows[0].textContent).toContain("지금 대표예요. Claude · opus");
    expect(rows[1].getAttribute("aria-selected")).toBe("false");
    expect(rows[1].textContent).toContain("이 그룹의 봇이에요. Codex · gpt-5.5");
    expect(document.body.textContent).not.toContain("다른 그룹 봇");
    expect(document.body.textContent).toContain(translate("ko", "groupSettings.leadNote"));
  });

  it("writes nothing before Save, and nothing on Cancel", async () => {
    const { onSetLead, onSave, onClose } = open();
    openList();
    choose("개발자 Sun");
    await tick();
    expect(onSetLead).not.toHaveBeenCalled();
    act(() => button("취소").click());
    expect(onClose).toHaveBeenCalledOnce();
    expect(onSetLead).not.toHaveBeenCalled();
    expect(onSave).not.toHaveBeenCalled();
  });

  it("hands the lead to another bot of the group through set_group_lead, then saves the rest", async () => {
    const { onSetLead, onSave, onClose } = open();
    openList();
    choose("개발자 Sun");
    expect(document.querySelector(".lead-pick-hit")?.textContent).toContain("개발자 Sun");
    await act(async () => button("저장").click());
    await tick();
    expect(onSetLead).toHaveBeenCalledWith("g1", "sun", null);
    expect(onSave).toHaveBeenCalledOnce();
    expect(onSetLead.mock.invocationCallOrder[0]).toBeLessThan(onSave.mock.invocationCallOrder[0]);
    expect(onClose).toHaveBeenCalledOnce();
  });

  it("leaves the group without a lead", async () => {
    const { onSetLead } = open();
    openList();
    choose("대표 없이 두기");
    expect(document.querySelector(".lead-pick-hit")?.textContent).toContain("대표 없음");
    await act(async () => button("저장").click());
    await tick();
    expect(onSetLead).toHaveBeenCalledWith("g1", null, null);
  });

  it("makes a new lead with the New bot form, named after the group", async () => {
    const { onSetLead } = open();
    openList();
    choose("새 대표 봇 만들기");
    const name = document.getElementById("group-new-lead-name") as HTMLInputElement;
    expect(name.value).toBe("앱 출시 대표");
    expect(document.querySelector(".lead-hero .lead-tag")?.textContent).toBe("대표");
    expect(document.querySelector(".lead-ai .model-pick-hit")?.textContent).toContain("Codex");
    await act(async () => button("저장").click());
    await tick();
    expect(onSetLead).toHaveBeenCalledOnce();
    const [g, lead, made] = onSetLead.mock.calls[0];
    expect([g, lead]).toEqual(["g1", null]);
    expect(made).toMatchObject({ name: "앱 출시 대표", cli: "codex", model: null, effort: null, cmd: null });
  });

  it("does not ask the daemon when the pick is the lead the group has", async () => {
    const { onSetLead, onSave } = open();
    await act(async () => button("저장").click());
    await tick();
    expect(onSetLead).not.toHaveBeenCalled();
    expect(onSave).toHaveBeenCalledOnce();
  });

  it("says why the lead did not change and saves nothing else", async () => {
    const onSetLead = vi.fn<SetLead>(async () => {
      throw new Error("lead2 is not in this group.");
    });
    const { onSave, onClose } = open({ onSetLead });
    openList();
    choose("디자이너");
    await act(async () => button("저장").click());
    await tick();
    expect(document.querySelector('[role="alert"]')?.textContent).toBe(
      "대표를 바꾸지 못했어요: lead2 is not in this group. 다른 설정도 아직 저장하지 않았어요.",
    );
    expect(onSave).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
  });

  it("does not make a second new lead when Save is pressed again after the rest failed", async () => {
    const onSave = vi.fn<Save>(async () => false);
    const { onSetLead } = open({ onSave });
    openList();
    choose("새 대표 봇 만들기");
    await act(async () => button("저장").click());
    await tick();
    expect(onSetLead).toHaveBeenCalledOnce();
    expect(document.querySelector(".lead-pick-hit")?.textContent).not.toContain("새 대표 봇 만들기");
  });

  it("moves through the list with the keys and picks with Enter", async () => {
    const { onSetLead } = open();
    const hit = document.querySelector(".lead-pick-hit") as HTMLButtonElement;
    const key = (k: string) => act(() => hit.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true })));
    key("ArrowDown");
    expect(options()).toHaveLength(5);
    key("ArrowDown");
    key("Enter");
    expect(options()).toHaveLength(0);
    expect(hit.textContent).toContain("개발자 Sun");
    await act(async () => button("저장").click());
    await tick();
    expect(onSetLead).toHaveBeenCalledWith("g1", "sun", null);
  });

  it("opens the list as a sheet on a phone", async () => {
    phone.on = true;
    open();
    openList();
    expect(document.querySelector(".lead-pick-sheet [role='listbox']")).not.toBeNull();
    choose("디자이너");
    expect(document.querySelector(".lead-pick-sheet")).toBeNull();
    expect(document.querySelector(".lead-pick-hit")?.textContent).toContain("디자이너");
  });

  it("does not undo a lead handed on elsewhere while the dialog was open", async () => {
    const { onSetLead, onSave } = open();
    // The 2 s poll brings the lead a bot handed on (`crew group lead mine sun`).
    act(() =>
      root?.render(
        <GroupSettingsModal
          open
          group={{ ...group, lead: "sun" }}
          agents={agents}
          onClose={() => {}}
          onPickFolder={async () => null}
          onLoad={async () => ""}
          onSave={onSave}
          onSetLead={onSetLead}
        />,
      ),
    );
    await act(async () => button("저장").click());
    await tick();
    expect(onSetLead).not.toHaveBeenCalled();
    expect(onSave).toHaveBeenCalledOnce();
  });

  it("keeps itself open while it saves: Cancel waits and the host hears it is busy", async () => {
    let finish: (v: string | null) => void = () => {};
    const onSetLead = vi.fn<SetLead>(() => new Promise((r) => (finish = r)));
    const onBusy = vi.fn();
    mount(
      <GroupSettingsModal
        open
        group={group}
        agents={agents}
        onClose={() => {}}
        onPickFolder={async () => null}
        onLoad={async () => ""}
        onSave={async () => true}
        onSetLead={onSetLead}
        onBusy={onBusy}
      />,
    );
    openList();
    choose("디자이너");
    await act(async () => button("저장").click());
    expect(button("취소").disabled).toBe(true);
    expect(onBusy).toHaveBeenLastCalledWith(true);
    await act(async () => finish("des"));
    await tick();
    expect(onBusy).toHaveBeenLastCalledWith(false);
  });

  it("names the group in its title and keeps the memory in a box of its own", () => {
    open();
    expect(document.querySelector(".modal.open h2, .modal.open h3")?.textContent).toBe(
      translate("ko", "groupSettings.titleOf", { name: group.name }),
    );
    expect(document.querySelector(".gs-page > .apply-note")).toBeNull();
    const boxes = [...document.querySelectorAll(".gs-page .set-box")];
    expect(boxes).toHaveLength(3);
    expect(boxes[2].querySelectorAll(".set-row")).toHaveLength(1);
    expect(boxes[2].querySelector("#group-memory")).not.toBeNull();
  });

  it("shows the latest group notes and keeps what was typed when a bot saved first", async () => {
    const writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    const onSave = vi.fn<Save>(async () => ({ conflict: "봇이 고친 내용" }));
    const onClose = vi.fn();
    mount(
      <GroupSettingsModal
        open
        group={group}
        agents={agents}
        onClose={onClose}
        onPickFolder={async () => null}
        onLoad={async () => ""}
        onSave={onSave}
        onSetLead={async () => "lead"}
      />,
    );
    await tick();
    const box = document.querySelector<HTMLTextAreaElement>("#group-memory")!;
    await act(async () => {
      const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!;
      set.call(box, "내가 쓴 글");
      box.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => button("저장").click());
    await tick();
    expect(onClose).not.toHaveBeenCalled();
    expect(box.value).toBe("봇이 고친 내용");
    expect(document.querySelector('[role="alert"]')?.textContent).toContain("복사해 둘 수 있어요");
    await act(async () => document.querySelector<HTMLButtonElement>(".copy-btn")!.click());
    expect(writeText).toHaveBeenCalledWith("내가 쓴 글");
  });

  it("says what leaving no lead does to the sub bots", () => {
    open();
    openList();
    choose("대표 없이 두기");
    expect(document.body.textContent).toContain(translate("ko", "groupSettings.leadNoneNote"));
    expect(document.body.textContent).not.toContain(translate("ko", "groupSettings.leadNote"));
  });

  it("names the field by its section and tells a screen reader which row the keys are on", () => {
    open();
    const hit = document.querySelector(".lead-pick-hit") as HTMLButtonElement;
    expect(hit.getAttribute("aria-labelledby")).toBe("group-lead-title group-lead");
    expect(document.getElementById("group-lead-title")?.textContent).toBe("대표 봇");
    act(() => hit.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true })));
    const list = document.querySelector('[role="listbox"]')!;
    expect(hit.getAttribute("aria-controls")).toBe(list.id);
    const active = document.getElementById(hit.getAttribute("aria-activedescendant") ?? "");
    expect(active?.getAttribute("role")).toBe("option");
    expect(active?.textContent).toContain("앱 출시 대표");
    expect(list.querySelector('[role="separator"]')).toBeNull();
  });

  it("asks for nothing when there was no lead and none is picked", () => {
    expect(leadChange({ kind: "none" }, null)).toBeNull();
    expect(leadChange({ kind: "none" }, "a")).toEqual({ lead: null, make: false });
    expect(leadChange({ kind: "bot", id: "a" }, "a")).toBeNull();
    expect(leadChange({ kind: "bot", id: "b" }, "a")).toEqual({ lead: "b", make: false });
    expect(leadChange({ kind: "new" }, "a")).toEqual({ lead: null, make: true });
  });
});
