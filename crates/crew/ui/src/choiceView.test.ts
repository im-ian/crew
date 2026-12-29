import { describe, expect, it } from "vitest";
import {
  allPicked,
  answerLineTitle,
  answerSummary,
  answeredOptionView,
  optionBadge,
  optionView,
  blankDraft,
  draftTouched,
  dropChoiceDraft,
  keepChoiceDraft,
  marksRequired,
  fieldOptional,
  missingOf,
  offersSelectAll,
  otherBadge,
  questionDone,
  readChoiceDraft,
  toggleAll,
  toggleOption,
} from "./choiceView";
import type { ChoiceOption, ChoiceQuestion } from "./types";

const options: ChoiceOption[] = [
  { id: "A", label: "PR 생성까지만 하고, 머지·배포는 내 허락 후" },
  { id: "B", label: "머지 + develop 배포 + 실제 화면 확인까지 자동" },
  { id: "C", label: "원인 분석·개발팀 메모 작성까지만 (코드 수정 없음)" },
];

describe("answeredOptionView", () => {
  it("keeps the stored option's letter after the other rows are hidden", () => {
    const saved = options.filter((o) => o.id === "B");
    const view = answeredOptionView(options, saved[0]);
    expect(view.badge).toBe("B");
    expect(view.title).toBe("머지 + develop 배포 + 실제 화면 확인까지 자동");
  });

  it("uses a short label as the badge", () => {
    const short: ChoiceOption[] = [
      { id: "A", label: "가" },
      { id: "B", label: "나" },
    ];
    const view = answeredOptionView(short, short[1]);
    expect(view.badge).toBe("나");
  });
});

describe("optionBadge", () => {
  it("goes A to Z and then 27, so row 27 is not A again", () => {
    expect(optionBadge(0)).toBe("A");
    expect(optionBadge(25)).toBe("Z");
    expect(optionBadge(26)).toBe("27");
    expect(optionBadge(29)).toBe("30");
    const long = { id: "x", label: "스물일곱 번째 봇" };
    expect(optionView(long, 26, false).badge).toBe("27");
    expect(optionView({ id: "A", label: "첫 봇" }, 0, false).badge).toBe("A");
  });

  it("selects every bot on a long card except make-none", () => {
    const options: ChoiceOption[] = Array.from({ length: 31 }, (_, i) => ({
      id: optionBadge(i),
      label: i === 30 ? "아무도 만들지 않기" : `봇${i}`,
      exclusive: i === 30,
    }));
    const all = toggleAll(options);
    expect(all).toHaveLength(30);
    expect(all).not.toContain("31");
    expect(all[0]).toBe("A");
    expect(all[26]).toBe("27");
    expect(allPicked(options, all)).toBe(true);
    expect(otherBadge(options)).toBe("+");
  });
});

describe("otherBadge", () => {
  it("takes the letter after the options", () => {
    expect(otherBadge(options)).toBe("D");
  });

  it("skips a letter a short label already shows", () => {
    const short: ChoiceOption[] = ["C", "D", "E"].map((label) => ({ id: label, label }));
    expect(otherBadge(short)).toBe("F");
  });
});

describe("questionDone", () => {
  const pick = { question: "머지할까요?", options: [{ id: "A", label: "네" }, { id: "B", label: "아니요" }] };
  const form = {
    question: "로그인",
    options: [],
    fields: [
      { id: "a", label: "아이디", value: "" },
      { id: "b", label: "메모", value: "" },
    ],
  };

  it("counts a pick or a typed answer", () => {
    expect(questionDone(pick)).toBe(false);
    expect(questionDone(pick, ["A"])).toBe(true);
    expect(questionDone(pick, [], [], "  나중에  ")).toBe(true);
    expect(questionDone(pick, [], [], "   ")).toBe(false);
  });

  it("counts any filled box as something given", () => {
    expect(questionDone(form)).toBe(false);
    expect(questionDone(form, [], ["", "메모만"])).toBe(true);
    expect(questionDone(form, [], ["ada", ""])).toBe(true);
  });
});

describe("answerSummary", () => {
  it("lists picks, then what was typed, and hides secrets", () => {
    const q = {
      question: "스키마",
      multi: true,
      options: [{ id: "A", label: "48" }, { id: "B", label: "36" }, { id: "C", label: "56" }],
    };
    expect(answerSummary(q, ["C", "A"], [], " 36은 나중에 ")).toBe("48, 56, 36은 나중에");
    const login = {
      question: "로그인",
      options: [],
      fields: [
        { id: "a", label: "아이디", value: "" },
        { id: "b", label: "비밀번호", value: "", secret: true },
      ],
    };
    expect(answerSummary(login, [], ["ada", "pw"])).toBe("아이디: ada, 비밀번호: ••••••");
  });
});

describe("choice drafts", () => {
  const questions: ChoiceQuestion[] = [
    { question: "어느 쪽?", options },
    { question: "로그인", options: [], fields: [{ id: "u", label: "아이디", value: "ada" }] },
  ];

  it("starts from what the bot sent", () => {
    expect(blankDraft(questions)).toEqual({
      picks: [[], []],
      values: [[], ["ada"]],
      others: ["", ""],
      othersOff: [false, false],
      files: [[], []],
      step: 0,
    });
    expect(draftTouched(questions, blankDraft(questions))).toBe(false);
  });

  it("sees a pick, a field or a typed answer as touched", () => {
    const blank = blankDraft(questions);
    expect(draftTouched(questions, { ...blank, picks: [["B"], []] })).toBe(true);
    expect(draftTouched(questions, { ...blank, values: [[], ["kim"]] })).toBe(true);
    expect(draftTouched(questions, { ...blank, others: ["직접", ""] })).toBe(true);
    expect(draftTouched(questions, { ...blank, files: [[{ id: "f", name: "a.png", path: "/a.png" }], []] })).toBe(true);
    expect(draftTouched(questions, { ...blank, step: 2 })).toBe(false);
  });

  it("keeps a draft until it is dropped, and forgets a blank one", () => {
    const touched = { ...blankDraft(questions), picks: [["A"], []] };
    keepChoiceDraft("card-1", questions, touched);
    expect(readChoiceDraft("card-1")).toEqual(touched);
    keepChoiceDraft("card-1", questions, { ...blankDraft(questions), step: 1 });
    expect(readChoiceDraft("card-1")?.step).toBe(1);
    keepChoiceDraft("card-1", questions, blankDraft(questions));
    expect(readChoiceDraft("card-1")).toBeUndefined();
    keepChoiceDraft("card-1", questions, touched);
    dropChoiceDraft("card-1");
    expect(readChoiceDraft("card-1")).toBeUndefined();
  });
});

describe("select all", () => {
  const three: ChoiceOption[] = [
    { id: "A", label: "하나" },
    { id: "B", label: "둘" },
    { id: "C", label: "셋" },
  ];

  it("shows only on a multi question with three or more options", () => {
    expect(offersSelectAll({ question: "q", multi: true, options: three })).toBe(true);
    expect(offersSelectAll({ question: "q", multi: true, options: three.slice(0, 2) })).toBe(false);
    expect(offersSelectAll({ question: "q", options: three })).toBe(false);
  });

  it("picks every option in order, then clears once all are on", () => {
    expect(toggleAll(three, ["B"])).toEqual(["A", "B", "C"]);
    expect(allPicked(three, ["C", "A", "B"])).toBe(true);
    expect(toggleAll(three, ["C", "A", "B"])).toEqual([]);
    expect(allPicked([], [])).toBe(false);
  });

  it("leaves an option marked exclusive out of select all, and keeps it alone", () => {
    const opts: ChoiceOption[] = [
      { id: "A", label: "조사" },
      { id: "B", label: "정리" },
      { id: "C", label: "아무도 만들지 않기", exclusive: true },
    ];
    expect(toggleAll(opts, [])).toEqual(["A", "B"]);
    expect(allPicked(opts, ["A", "B"])).toBe(true);
    expect(toggleAll(opts, ["A", "B"])).toEqual([]);
    expect(toggleOption(opts, ["A", "B"], "C", true)).toEqual(["C"]);
    expect(toggleOption(opts, ["C"], "A", true)).toEqual(["A"]);
    expect(toggleOption(opts, ["A"], "A", true)).toEqual([]);
  });
});

describe("answerLineTitle", () => {
  it("names the card by its first question", () => {
    expect(answerLineTitle("어느 쪽으로 갈까요? → A\n언제 할까요? → 내일")).toBe("어느 쪽으로 갈까요?");
  });

  it("cuts a long question short", () => {
    const long = "가".repeat(60);
    expect(answerLineTitle(`${long} → 네`, 40)).toBe(`${"가".repeat(39)}…`);
  });

  it("takes a line with no arrow as it is", () => {
    expect(answerLineTitle("직접 쓴 답")).toBe("직접 쓴 답");
  });
});

describe("missingOf", () => {
  const q: ChoiceQuestion = {
    question: "배포",
    options: [{ id: "A", label: "dev" }],
    fields: [
      { id: "b", label: "브랜치", value: "", required: true },
      { id: "m", label: "메모", value: "", optional: true },
    ],
  };

  it("lets an unmarked input beside options stay empty, and needs one on its own", () => {
    const beside: ChoiceQuestion = { question: "키", options: [{ id: "A", label: "그대로" }], fields: [{ id: "k", label: "새 Key ID", value: "" }] };
    expect(missingOf(beside, ["A"], [""])).toEqual([]);
    expect(fieldOptional(beside, beside.fields![0])).toBe(true);
    const alone: ChoiceQuestion = { question: "이름", options: [], fields: [{ id: "n", label: "이름", value: "" }] };
    expect(missingOf(alone, [], [""])).toEqual([0]);
    expect(fieldOptional(alone, alone.fields![0])).toBe(false);
  });

  it("needs a pick and every field that is not optional", () => {
    expect(missingOf(q)).toEqual(["pick", 0]);
    expect(missingOf(q, ["A"], ["main", ""])).toEqual([]);
    expect(missingOf(q, [], ["  ", ""], "직접")).toEqual([0]);
    expect(missingOf(q, [], ["main"], "", 1)).toEqual([]);
  });

  it("needs nothing of an optional question", () => {
    expect(missingOf({ question: "알릴 곳", optional: true, options: [{ id: "A", label: "메일" }] })).toEqual([]);
  });
});

describe("marksRequired", () => {
  const pick = (optional?: boolean): ChoiceQuestion => ({ question: "?", optional, options: [{ id: "A", label: "네" }] });
  it("marks only a card that mixes required and optional", () => {
    expect(marksRequired([pick(), pick()])).toBe(false);
    expect(marksRequired([pick(true), pick(true)])).toBe(false);
    expect(marksRequired([pick(), pick(true)])).toBe(true);
    expect(marksRequired([{ question: "폼", options: [], fields: [{ id: "a", label: "a" }, { id: "b", label: "b", optional: true }] }])).toBe(true);
  });
});
