/**
 * Korean particles after a name or a word the app did not write: a bot, a user
 * id, a choice label. All of them go by how its end is read aloud.
 */

type Ending = "vowel" | "rieul" | "consonant";

/**
 * How `word` ends when read: in a vowel, in ㄹ, or in another consonant. Trailing
 * emoji and punctuation are skipped ("민준 🎨" ends as 민준 does). Null when there
 * is nothing this can read, so the particle shows both forms.
 *
 * Latin spelling is a guess by the usual Korean reading; a word like "Chrome"
 * (크롬) it gets wrong.
 */
function ending(word: string): Ending | null {
  const read = word.normalize("NFC").replace(/[^\p{L}\p{N}%]+$/u, "");
  const last = read.slice(-1);
  const code = last.charCodeAt(0);
  if (code >= 0xac00 && code <= 0xd7a3) {
    const final = (code - 0xac00) % 28;
    return final === 0 ? "vowel" : final === 8 ? "rieul" : "consonant";
  }
  // 퍼센트
  if (last === "%") return "vowel";
  // 1 일, 7 칠, 8 팔; 0 영, 3 삼, 6 육; 이, 사, 오, 구
  if (/[178]/.test(last)) return "rieul";
  if (/[036]/.test(last)) return "consonant";
  if (/[2459]/.test(last)) return "vowel";
  if (!/[a-z]/i.test(last)) return null;
  // Said letter by letter (DB, PR, SDK): only 엘, 알, 엠 and 엔 end in a consonant.
  if (/(?<![A-Za-z])(?:[A-Z]{1,2}|[B-DF-HJ-NP-TV-Z]+)$/.test(read)) {
    return /[LR]$/.test(last) ? "rieul" : /[MN]$/.test(last) ? "consonant" : "vowel";
  }
  // 테스트, 에이전트, 스크립트, 데스크, 점프: read with a vowel after the t, k or p.
  if (/(?:[flmnrsx][tkp]|[chp]t)$/i.test(read)) return "vowel";
  if (/l$/i.test(last)) return "rieul";
  // A final d or x is read with a vowel (클라우드, 코덱스).
  return /[bcgkmnpt]$/i.test(last) ? "consonant" : "vowel";
}

function pick<T extends string>(word: string, consonant: T, vowel: T, both: T): T {
  const end = ending(word);
  return end === null ? both : end === "vowel" ? vowel : consonant;
}

/** "설계자와", "디자인팀과": the particle alone. */
export function koAnd(name: string): "과" | "와" | "와(과)" {
  return pick<"과" | "와" | "와(과)">(name, "과", "와", "와(과)");
}

/** "설계자는", "디자인팀은", "Grok은": the name with its topic particle. */
export function koTopic(name: string): string {
  const word = name.trim();
  return word + pick(word, "은", "는", "은(는)");
}

/** "탈리가", "민준이": the name with its subject particle. */
export function koSubject(name: string): string {
  return name + pick(name, "이", "가", "이(가)");
}

/** 을 or 를, alone, for a word quoted before it. */
export function koObject(word: string): string {
  return pick(word, "을", "를", "을(를)");
}

/** 으로 or 로, alone. ㄹ takes 로, as a vowel does. */
export function koWith(word: string): string {
  const end = ending(word);
  return end === null ? "(으)로" : end === "consonant" ? "으로" : "로";
}
