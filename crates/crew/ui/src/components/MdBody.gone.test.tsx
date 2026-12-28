/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it } from "vitest";
import { LocaleProvider } from "../LocaleContext";
import { GoneNamesProvider, withGoneNames } from "../goneNames";
import { mentionRuns } from "../mentions";
import type { AgentInfo } from "../types";
import { MdBody } from "./MdBody";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
window.matchMedia = ((q: string) => ({
  matches: false,
  media: q,
  addEventListener() {},
  removeEventListener() {},
})) as never;

let root: Root | undefined;

afterEach(() => {
  if (root) act(() => root!.unmount());
  root = undefined;
  document.body.innerHTML = "";
});

function agent(id: string, name: string): AgentInfo {
  return { id, name, status: "idle", cmd: ["cat"], cwd: "/tmp", routines: [] };
}

function draw(text: string, agents: AgentInfo[] = [], names?: { id: string; name: string }[]) {
  const host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  const body = <MdBody text={text} agents={agents} onMention={() => {}} />;
  act(() => {
    root!.render(
      <LocaleProvider>
        {names ? <GoneNamesProvider names={names}>{body}</GoneNamesProvider> : body}
      </LocaleProvider>,
    );
  });
  return host;
}

describe("a mention of a bot that is gone", () => {
  it("shows the name kept with its chat, and does not open one", () => {
    const host = draw("@bot-gone 에게 물어봤어요.", [], [{ id: "bot-gone", name: "조사" }]);
    const chip = host.querySelector(".mention-chip");
    expect(chip?.tagName).toBe("SPAN");
    expect(chip?.getAttribute("data-mention")).toBe("bot-gone");
    expect(chip?.textContent).toContain("조사");
    expect(host.querySelector("button")).toBeNull();
    expect(host.textContent).not.toContain("@bot-gone");
  });

  it("leaves the id when no name was kept", () => {
    const host = draw("@bot-unknown 안녕");
    expect(host.textContent).toContain("@bot-unknown");
    expect(host.querySelector(".mention-chip")).toBeNull();
  });

  it("does not turn the kept name into a mention", () => {
    const named = withGoneNames([], new Map([["bot-gone", "조사"]]));
    expect(mentionRuns("@조사 안녕", named)).toEqual([{ text: "@조사 안녕" }]);
    expect(mentionRuns("@bot-gone 안녕", named).map((r) => r.agent?.name ?? r.text)).toEqual([
      "조사",
      " 안녕",
    ]);
  });

  it("keeps a bot that is still here clickable, under its current name", () => {
    const host = draw("@alpha 봐줘", [agent("alpha", "Alpha")], [{ id: "alpha", name: "옛이름" }]);
    const chip = host.querySelector("button.mention-chip");
    expect(chip?.getAttribute("data-mention")).toBe("alpha");
    expect(chip?.textContent).toContain("Alpha");
    expect(host.textContent).not.toContain("옛이름");
  });
});
