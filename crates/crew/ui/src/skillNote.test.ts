import { describe, expect, it } from "vitest";
import { skillNoteName } from "./skillNote";

describe("skillNoteName", () => {
  it("reads the skill from a saved or changed note", () => {
    expect(skillNoteName("스킬 /랜덤시나리오를 저장했어요.")).toBe("랜덤시나리오");
    expect(skillNoteName("스킬 /주간-보고를 고쳤어요.")).toBe("주간-보고");
    expect(skillNoteName("스킬 /마을을 저장했어요.")).toBe("마을");
    expect(skillNoteName("Saved the skill /weekly.")).toBe("weekly");
    expect(skillNoteName("Changed the skill /weekly.")).toBe("weekly");
  });

  it("opens nothing for a removed skill or other notes", () => {
    expect(skillNoteName("스킬 /주간-보고를 지웠어요.")).toBeNull();
    expect(skillNoteName("Removed the skill /weekly.")).toBeNull();
    expect(skillNoteName("‘아침’ 루틴을 켰어요.")).toBeNull();
    expect(skillNoteName("")).toBeNull();
  });
});
