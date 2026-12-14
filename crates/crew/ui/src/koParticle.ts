/**
 * "설계자는", "개발팀은", "Claude는", "Grok은": a name with the topic
 * particle. Hangul by its last syllable's final consonant; Latin letters
 * and digits by how the end is read aloud, as `koWith` does (Grok 그록은,
 * Claude 클로드는, bot1 일은, bot2 이는).
 */
export function koTopic(name: string): string {
  const word = name.trim();
  const last = word.slice(-1);
  const code = last.charCodeAt(0);
  if (code >= 0xac00 && code <= 0xd7a3) return word + ((code - 0xac00) % 28 ? "은" : "는");
  // 0 영, 1 일, 3 삼, 6 육, 7 칠, 8 팔 end in a consonant; so do words that
  // end in b, c, d, g, k, l, m, n, p, t, x.
  if (/[013678bcdgklmnptx]$/i.test(last)) return word + "은";
  return word + "는";
}

/**
 * "설계자와", "디자인팀과": the "with" particle that follows a name. It goes by
 * the last thing read aloud, so trailing emoji and punctuation are skipped
 * ("민준 🎨" → 과); a name with no letter or digit takes "와(과)". Latin letters
 * and digits go by how the end is read in Korean: a final d or x is read with
 * a vowel (클라우드, 코덱스), so both take 와.
 */
export function koAnd(name: string): "과" | "와" | "와(과)" {
  const last = name.replace(/[^\p{L}\p{N}]+$/u, "").slice(-1);
  if (!last) return "와(과)";
  const code = last.charCodeAt(0);
  if (code >= 0xac00 && code <= 0xd7a3) return (code - 0xac00) % 28 ? "과" : "와";
  return /[013678bcgklmnpt]/i.test(last) ? "과" : "와";
}
