import { describe, expect, it } from "vitest";
import { koTopic } from "./koParticle";

describe("the topic particle after a name", () => {
  it("goes by the last syllable in Hangul", () => {
    expect(koTopic("설계자")).toBe("설계자는");
    expect(koTopic("디자인팀")).toBe("디자인팀은");
    expect(koTopic("시니어 개발자 ")).toBe("시니어 개발자는");
    expect(koTopic("민준")).toBe("민준은");
  });

  it("goes by how a Latin name or a number ends aloud", () => {
    expect(koTopic("Claude")).toBe("Claude는");
    expect(koTopic("Grok")).toBe("Grok은");
    expect(koTopic("Carl")).toBe("Carl은");
    expect(koTopic("Walker")).toBe("Walker는");
    expect(koTopic("bot1")).toBe("bot1은");
    expect(koTopic("bot2")).toBe("bot2는");
  });
});
