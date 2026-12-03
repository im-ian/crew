import { describe, expect, it } from "vitest";
import { followsFrom, koObject, mayGrow, pathOf, shownQuestions } from "./choicePath";
import type { ChoiceQuestion } from "./types";

const opts = (...labels: string[]) => labels.map((label, i) => ({ id: String.fromCharCode(65 + i), label }));

// The daemon's own chain (choice.rs `chained_card`): Q2 after 네 on Q1, Q3
// after B or C on Q2, Q4 always.
const chain: ChoiceQuestion[] = [
  { question: "바꿀까요?", options: opts("네", "아니요") },
  { question: "어느 쪽으로?", options: opts("A", "B", "C"), when: [{ q: 0, any: ["네"] }] },
  { question: "배너 문구는?", options: opts("짧게", "길게"), when: [{ q: 1, any: ["B", "C"] }] },
  { question: "언제?", options: opts("오늘", "내일") },
];

describe("shownQuestions", () => {
  it("matches the daemon on a chain", () => {
    expect(shownQuestions(chain, [])).toEqual([true, false, false, true]);
    expect(shownQuestions(chain, [["A"], ["B"], ["A"], ["A"]])).toEqual([true, true, true, true]);
    expect(shownQuestions(chain, [["A"], ["A"], ["A"], ["A"]])).toEqual([true, true, false, true]);
    // 아니요 on Q1 takes Q2 off, and Q3 with it, even with a stray pick on Q2.
    expect(shownQuestions(chain, [["B"], ["B"], ["A"], ["A"]])).toEqual([true, false, false, true]);
  });

  it("needs every condition to hold", () => {
    const both = chain.map((q, i) => (i === 2 ? { ...q, when: [...(q.when || []), { q: 0, any: ["아니요"] }] } : q));
    expect(shownQuestions(both, [["A"], ["B"]])[2]).toBe(false);
  });

  it("takes any picked option on a multi question, and never a typed answer", () => {
    const multi: ChoiceQuestion[] = [
      { question: "어디에?", multi: true, options: opts("앱", "웹") },
      { question: "웹은 어느 브라우저?", options: opts("사파리"), when: [{ q: 0, any: ["웹"] }] },
    ];
    expect(shownQuestions(multi, [["A", "B"]])).toEqual([true, true]);
    expect(shownQuestions(multi, [["A"]])).toEqual([true, false]);
  });

  it("does not follow a question that is not earlier", () => {
    const odd: ChoiceQuestion[] = [{ question: "먼저", options: opts("네"), when: [{ q: 1, any: ["네"] }] }, { question: "뒤", options: opts("네") }];
    expect(shownQuestions(odd, [[], ["A"]])).toEqual([false, true]);
  });

  it("lists the path by place", () => {
    expect(pathOf([true, false, true])).toEqual([0, 2]);
  });
});

describe("mayGrow", () => {
  it("says more may come while the question they wait on is open", () => {
    expect(mayGrow(chain, [])).toBe(true);
    // 네: Q2 is on, and Q3 still waits on it.
    expect(mayGrow(chain, [["A"]])).toBe(true);
    expect(mayGrow(chain, [["A"], ["B"]])).toBe(false);
    expect(mayGrow(chain, [["A"], ["A"]])).toBe(false);
    expect(mayGrow(chain, [["B"]])).toBe(false);
  });

  it("takes a typed answer as an answer", () => {
    expect(mayGrow(chain, [[]], ["글쎄요"])).toBe(false);
  });

  it("is false for a card with no follow-ups", () => {
    expect(mayGrow([chain[0], chain[3]], [])).toBe(false);
  });
});

describe("followsFrom", () => {
  it("names the question number and the label picked", () => {
    expect(followsFrom(chain, [["A"], ["C"]], 2)).toEqual({ n: 2, label: "C" });
    expect(followsFrom(chain, [], 2)).toEqual({ n: 2, label: "B" });
    expect(followsFrom(chain, [], 0)).toBeNull();
  });
});

describe("koObject", () => {
  it("picks the particle by the last syllable", () => {
    expect(koObject("네")).toBe("를");
    expect(koObject("나중에")).toBe("를");
    expect(koObject("지금 바로")).toBe("를");
    expect(koObject("새 창")).toBe("을");
    expect(koObject("prod")).toBe("을(를)");
  });
});
