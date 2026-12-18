import { describe, expect, it } from "vitest";
import { makeT } from "./i18n";
import { aiLine, defaultLeadName, leadName, leadReady, newLeadInput, type LeadDraft } from "./leadBot";
import type { AgentInfo } from "./types";

const draft: LeadDraft = { name: "", named: false, cli: "claude", model: "opus", effort: "high", cmd: "", shape: "circle", color: "#f2a65a" };

describe("a new lead's name", () => {
  it("follows the group until typed, in both languages", () => {
    expect(defaultLeadName("앱 출시", makeT("ko"))).toBe("앱 출시 대표");
    expect(defaultLeadName("App launch", makeT("en"))).toBe("App launch lead");
    expect(defaultLeadName("  ", makeT("ko"))).toBe("");
    expect(leadName(draft, "앱 출시", makeT("ko"))).toBe("앱 출시 대표");
    expect(leadName({ ...draft, name: "반장", named: true }, "앱 출시", makeT("ko"))).toBe("반장");
  });
});

describe("a new lead's request", () => {
  it("is the add_agent shape, with a command only for a custom AI", () => {
    expect(newLeadInput(draft, " 앱 출시 대표 ", "id-1")).toEqual({
      id: "id-1",
      name: "앱 출시 대표",
      cli: "claude",
      model: "opus",
      effort: "high",
      cmd: null,
      shape: "circle",
      color: "#f2a65a",
    });
    expect(newLeadInput({ ...draft, cli: "custom", cmd: " my-cli ", model: "", effort: "" }, "x").cmd).toBe("my-cli");
  });

  it("needs a name, and a command for a custom AI", () => {
    expect(leadReady(draft, "x")).toBe(true);
    expect(leadReady(draft, " ")).toBe(false);
    expect(leadReady({ ...draft, cli: "custom", cmd: "" }, "x")).toBe(false);
    expect(leadReady({ ...draft, cli: "custom", cmd: "run" }, "x")).toBe(true);
  });

  it("names a bot's AI and model for the lead list", () => {
    const t = makeT("ko");
    const bot = (o: Partial<AgentInfo>) => ({ id: "a", name: "a", status: "idle", cmd: ["claude"], cwd: "/", routines: [], ...o }) as AgentInfo;
    expect(aiLine(bot({ model: "opus" }), t)).toBe("Claude · opus");
    expect(aiLine(bot({ cmd: ["/usr/local/bin/codex"], model: null }), t)).toBe("Codex");
  });
});
