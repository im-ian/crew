import { describe, expect, it } from "vitest";
import { heardSkills, markSkills, plainSkills, skillMark, unmarkSkills } from "./skillLine";

const marked = `안녕 😀 ${skillMark("daily")} 그리고 /daily, ${skillMark("weekly")}`;

describe("a line with picked skills", () => {
  it("goes out as `/name` with where each pick stands, in characters", () => {
    const sent = unmarkSkills(marked, (name) => name + " body");
    expect(sent.text).toBe("안녕 😀 /daily 그리고 /daily, /weekly");
    expect(sent.skills).toEqual([
      { name: "daily", at: 5, body: "daily body" },
      { name: "weekly", at: 24, body: "weekly body" },
    ]);
    expect(plainSkills(marked)).toBe(sent.text);
  });

  it("comes back marked at the picks only", () => {
    const sent = unmarkSkills(marked);
    expect(markSkills(sent.text, sent.skills)).toBe(marked);
    expect(markSkills("손으로 친 /daily", undefined)).toBe("손으로 친 /daily");
  });

  it("finds a pick again after a mask moved it", () => {
    expect(markSkills("*** /daily", [{ name: "daily", at: 9 }])).toBe(`*** ${skillMark("daily")}`);
  });

  it("knows what the bot will hear", () => {
    expect(heardSkills(skillMark("tidy"), () => "/compact")).toBe("/compact");
  });
});
