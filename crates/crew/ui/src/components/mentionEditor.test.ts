import { describe, expect, it } from "vitest";
import { mentionBefore, mentionCandidates, typedHandle } from "./mentionEditor";
import type { AgentInfo, Group } from "../types";

const bot = (id: string, name: string, remote?: string) => ({ id, name, remote }) as AgentInfo;

const agents = [
  bot("dev", "개발자"),
  bot("art", "애니메이터"),
  bot("jtf", "개발자"),
  bot("acme/acc_1", "민지", "acme"),
];
const groups: Group[] = [
  { id: "g1", name: "Crew", collapsed: false, items: ["agent:dev", "agent:art"] },
  { id: "g2", name: "제이더플로어", collapsed: false, items: ["agent:jtf"] },
];
const ids = (q: string, skip?: string) => mentionCandidates(agents, groups, q, skip).bots.map((a) => a.id);

describe("mentionCandidates", () => {
  it("offers every bot but the one the text goes to", () => {
    expect(ids("", "dev")).toEqual(["art", "jtf", "acme/acc_1"]);
  });

  it("finds a bot by its name, id, group or server", () => {
    expect(ids("개발")).toEqual(["dev", "jtf"]);
    expect(ids("art")).toEqual(["art"]);
    expect(ids("제이더")).toEqual(["jtf"]);
    expect(ids("acme")).toEqual(["acme/acc_1"]);
  });

  it("puts the open chat's groupmates first, the rest after a line", () => {
    expect(ids("", "jtf")).toEqual(["dev", "art", "acme/acc_1"]);
    expect(mentionCandidates(agents, groups, "", "jtf").near).toBe(0);
    const g = [{ id: "g", name: "G", collapsed: false, items: ["agent:jtf", "agent:art"] }];
    const r = mentionCandidates(agents, g, "", "jtf");
    expect(r.bots.map((a) => a.id)).toEqual(["art", "dev", "acme/acc_1"]);
    expect(r.near).toBe(1);
  });

  it("keeps every groupmate, and eight matches from other groups", () => {
    const many = Array.from({ length: 12 }, (_, i) => bot(`b${i}`, `봇${i}`));
    const g = [{ id: "g", name: "G", collapsed: false, items: ["agent:b0", "agent:b11"] }];
    const r = mentionCandidates(many, g, "봇", "b0");
    expect(r.bots[0].id).toBe("b11");
    expect(r.near).toBe(1);
    expect(r.bots).toHaveLength(9);
    expect(r.nests.every((nest) => nest == null)).toBe(true);
  });

  it("offers eight at most when nobody shares the chat's group", () => {
    const many = Array.from({ length: 12 }, (_, i) => bot(`b${i}`, `봇${i}`));
    expect(mentionCandidates(many, [], "봇").bots).toHaveLength(8);
  });

  it("keeps a small group's bare @ to eight rows", () => {
    const many = Array.from({ length: 12 }, (_, i) => bot(`b${i}`, `봇${i}`));
    const g = [{ id: "g", name: "G", collapsed: false, items: ["agent:b0", "agent:b1"] }];
    const r = mentionCandidates(many, g, "", "b0");
    expect(r.bots.map((a) => a.id)).toEqual(["b1", "b2", "b3", "b4", "b5", "b6", "b7", "b8"]);
    expect(r.near).toBe(1);
  });

  it("lists every groupmate on a bare @, then a few from other groups", () => {
    const many = [
      ...Array.from({ length: 11 }, (_, i) => bot(`b${i}`, `봇${i}`)),
      ...Array.from({ length: 6 }, (_, i) => bot(`z${i}`, `바깥${i}`)),
    ];
    const g = [{ id: "g", name: "G", collapsed: false, items: many.slice(0, 11).map((a) => `agent:${a.id}`) }];
    const r = mentionCandidates(many, g, "", "b0");
    expect(r.bots.slice(0, 10).map((a) => a.id)).toEqual(["b1", "b2", "b3", "b4", "b5", "b6", "b7", "b8", "b9", "b10"]);
    expect(r.near).toBe(10);
    expect(r.bots.slice(10).map((a) => a.id)).toEqual(["z0", "z1", "z2", "z3"]);
  });

  it("still finds one outsider by name when the group is long", () => {
    const many = [
      ...Array.from({ length: 11 }, (_, i) => bot(`b${i}`, `봇${i}`)),
      bot("out", "바깥봇"),
    ];
    const g = [{ id: "g", name: "G", collapsed: false, items: many.slice(0, 11).map((a) => `agent:${a.id}`) }];
    const r = mentionCandidates(many, g, "바깥봇", "b0");
    expect(r.bots.map((a) => a.id)).toEqual(["out"]);
    expect(r.near).toBe(0);
  });

  it("puts the open chat's sub bots first, and tucks the others under their maker", () => {
    const sub = (id: string, name: string, by: string) => ({ id, name, sub: { made_by: by } }) as AgentInfo;
    const roster = [
      bot("lead", "리드"),
      sub("s1", "조사", "lead"),
      sub("s2", "정리", "lead"),
      bot("pal", "동료"),
      sub("mine", "내 서브", "me"),
      sub("loose", "그룹 밖", "me"),
      bot("far", "바깥"),
      bot("me", "나"),
    ];
    const g = [
      {
        id: "g",
        name: "G",
        collapsed: false,
        lead: "lead",
        items: ["agent:me", "agent:lead", "agent:s1", "agent:s2", "agent:pal", "agent:mine"],
      },
    ];
    const r = mentionCandidates(roster, g, "", "me");
    expect(r.bots.map((a) => a.id)).toEqual(["mine", "loose", "lead", "s1", "s2", "pal", "far"]);
    expect(r.near).toBe(6);
    expect(r.nests).toEqual([undefined, undefined, undefined, "mid", "last", undefined, undefined]);
  });
});

describe("a # before the caret", () => {
  it("opens the group menu the way @ opens the bot one", () => {
    expect(mentionBefore("봐줘 #cr")).toEqual({ start: 3, query: "cr", sigil: "#" });
    expect(mentionBefore("@de")).toEqual({ start: 0, query: "de", sigil: "@" });
    expect(mentionBefore("issue#cr")).toBeNull();
  });

  it("opens after an opening bracket or quote, not after a letter", () => {
    expect(mentionBefore("개발자(@Al")).toEqual({ start: 4, query: "Al", sigil: "@" });
    expect(mentionBefore("「#cr")).toEqual({ start: 1, query: "cr", sigil: "#" });
    expect(mentionBefore("mail@al")).toBeNull();
  });

  it("turns a typed group name into its chip", () => {
    expect(typedHandle("봐줘 #crew", agents, groups)).toEqual({ group: groups[0] });
    expect(typedHandle("#233", agents, groups)).toBeNull();
    expect(typedHandle("@dev", agents, groups)).toEqual({ agent: agents[0] });
  });
});
