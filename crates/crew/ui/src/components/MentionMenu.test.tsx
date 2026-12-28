/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotLabelProvider } from "../BotLabelContext";
import { translate } from "../i18n";
import { mentionIds } from "../mentions";
import type { AgentInfo, Group } from "../types";
import { MentionChip } from "./MentionChip";
import { MentionMenu } from "./MentionMenu";
import { serializeEditor } from "./mentionEditor";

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

const bot = (id: string, name: string) => ({ id, name }) as AgentInfo;
const bots = [bot("lead", "설계자"), bot("dev", "개발자"), bot("solo", "혼자 대표")];
const groups: Group[] = [
  { id: "g1", name: "Crew", collapsed: false, items: ["agent:lead", "agent:dev"], lead: "lead" },
  { id: "g2", name: "Solo", collapsed: true, items: ["agent:solo"] },
];

const rows = () => [...document.querySelectorAll<HTMLElement>(".mention-item")];

describe("the @ menu's group lead", () => {
  it("puts the sidebar's star before the lead's name, and nobody else's", () => {
    mount(
      <BotLabelProvider groups={groups} viewer={null}>
        <MentionMenu bots={bots} active={0} onPick={() => {}} />
      </BotLabelProvider>,
    );
    const [lead, dev, solo] = rows();
    const star = lead.querySelector(".lead-mark.mention-lead");
    expect(star).not.toBeNull();
    // The same shared Star icon, and before the name.
    expect(star?.querySelector("svg path")).not.toBeNull();
    expect(star?.nextElementSibling?.className).toBe("mention-name");
    expect(dev.querySelector(".lead-mark")).toBeNull();
    // A group without a lead, or whose lead is not named in its items, marks nobody.
    expect(solo.querySelector(".lead-mark")).toBeNull();
  });

  it("is said aloud, and the star itself is hidden from a reader", () => {
    mount(
      <BotLabelProvider groups={groups} viewer={null}>
        <MentionMenu bots={bots} active={1} onPick={() => {}} />
      </BotLabelProvider>,
    );
    const [lead, dev] = rows();
    expect(lead.querySelector(".lead-mark")?.getAttribute("aria-hidden")).toBe("true");
    expect(lead.querySelector(".sr-only")?.textContent).toBe("그룹 대표");
    expect(lead.textContent).toContain("설계자");
    expect(dev.querySelector(".sr-only")).toBeNull();
  });

  it("marks the lead of a group that is not the open chat's", () => {
    mount(
      <BotLabelProvider groups={groups} viewer="dev">
        <MentionMenu bots={[bots[0]]} near={0} active={0} onPick={() => {}} />
      </BotLabelProvider>,
    );
    expect(rows()[0].querySelector(".lead-mark")).not.toBeNull();
  });

  it("shows no star when no group has a lead or there is no provider", () => {
    mount(<MentionMenu bots={bots} active={0} onPick={() => {}} />);
    expect(document.querySelector(".lead-mark")).toBeNull();
    expect(document.querySelector(".mention-item .sr-only")).toBeNull();
  });
});

describe("the @ menu's bots that are out of their AI's plan", () => {
  const sleeper = { ...bot("zzz", "잠든 봇"), status: "idle", asleep: { cli: "grok", until: Math.floor(new Date(2099, 0, 1, 15, 0).getTime() / 1000) } } as AgentInfo;
  const stand = { ...bot("std", "대체 중"), status: "idle", covered: { from: "grok", to: "claude" } } as AgentInfo;
  const awake = bot("awake", "깨어 있는 봇");

  it("dims a sleeping bot's row, sleeps its face, and says when it wakes", () => {
    mount(<MentionMenu bots={[awake, sleeper, stand]} active={0} onPick={() => {}} />);
    const [a, s, c] = rows();
    expect(a.classList.contains("is-asleep")).toBe(false);
    expect(a.querySelector(".mention-rest")).toBeNull();
    expect(s.classList.contains("is-asleep")).toBe(true);
    expect(s.querySelector(".avatar")?.classList.contains("is-asleep")).toBe(true);
    expect(s.querySelector(".mention-rest")?.textContent).toBe("1/1 15:00에 풀림");
    // Covered by another AI it is awake and says who stands in.
    expect(c.classList.contains("is-asleep")).toBe(false);
    expect(c.querySelector(".mention-rest.is-covered")?.textContent).toBe("claude로 대체");
  });

  it("brings the row the arrow keys land on into view", () => {
    const spy = vi.fn();
    HTMLElement.prototype.scrollIntoView = spy;
    const many = Array.from({ length: 12 }, (_, i) => bot(`b${i}`, `봇${i}`));
    mount(<MentionMenu bots={many} active={0} onPick={() => {}} />);
    expect(spy).toHaveBeenCalledWith({ block: "nearest" });
    act(() => {
      root?.render(<MentionMenu bots={many} active={11} onPick={() => {}} />);
    });
    expect(document.querySelector(".mention-item.active")?.textContent).toContain("봇11");
    expect(spy).toHaveBeenCalledTimes(2);
  });

  it("still offers the sleeping bot: it is picked like any other", () => {
    const onPick = vi.fn();
    mount(<MentionMenu bots={[sleeper]} active={0} onPick={onPick} />);
    act(() => {
      rows()[0].dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    });
    expect(onPick).toHaveBeenCalledWith(sleeper);
  });
});

describe("a sub bot in the @ menu", () => {
  const lead = bot("lead", "설계자");
  const mid = { ...bot("s1", "조사"), sub: { made_by: "lead" } } as AgentInfo;
  const last = { ...bot("s2", "정리"), sub: { made_by: "me" } } as AgentInfo;

  it("wears the sidebar's tag and sits under the bot that made it", () => {
    mount(
      <MentionMenu
        bots={[lead, mid, last]}
        nests={[undefined, "mid", "last"]}
        active={0}
        onPick={() => {}}
      />,
    );
    const [maker, first, second] = rows();
    expect(maker.classList.contains("sub-nested")).toBe(false);
    expect(maker.querySelector(".sub-chip")).toBeNull();
    expect(first.className).toContain("sub-nested");
    expect(first.className).not.toContain("sub-last");
    expect(first.querySelector(".sub-chip")?.textContent).toBe("서브");
    expect(first.querySelector(".sub-chip")?.getAttribute("title")).toBe("설계자가 만든 서브 봇이에요.");
    expect(second.className).toContain("sub-nested sub-last");
    // Its maker is the open chat, so it is not in this list and the tag has no name to borrow.
    expect(second.querySelector(".sub-chip")?.getAttribute("title")).toBeNull();
  });

  it("sends the picked sub bot as @id", () => {
    mount(<MentionChip agent={mid} />);
    const chip = document.querySelector<HTMLElement>("[data-mention]");
    expect(chip?.dataset.mention).toBe("s1");
    expect(chip?.textContent).toContain("조사");
    const box = document.createElement("div");
    box.append(chip!.cloneNode(true));
    expect(serializeEditor(box)).toBe("@s1");
    expect(mentionIds("@s1 봐줘", [lead, mid], [])).toBe("@s1 봐줘");
  });
});
