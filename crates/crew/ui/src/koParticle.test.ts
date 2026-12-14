import { describe, expect, it } from "vitest";
import { koAnd, koObject, koSubject, koTopic, koWith } from "./koParticle";

/** The five particles after one word, as each helper gives them. */
const all = (word: string) => [koAnd(word), koTopic(word).slice(word.trim().length), koSubject(word).slice(word.length), koObject(word), koWith(word)];

const VOWEL = ["와", "는", "가", "를", "로"];
const RIEUL = ["과", "은", "이", "을", "로"];
const CONSONANT = ["과", "은", "이", "을", "으로"];
const BOTH = ["와(과)", "은(는)", "이(가)", "을(를)", "(으)로"];

describe("Korean particles", () => {
  it.each([
    [VOWEL, ["설계자", "네", "새로 짜기", "탈리", "Crew 개발자"]],
    [RIEUL, ["길", "금요일", "#개발실", "Carl", "bot1", "user7"]],
    [CONSONANT, ["디자인팀", "민준", "새 창", "user3", "10"]],
  ])("goes by the last syllable or digit: %j", (particles, words) => {
    for (const word of words) expect(all(word), word).toEqual(particles);
  });

  it("goes by how Latin letters are read", () => {
    for (const word of ["Claude", "Codex", "Cloud", "Walker", "test", "agent", "script", "desk", "user2"])
      expect(all(word), word).toEqual(VOWEL);
    for (const word of ["Grok", "Copilot", "Slack", "bob", "jtf-ian"])
      expect(all(word), word).toEqual(CONSONANT);
  });

  it("reads an acronym letter by letter", () => {
    for (const word of ["DB", "QA", "SDK", "JTF", "팀 B"]) expect(all(word), word).toEqual(VOWEL);
    for (const word of ["PR", "URL", "MR"]) expect(all(word), word).toEqual(RIEUL);
    for (const word of ["PM", "LLM"]) expect(all(word), word).toEqual(CONSONANT);
  });

  it("skips trailing emoji and punctuation", () => {
    expect(all("민준 🎨")).toEqual(CONSONANT);
    expect(all("QA (2)")).toEqual(VOWEL);
    expect(all("Codex!")).toEqual(VOWEL);
    expect(all("50%")).toEqual(VOWEL);
    expect(all("민준".normalize("NFD"))).toEqual(CONSONANT);
  });

  it("shows both forms when there is nothing to read", () => {
    expect(all("🤖")).toEqual(BOTH);
    expect(all("東京")).toEqual(BOTH);
  });

  it("drops the spaces around a name before the topic particle", () => {
    expect(koTopic("시니어 개발자 ")).toBe("시니어 개발자는");
  });
});
