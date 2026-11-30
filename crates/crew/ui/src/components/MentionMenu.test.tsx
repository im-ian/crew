/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotLabelProvider } from "../BotLabelContext";
import { translate } from "../i18n";
import type { AgentInfo, Group } from "../types";
import { MentionMenu } from "./MentionMenu";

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
