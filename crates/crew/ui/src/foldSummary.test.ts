import { describe, expect, it } from "vitest";
import { foldLine, koWith, plainAnswer } from "./foldSummary";
import type { ChoiceQuestion } from "./types";

const q = (over: Partial<ChoiceQuestion> = {}): ChoiceQuestion => ({
  question: "Q",
  options: [{ id: "a", label: "다듬기" }, { id: "b", label: "새로 짜기" }, { id: "c", label: "stage" }],
  ...over,
});

describe("koWith", () => {
  it("takes 으로 after a final consonant, 로 after a vowel or ㄹ", () => {
    expect(koWith("새로 짜기")).toBe("로");
    expect(koWith("오늘 오후")).toBe("로");
    expect(koWith("다듬기")).toBe("로");
    expect(koWith("금요일")).toBe("로");
    expect(koWith("쿠키 도메인")).toBe("으로");
    expect(koWith("stage")).toBe("(으)로");
  });
});

describe("foldLine", () => {
  it("quotes a single question's answer", () => {
    expect(foldLine([q({ selected: ["b"] })], plainAnswer)).toEqual({
      key: "thread.choiceFoldOne",
      vars: { answer: "새로 짜기", with: "로" },
    });
  });

  it("cuts a long answer with an ellipsis", () => {
    const line = foldLine([q({ other: "이번 분기에는 손대지 않고 다음 분기 계획에 넣어서 다시 보기" })], plainAnswer);
    expect(line.key).toBe("thread.choiceFoldOne");
    expect((line.vars as { answer: string }).answer.endsWith("…")).toBe(true);
    expect((line.vars as { answer: string }).answer.length).toBe(24);
  });

  it("says when a single question went without an answer", () => {
    expect(foldLine([q({ optional: true })], plainAnswer).key).toBe("thread.choiceFoldNone");
  });

  it("counts every question answered", () => {
    expect(foldLine([q({ selected: ["a"] }), q({ selected: ["b"] }), q({ other: "직접" })], plainAnswer)).toEqual({
      key: "thread.choiceFoldAll",
      vars: { n: 3 },
    });
  });

  it("counts an optional question left empty as not answered", () => {
    expect(foldLine([q({ selected: ["a"] }), q({ optional: true }), q({ selected: ["c"] })], plainAnswer)).toEqual({
      key: "thread.choiceFoldSome",
      vars: { n: 2, m: 3 },
    });
  });

  it("leaves out a follow-up the picks never led to", () => {
    const qs = [
      q({ options: [{ id: "y", label: "네" }, { id: "n", label: "아니요" }], selected: ["n"] }),
      q({ when: [{ q: 0, any: ["네"] }] }),
      q({ selected: ["a"] }),
    ];
    expect(foldLine(qs, plainAnswer)).toEqual({ key: "thread.choiceFoldAll", vars: { n: 2 } });
  });
});
