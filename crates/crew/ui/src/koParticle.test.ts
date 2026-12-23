import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { josa, koAnd, koSubject, koTopic, koWith } from "./koParticle";

/** The words `ko_particle.rs` is held to as well, by how each ends. */
const CASES: Record<"vowel" | "rieul" | "consonant" | "none", string[]> = JSON.parse(
  readFileSync(resolve(__dirname, "koParticle.cases.json"), "utf8"),
);

/** The five particles after one word. 을/를 has no helper of its own. */
const all = (word: string) => [koAnd(word), koTopic(word).slice(word.trim().length), koSubject(word).slice(word.length), josa(word, "을를"), koWith(word)];

const PARTICLES = {
  vowel: ["와", "는", "가", "를", "로"],
  rieul: ["과", "은", "이", "을", "로"],
  consonant: ["과", "은", "이", "을", "으로"],
  none: ["와(과)", "은(는)", "이(가)", "을(를)", "(으)로"],
};

describe("Korean particles", () => {
  it.each(Object.keys(PARTICLES) as (keyof typeof PARTICLES)[])("go by how the word ends: %s", (end) => {
    expect(CASES[end].length).toBeGreaterThan(0);
    for (const word of CASES[end]) expect(all(word), word).toEqual(PARTICLES[end]);
  });

  it("drops the spaces around a name before the topic particle", () => {
    expect(koTopic("시니어 개발자 ")).toBe("시니어 개발자는");
  });
});
