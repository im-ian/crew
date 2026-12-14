/**
 * Korean particles after a name or a word the app did not write: a bot, a user
 * id, a choice label, a file. All of them go by how its end is read aloud. A
 * string in `locales.ts` asks for one with `{name:이가}` (see `Josa`).
 *
 * The daemon has the same rule in `ko_particle.rs`; both are tested against
 * `koParticle.cases.json`.
 */

type Ending = "vowel" | "rieul" | "consonant";

/**
 * How `word` ends when read: in a vowel, in ㄹ, or in another consonant. Trailing
 * emoji and punctuation are skipped ("민준 🎨" ends as 민준 does). Null when there
 * is nothing this can read, so the particle shows both forms. Hangul may come
 * decomposed, as macOS writes file names.
 *
 * Latin spelling is a guess by the usual Korean reading; a word like "Chrome"
 * (크롬) it gets wrong.
 */
function ending(word: string): Ending | null {
  const read = word.replace(/[^\p{L}\p{N}%]+$/u, "");
  const last = read.slice(-1);
  const code = last.charCodeAt(0);
  if (code >= 0xac00 && code <= 0xd7a3) {
    const final = (code - 0xac00) % 28;
    return final === 0 ? "vowel" : final === 8 ? "rieul" : "consonant";
  }
  // Decomposed Hangul: the last jamo is the vowel, ㄹ or another final.
  if (code >= 0x1161 && code <= 0x1175) return "vowel";
  if (code >= 0x11a8 && code <= 0x11c2) return code === 0x11af ? "rieul" : "consonant";
  // 퍼센트
  if (last === "%") return "vowel";
  // 1 일, 7 칠, 8 팔; 0 영, 3 삼, 6 육; 이, 사, 오, 구
  if (/[178]/.test(last)) return "rieul";
  if (/[036]/.test(last)) return "consonant";
  if (/[2459]/.test(last)) return "vowel";
  if (!/[a-z]/i.test(last)) return null;
  // Said letter by letter (DB, PR, and what has no vowel: SDK, png, md): only
  // 엘, 알, 엠 and 엔 end in a consonant.
  if (/(?<![A-Za-z])(?:[A-Z]{1,2}|[B-DF-HJ-NP-TV-XZb-df-hj-np-tv-xz]+)$/.test(read)) {
    return /[lr]/i.test(last) ? "rieul" : /[mn]/i.test(last) ? "consonant" : "vowel";
  }
  // 테스트, 에이전트, 스크립트, 데스크, 점프: read with a vowel after the t, k or p.
  if (/(?:[flmnrsx][tkp]|[chp]t)$/i.test(read)) return "vowel";
  if (/l$/i.test(last)) return "rieul";
  // A final d, x or g is read with a vowel (클라우드, 코덱스, 로그); "ng" is ㅇ.
  return /(?:[bckmnpt]|ng)$/i.test(read) ? "consonant" : "vowel";
}

/** The pair a locale string asks for after a slot: `{name:이가}`. */
export type Josa = "은는" | "이가" | "을를" | "과와" | "으로";

/** After a consonant, after a vowel, and when the word cannot be read. */
const FORMS: Record<Josa, [string, string, string]> = {
  은는: ["은", "는", "은(는)"],
  이가: ["이", "가", "이(가)"],
  을를: ["을", "를", "을(를)"],
  과와: ["과", "와", "와(과)"],
  으로: ["으로", "로", "(으)로"],
};

/** The particle of `pair` that follows `word`, alone. */
export function josa(word: string, pair: Josa): string {
  const [consonant, vowel, both] = FORMS[pair];
  const end = ending(word);
  if (end === null) return both;
  // 으로 alone treats ㄹ as a vowel: 길로, 서울로.
  if (end === "rieul" && pair === "으로") return vowel;
  return end === "vowel" ? vowel : consonant;
}

/** "설계자와", "디자인팀과": the particle alone. */
export function koAnd(name: string): string {
  return josa(name, "과와");
}

/** "설계자는", "디자인팀은", "Grok은": the name with its topic particle. */
export function koTopic(name: string): string {
  const word = name.trim();
  return word + josa(word, "은는");
}

/** "탈리가", "민준이": the name with its subject particle. */
export function koSubject(name: string): string {
  return name + josa(name, "이가");
}

/** 을 or 를, alone, for a word quoted before it. */
export function koObject(word: string): string {
  return josa(word, "을를");
}

/** 으로 or 로, alone. */
export function koWith(word: string): string {
  return josa(word, "으로");
}
