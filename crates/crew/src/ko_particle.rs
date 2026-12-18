//! Korean particles after a name the daemon puts in a sentence, picked as the
//! UI's `koParticle.ts` picks them: by how the word's end is read aloud. Both
//! are tested against `ui/src/koParticle.cases.json`.

#[derive(Debug, Clone, Copy, PartialEq)]
enum Ending {
    Vowel,
    Rieul,
    Consonant,
}

/// "설계자는", "디자인팀은": the name with its topic particle.
pub fn topic(name: &str) -> String {
    let word = name.trim();
    let particle = match ending(word) {
        Some(Ending::Vowel) => "는",
        Some(_) => "은",
        None => "은(는)",
    };
    format!("{word}{particle}")
}

/// "탈리가", "민준이": the name with its subject particle.
pub fn subject(name: &str) -> String {
    let particle = match ending(name) {
        Some(Ending::Vowel) => "가",
        Some(_) => "이",
        None => "이(가)",
    };
    format!("{name}{particle}")
}

/// "'API 조사'를", "설계팀을": the name with its object particle.
pub fn object(name: &str) -> String {
    let particle = match ending(name) {
        Some(Ending::Vowel) => "를",
        Some(_) => "을",
        None => "을(를)",
    };
    format!("{name}{particle}")
}

/// How `word` ends when read; trailing emoji and punctuation are skipped. None
/// when there is nothing this can read.
fn ending(word: &str) -> Option<Ending> {
    let read = word.trim_end_matches(|c: char| !(c.is_alphanumeric() || c == '%'));
    match read.chars().last()? {
        last @ '가'..='힣' => Some(match (last as u32 - '가' as u32) % 28 {
            0 => Ending::Vowel,
            8 => Ending::Rieul,
            _ => Ending::Consonant,
        }),
        // Decomposed Hangul: the last jamo is the vowel, ㄹ or another final.
        '\u{1161}'..='\u{1175}' => Some(Ending::Vowel),
        '\u{11af}' => Some(Ending::Rieul),
        '\u{11a8}'..='\u{11c2}' => Some(Ending::Consonant),
        // 퍼센트; 이, 사, 오, 구
        '%' | '2' | '4' | '5' | '9' => Some(Ending::Vowel),
        // 일, 칠, 팔
        '1' | '7' | '8' => Some(Ending::Rieul),
        // 영, 삼, 육
        '0' | '3' | '6' => Some(Ending::Consonant),
        last if last.is_ascii_alphabetic() => Some(latin(read)),
        _ => None,
    }
}

/// `read` ends in a Latin letter. The spelling is a guess by the usual Korean
/// reading.
fn latin(read: &str) -> Ending {
    let head = read.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let run = &read[head.len()..];
    let lower = run.to_ascii_lowercase();
    let last = lower.as_bytes()[lower.len() - 1];
    // Said letter by letter (DB, PR, and what has no vowel: SDK, png, md): only
    // 엘, 알, 엠 and 엔 end in a consonant.
    let spelled = (run.len() <= 2 && run.bytes().all(|b| b.is_ascii_uppercase()))
        || !lower.contains(['a', 'e', 'i', 'o', 'u', 'y']);
    if spelled {
        return match last {
            b'l' | b'r' => Ending::Rieul,
            b'm' | b'n' => Ending::Consonant,
            _ => Ending::Vowel,
        };
    }
    // 테스트, 에이전트, 스크립트, 데스크, 점프: read with a vowel after the t, k or p.
    if let [.., before, b't' | b'k' | b'p'] = lower.as_bytes() {
        if b"flmnrsx".contains(before) || (last == b't' && b"chp".contains(before)) {
            return Ending::Vowel;
        }
    }
    if last == b'l' {
        return Ending::Rieul;
    }
    // A final d, x or g is read with a vowel (클라우드, 코덱스, 로그); "ng" is ㅇ.
    if b"bckmnpt".contains(&last) || lower.ends_with("ng") {
        Ending::Consonant
    } else {
        Ending::Vowel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ends_each_word_as_the_ui_does() {
        let cases: std::collections::HashMap<String, Vec<String>> =
            serde_json::from_str(include_str!("../ui/src/koParticle.cases.json")).unwrap();
        for (name, expected, topic_particle, subject_particle) in [
            ("vowel", Some(Ending::Vowel), "는", "가"),
            ("rieul", Some(Ending::Rieul), "은", "이"),
            ("consonant", Some(Ending::Consonant), "은", "이"),
            ("none", None, "은(는)", "이(가)"),
        ] {
            assert!(!cases[name].is_empty(), "{name}");
            for word in &cases[name] {
                assert_eq!(ending(word), expected, "{word:?}");
                assert_eq!(topic(word), format!("{}{topic_particle}", word.trim()));
                assert_eq!(subject(word), format!("{word}{subject_particle}"));
            }
        }
        assert_eq!(topic("시니어 개발자 "), "시니어 개발자는");
        assert_eq!(object("'API 조사'"), "'API 조사'를");
        assert_eq!(object("'테스트 보강'"), "'테스트 보강'을");
        assert_eq!(object("'?'"), "'?'을(를)");
    }
}
